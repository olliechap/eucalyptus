//! WTHR-03: weather values, climate profiles and the grid's Markov chains.

use std::sync::{Arc, Mutex};

use euc_ecs::{World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_weather::{
    ClimateProfile, Curve24h, EnvError, RegionId, Season, SeasonCalendar, SeasonTable, WeatherGrid,
    WeatherGridDesc, WeatherKind, WeatherPlugin, WeatherState, WorldClock, CATCH_UP_LIMIT_S,
    DEFAULT_CELL_M, MAX_REGIONS,
};

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn grid(width: u32, height: u32, seed: u64) -> WeatherGrid {
    WeatherGrid::new(
        WeatherGridDesc::centred(width, height, DEFAULT_CELL_M, seed),
        ClimateProfile::temperate(),
    )
    .unwrap()
}

/// Every region's state, as bits, for exact comparisons.
fn bits(grid: &WeatherGrid) -> Vec<[u32; 8]> {
    (0..grid.region_count())
        .map(|i| {
            let s = grid.region_state(RegionId(i)).unwrap();
            [
                s.kind as u32,
                s.intensity.to_bits(),
                s.cloud_cover.to_bits(),
                s.precip_mm_per_h.to_bits(),
                s.fog_density.to_bits(),
                s.temperature_c.to_bits(),
                s.humidity.to_bits(),
                s.lightning_per_min.to_bits(),
            ]
        })
        .collect()
}

#[test]
fn weather_values_blend_and_stay_in_range() {
    let calm = WeatherState::default();
    assert_eq!(calm.kind, WeatherKind::Clear);
    assert_eq!((calm.precip_mm_per_h, calm.fog_density), (0.0, 0.0));
    let storm = WeatherState::of_kind(WeatherKind::Storm, 1.0, 20.0, 0.5);
    assert!(storm.precip_mm_per_h > 20.0 && storm.lightning_per_min > 0.0);
    assert!(storm.cloud_cover > 0.9 && storm.temperature_c < 20.0 && storm.humidity > 0.5);
    // Intensity scales the kind; out-of-range input is clamped.
    let drizzle = WeatherState::of_kind(WeatherKind::Rain, 0.1, 20.0, 0.5);
    let downpour = WeatherState::of_kind(WeatherKind::Rain, 7.0, 20.0, 0.5);
    assert!(drizzle.precip_mm_per_h < downpour.precip_mm_per_h);
    assert_eq!(downpour.intensity, 1.0);
    assert_eq!(
        WeatherState::of_kind(WeatherKind::Rain, f32::NAN, 20.0, 0.5).precip_mm_per_h,
        0.0
    );
    // Snow never reads above freezing.
    assert!(WeatherState::of_kind(WeatherKind::Snow, 0.2, 12.0, 0.5).temperature_c <= 0.0);

    // lerp: numbers move evenly, the kind is the nearer side's.
    let quarter = calm.lerp(&storm, 0.25);
    assert_eq!(quarter.kind, WeatherKind::Clear);
    assert!((quarter.precip_mm_per_h - storm.precip_mm_per_h * 0.25).abs() < 1e-5);
    assert_eq!(calm.lerp(&storm, 0.5).kind, WeatherKind::Storm);
    assert_eq!(calm.lerp(&storm, 0.0), calm);
    assert_eq!(calm.lerp(&storm, 9.0), storm);

    // blend: weighted mean; the heaviest part names the kind, the earliest on a tie.
    let fog = WeatherState::of_kind(WeatherKind::Fog, 1.0, 10.0, 0.5);
    let mixed = WeatherState::blend(&[(calm, 1.0), (storm, 3.0)]);
    assert_eq!(mixed.kind, WeatherKind::Storm);
    assert!((mixed.precip_mm_per_h - storm.precip_mm_per_h * 0.75).abs() < 1e-4);
    assert_eq!(
        WeatherState::blend(&[(fog, 0.5), (storm, 0.5)]).kind,
        WeatherKind::Fog
    );
    assert_eq!(
        WeatherState::blend(&[(fog, 0.0), (storm, -1.0), (calm, f32::NAN)]),
        fog
    );
    assert_eq!(WeatherState::blend(&[]), WeatherState::default());

    let dirty = WeatherState {
        intensity: 4.0,
        cloud_cover: -1.0,
        precip_mm_per_h: f32::NAN,
        fog_density: f32::INFINITY,
        temperature_c: 1.0e9,
        humidity: 2.0,
        lightning_per_min: -3.0,
        kind: WeatherKind::Rain,
    }
    .cleaned();
    assert_eq!(
        (dirty.intensity, dirty.cloud_cover, dirty.precip_mm_per_h),
        (1.0, 0.0, 0.0)
    );
    assert_eq!(
        (dirty.fog_density, dirty.humidity, dirty.lightning_per_min),
        (0.0, 1.0, 0.0)
    );
    assert_eq!(dirty.temperature_c, 100.0);
}

#[test]
fn weather_kinds_change_only_to_their_neighbours() {
    use WeatherKind::*;
    for a in WeatherKind::ALL {
        assert!(a.leads_to(a));
        for b in WeatherKind::ALL {
            assert_eq!(a.leads_to(b), b.leads_to(a), "{a:?} {b:?}");
        }
    }
    assert!(Clear.leads_to(Cloudy) && Cloudy.leads_to(Overcast) && Overcast.leads_to(Rain));
    assert!(Rain.leads_to(Storm) && Overcast.leads_to(Snow));
    assert!(!Clear.leads_to(Storm) && !Clear.leads_to(Rain) && !Storm.leads_to(Fog));
    assert!(!Snow.leads_to(Sandstorm));
    // Every kind can be reached from clear in a few steps.
    let mut reached = vec![Clear];
    for _ in 0..4 {
        for kind in WeatherKind::ALL {
            if !reached.contains(&kind) && reached.iter().any(|r| r.leads_to(kind)) {
                reached.push(kind);
            }
        }
    }
    assert_eq!(reached.len(), WeatherKind::COUNT);
}

#[test]
fn the_climate_fixture_round_trips_and_bad_profiles_are_refused() {
    let climate = ClimateProfile::temperate();
    climate.validate().unwrap();
    assert_eq!(ClimateProfile::default(), climate);
    let text = climate.to_ron().unwrap();
    assert_eq!(ClimateProfile::from_ron(&text).unwrap(), climate);
    // A file names only what differs from the default.
    let dry = ClimateProfile::from_ron("(name: \"dry\", dwell_min_s: 600.0, dwell_max_s: 900.0)")
        .unwrap();
    assert_eq!((dry.name.as_str(), dry.dwell_min_s), ("dry", 600.0));
    assert_eq!(dry.probabilities, climate.probabilities);

    assert!(matches!(
        ClimateProfile::from_ron("(version: 9)"),
        Err(EnvError::BadVersion(9))
    ));
    assert!(matches!(
        ClimateProfile::from_ron("nonsense"),
        Err(EnvError::Parse(_))
    ));
    let bad = |edit: &dyn Fn(&mut ClimateProfile)| {
        let mut profile = ClimateProfile::temperate();
        edit(&mut profile);
        matches!(profile.validate(), Err(EnvError::BadClimate(_)))
    };
    assert!(bad(&|p| p.latitude_deg = 91.0));
    assert!(bad(&|p| p.probabilities.weights[2][3][0] = -1.0));
    assert!(bad(&|p| p.probabilities.weights[1][0] = [0.0; 8]));
    assert!(bad(&|p| p.temperature_c.samples[5] = f32::NAN));
    assert!(bad(&|p| p.humidity.samples[0] = 1.5));
    assert!(bad(&|p| p.wind_rose.weight = [0.0; 8]));
    assert!(bad(&|p| p.wind_rose.speed_m_s[1] = -2.0));
    assert!(bad(&|p| p.dwell_min_s = 5.0));
    assert!(bad(&|p| p.dwell_max_s = p.dwell_min_s - 1.0));
}

#[test]
fn curves_and_tables_read_by_hour_and_season() {
    let mut curve = Curve24h::constant(1.0);
    curve.samples[6] = 3.0;
    curve.samples[7] = 5.0;
    curve.samples[23] = 2.0;
    assert_eq!(curve.sample(6.0), 3.0);
    assert_eq!(curve.sample(6.5), 4.0);
    assert_eq!(curve.sample(23.5), 1.5); // wraps to hour 0
    assert_eq!(curve.sample(30.0), 3.0);
    assert_eq!(curve.sample(-18.0), 3.0);
    assert_eq!(curve.sample(f32::NAN), 1.0);
    let day = Curve24h::day_night(8.0, 18.0, 4.0);
    assert!((day.sample(4.0) - 8.0).abs() < 1e-4 && (day.sample(16.0) - 18.0).abs() < 1e-4);

    let mut table = SeasonTable::uniform([1.0; 8]);
    table.weights[Season::Winter.index()][7][WeatherKind::Snow.index()] = 9.0;
    assert_eq!(
        table.row(Season::Winter, 23.9)[WeatherKind::Snow.index()],
        9.0
    );
    assert_eq!(
        table.row(Season::Winter, 20.9)[WeatherKind::Snow.index()],
        1.0
    );
    assert_eq!(
        table.row(Season::Summer, 23.9)[WeatherKind::Snow.index()],
        1.0
    );
    assert_eq!(
        table.row(Season::Winter, -0.1)[WeatherKind::Snow.index()],
        9.0
    );

    let climate = ClimateProfile::temperate();
    assert!(
        climate.base_temperature_c(Season::Summer, 15.0)
            > climate.base_temperature_c(Season::Winter, 15.0) + 10.0
    );
}

#[test]
fn transition_rows_are_probabilities_over_neighbours() {
    let climate = ClimateProfile::temperate();
    for season in Season::ALL {
        for hour in [0.0, 7.0, 13.0, 22.0] {
            for from in WeatherKind::ALL {
                let row = climate.transition_row(season, hour, from);
                assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-5);
                for to in WeatherKind::ALL {
                    if !from.leads_to(to) {
                        assert_eq!(row[to.index()], 0.0, "{from:?} -> {to:?}");
                    }
                }
                // The fixture has no sandstorms.
                assert_eq!(row[WeatherKind::Sandstorm.index()], 0.0);
            }
        }
    }
    // No snow in summer; no fog in the afternoon.
    let summer = climate.transition_row(Season::Summer, 12.0, WeatherKind::Overcast);
    assert_eq!(summer[WeatherKind::Snow.index()], 0.0);
    assert_eq!(summer[WeatherKind::Fog.index()], 0.0);
    assert!(
        climate.transition_row(Season::Summer, 3.0, WeatherKind::Overcast)
            [WeatherKind::Fog.index()]
            > 0.0
    );
    // A kind with nowhere to go stays: only storms have weight, and clear does not lead there.
    let mut stuck = ClimateProfile::temperate();
    let mut only_storm = [0.0; 8];
    only_storm[WeatherKind::Storm.index()] = 1.0;
    stuck.probabilities = SeasonTable::uniform(only_storm);
    let row = stuck.transition_row(Season::Spring, 0.0, WeatherKind::Clear);
    assert_eq!(row[WeatherKind::Clear.index()], 1.0);
}

#[test]
fn grid_descriptions_are_checked() {
    let desc = WeatherGridDesc::centred(4, 2, 2048, 1);
    desc.validate().unwrap();
    assert_eq!((desc.origin_x_m, desc.origin_z_m), (-4096.0, -2048.0));
    assert_eq!(desc.region_count(), 8);
    let covering = WeatherGridDesc::covering(at(-100.0, 3000.0), at(5000.0, -10.0), 2048, 1);
    assert_eq!(
        (covering.origin_x_m, covering.origin_z_m),
        (-2048.0, -2048.0)
    );
    assert_eq!((covering.width, covering.height), (4, 3));
    covering.validate().unwrap();

    let bad = |edit: &dyn Fn(&mut WeatherGridDesc)| {
        let mut desc = WeatherGridDesc::centred(4, 4, 2048, 1);
        edit(&mut desc);
        matches!(desc.validate(), Err(EnvError::BadGrid(_)))
    };
    assert!(bad(&|d| d.width = 0));
    assert!(bad(&|d| d.cell_m = 100));
    assert!(bad(&|d| d.origin_x_m = f64::NAN));
    assert!(bad(&|d| d.transition_min_s = 900.0));
    assert!(bad(&|d| {
        d.width = 1024;
        d.height = 11;
    }));
    // The cap itself is allowed.
    let cap = WeatherGridDesc::centred(1024, 10, 2048, 1);
    assert_eq!(cap.region_count(), MAX_REGIONS);
    cap.validate().unwrap();
    assert!(WeatherGrid::new(
        WeatherGridDesc::centred(0, 1, 2048, 1),
        ClimateProfile::temperate()
    )
    .is_err());
}

#[test]
fn positions_map_to_regions_and_clamp_at_the_edge() {
    let grid = grid(4, 3, 1);
    assert_eq!(grid.region_count(), 12);
    // The corner region, and its neighbour one cell along x and z.
    assert_eq!(grid.region_at(at(-4096.0, -3072.0)), RegionId(0));
    assert_eq!(grid.region_at(at(-2047.9, -3072.0)), RegionId(1));
    assert_eq!(grid.region_at(at(-4096.0, -1023.9)), RegionId(4));
    assert_eq!(grid.region_at(at(4095.9, 3071.9)), RegionId(11));
    // Outside: the nearest edge region.
    assert_eq!(grid.region_at(at(-1.0e9, -1.0e9)), RegionId(0));
    assert_eq!(grid.region_at(at(1.0e9, 0.0)), RegionId(7));
    assert_eq!(grid.region_at(at(f64::NAN, f64::INFINITY)), RegionId(0));
    for id in 0..12 {
        let centre = grid.region_centre(RegionId(id)).unwrap();
        assert_eq!(grid.region_at(centre), RegionId(id));
        let (x, z) = grid.region_coords(RegionId(id)).unwrap();
        assert_eq!(grid.region_xz(x, z), Some(RegionId(id)));
    }
    assert_eq!(grid.region_xz(4, 0), None);
    assert_eq!(grid.region_centre(RegionId(12)), None);
    assert_eq!(grid.region_state(RegionId(12)), None);
}

/// The gate: a region keeps its weather for at least the climate's minimum dwell, takes its
/// decisions between the least and the most dwell apart, and changes only to a neighbouring
/// kind the climate allows.
#[test]
fn regions_dwell_before_they_change() {
    let mut grid = grid(4, 4, 42);
    let climate = grid.climate().clone();
    let desc = *grid.desc();
    let calendar = SeasonCalendar::default();
    let mut clock = WorldClock::at(0, 60, 0.0);
    grid.update(&clock, &calendar);
    let n = grid.region_count() as usize;
    let forecast = |grid: &WeatherGrid, i: usize| grid.region_forecast(RegionId(i as u32)).unwrap();
    let mut last_forecast: Vec<_> = (0..n).map(|i| forecast(&grid, i)).collect();
    let mut seen_kind: Vec<_> = (0..n)
        .map(|i| grid.region_state(RegionId(i as u32)).unwrap().kind)
        .collect();
    let mut kind_since = vec![f64::NEG_INFINITY; n];
    let (mut decisions, mut changes) = (0u32, 0u32);
    // 40 game days in 30 s steps.
    for _ in 0..(40 * 2880) {
        clock.set_seconds(clock.game_seconds + 30.0);
        grid.update(&clock, &calendar);
        for i in 0..n {
            let now = forecast(&grid, i);
            if now.1 != last_forecast[i].1 {
                // A decision: the last one was due at `last_forecast[i].1`; this dwell is the
                // gap to the next.
                let dwell = now.1 - last_forecast[i].1;
                assert!(
                    dwell >= f64::from(climate.dwell_min_s) - 1e-3
                        && dwell <= f64::from(climate.dwell_max_s) + 1e-3,
                    "region {i} dwells {dwell} s"
                );
                assert!(last_forecast[i].0.leads_to(now.0));
                assert_ne!(now.0, WeatherKind::Sandstorm);
                last_forecast[i] = now;
                decisions += 1;
            }
            let kind = grid.region_state(RegionId(i as u32)).unwrap().kind;
            if kind != seen_kind[i] {
                // The kind a player sees flips half way through a ramp, so two flips are at
                // least the least dwell apart, give or take half a ramp each side.
                let held = clock.game_seconds - kind_since[i];
                assert!(
                    held >= f64::from(climate.dwell_min_s - desc.transition_max_s),
                    "region {i} kept {:?} for {held} s",
                    seen_kind[i]
                );
                seen_kind[i] = kind;
                kind_since[i] = clock.game_seconds;
                changes += 1;
            }
        }
    }
    assert_eq!(u64::from(decisions), grid.decisions_taken());
    // 16 regions over 40 days at 2 to 6 hours a dwell: a few thousand decisions.
    assert!(decisions > 2000, "{decisions}");
    assert!(changes > 500, "{changes}");
}

#[test]
fn a_change_of_weather_ramps_in_without_a_jump() {
    let mut grid = grid(3, 3, 9);
    let calendar = SeasonCalendar::default();
    let mut clock = WorldClock::at(0, 200, 0.0);
    grid.update(&clock, &calendar);
    let mut last = bits_as_states(&grid);
    let mut moved = 0.0f32;
    // Five game days in 5 s steps: the fastest ramp is 180 s, so a step moves little.
    for _ in 0..(5 * 17_280) {
        clock.set_seconds(clock.game_seconds + 5.0);
        grid.update(&clock, &calendar);
        let now = bits_as_states(&grid);
        for (a, b) in last.iter().zip(&now) {
            let step = (a.cloud_cover - b.cloud_cover).abs();
            assert!(step < 0.06, "cloud cover jumped by {step}");
            assert!((a.precip_mm_per_h - b.precip_mm_per_h).abs() < 2.0);
            assert!((a.temperature_c - b.temperature_c).abs() < 0.5);
            moved += step;
        }
        last = now;
    }
    assert!(moved > 5.0, "the weather should have changed: {moved}");
}

fn bits_as_states(grid: &WeatherGrid) -> Vec<WeatherState> {
    (0..grid.region_count())
        .map(|i| grid.region_state(RegionId(i)).unwrap())
        .collect()
}

/// The gate: `sample` is a bilinear blend of the four nearest regions.
#[test]
fn sampling_blends_the_four_nearest_regions() {
    let mut grid = grid(3, 2, 5);
    grid.update(&WorldClock::at(0, 100, 12.0), &SeasonCalendar::default());
    let kinds = [
        WeatherKind::Clear,
        WeatherKind::Rain,
        WeatherKind::Storm,
        WeatherKind::Fog,
        WeatherKind::Overcast,
        WeatherKind::Snow,
    ];
    for (i, kind) in kinds.iter().enumerate() {
        let state = WeatherState::of_kind(*kind, 0.2 + 0.15 * i as f32, 10.0, 0.5);
        grid.set_region(RegionId(i as u32), state);
    }
    let state = |i: u32| grid.region_state(RegionId(i)).unwrap();
    let centre = |i: u32| grid.region_centre(RegionId(i)).unwrap();
    let close = |a: &WeatherState, b: &WeatherState| {
        (a.intensity - b.intensity).abs() < 1e-4
            && (a.cloud_cover - b.cloud_cover).abs() < 1e-4
            && (a.precip_mm_per_h - b.precip_mm_per_h).abs() < 1e-3
            && (a.fog_density - b.fog_density).abs() < 1e-4
            && (a.temperature_c - b.temperature_c).abs() < 1e-3
            && (a.humidity - b.humidity).abs() < 1e-4
            && (a.lightning_per_min - b.lightning_per_min).abs() < 1e-4
    };
    // At a region's centre the sample is that region's state.
    for i in 0..6 {
        let sample = grid.sample(centre(i));
        assert!(close(&sample, &state(i)), "region {i}");
        assert_eq!(sample.kind, state(i).kind);
    }
    // Half way between two centres: their mean. The earlier region names the kind on a tie.
    let (a, b) = (centre(0), centre(1));
    let mid = grid.sample(at((a.0.x + b.0.x) / 2.0, a.0.z));
    assert!(close(
        &mid,
        &WeatherState::blend(&[(state(0), 1.0), (state(1), 1.0)])
    ));
    assert_eq!(mid.kind, state(0).kind);
    // A quarter of the way: three parts to one.
    let quarter = grid.sample(at(a.0.x + (b.0.x - a.0.x) * 0.25, a.0.z));
    assert!(close(
        &quarter,
        &WeatherState::blend(&[(state(0), 3.0), (state(1), 1.0)])
    ));
    // Where four regions meet: the mean of the four.
    let corner = grid.sample(at((a.0.x + b.0.x) / 2.0, (a.0.z + centre(3).0.z) / 2.0));
    let four = WeatherState::blend(&[
        (state(0), 1.0),
        (state(1), 1.0),
        (state(3), 1.0),
        (state(4), 1.0),
    ]);
    assert!(close(&corner, &four));
    // No seam at a region border: a millimetre either side reads the same.
    let border_x = grid.desc().origin_x_m + 2048.0;
    let (left, right) = (
        grid.sample(at(border_x - 0.001, 100.0)),
        grid.sample(at(border_x + 0.001, 100.0)),
    );
    assert!(close(&left, &right));
    // Past the edge the edge regions carry on.
    assert!(close(&grid.sample(at(-1.0e7, -1.0e7)), &state(0)));
    assert!(close(&grid.sample(at(1.0e7, 1.0e7)), &state(5)));
    assert!(close(&grid.sample(at(f64::NAN, f64::NAN)), &state(0)));
    // The sample is monotonic between two centres.
    let mut last = state(0).precip_mm_per_h;
    for step in 1..=20 {
        let x = a.0.x + (b.0.x - a.0.x) * f64::from(step) / 20.0;
        let p = grid.sample(at(x, a.0.z)).precip_mm_per_h;
        assert!(p >= last - 1e-5);
        last = p;
    }
    // A one-region grid samples as that region everywhere.
    let mut one = grid_one();
    one.update(&WorldClock::at(0, 1, 0.0), &SeasonCalendar::default());
    assert!(close(
        &one.sample(at(500.0, -700.0)),
        &one.region_state(RegionId(0)).unwrap()
    ));
}

fn grid_one() -> WeatherGrid {
    WeatherGrid::new(WeatherGridDesc::default(), ClimateProfile::temperate()).unwrap()
}

#[test]
fn set_region_holds_for_a_dwell_then_the_chain_carries_on() {
    let mut grid = grid(2, 2, 3);
    let calendar = SeasonCalendar::default();
    let mut clock = WorldClock::at(0, 150, 9.0);
    grid.update(&clock, &calendar);
    let storm = WeatherState::of_kind(WeatherKind::Storm, 0.9, 0.0, 0.0);
    grid.set_region(RegionId(2), storm);
    grid.set_region(RegionId(99), storm); // outside the grid: ignored
    let now = grid.region_state(RegionId(2)).unwrap();
    assert_eq!(now.kind, WeatherKind::Storm);
    assert_eq!(now.precip_mm_per_h, storm.precip_mm_per_h);
    // Temperature follows the climate, not the state passed in.
    assert!(now.temperature_c > 5.0);
    let (_, next) = grid.region_forecast(RegionId(2)).unwrap();
    let dwell = next - clock.game_seconds;
    let climate = grid.climate().clone();
    assert!(dwell >= f64::from(climate.dwell_min_s) && dwell <= f64::from(climate.dwell_max_s));
    // It holds until then.
    clock.set_seconds(next - 1.0);
    grid.update(&clock, &calendar);
    assert_eq!(
        grid.region_state(RegionId(2)).unwrap().precip_mm_per_h,
        storm.precip_mm_per_h
    );
    // Then the chain draws from the storm's neighbours.
    clock.set_seconds(next + 1.0);
    grid.update(&clock, &calendar);
    let (after, _) = grid.region_forecast(RegionId(2)).unwrap();
    assert!(WeatherKind::Storm.leads_to(after));
}

/// The same seed and clock give the same weather however often the grid is updated, and
/// another seed gives other weather.
#[test]
fn the_weather_does_not_depend_on_how_often_the_grid_updates() {
    let calendar = SeasonCalendar::default();
    let start = WorldClock::at(0, 300, 5.0);
    let run = |seed: u64, step_s: f64| {
        let mut grid = grid(8, 8, seed);
        let mut clock = start;
        grid.update(&clock, &calendar);
        let end = start.game_seconds + 3.0 * 86_400.0;
        while clock.game_seconds < end {
            clock.set_seconds((clock.game_seconds + step_s).min(end));
            grid.update(&clock, &calendar);
        }
        (bits(&grid), grid.decisions_taken())
    };
    let every_tick = run(77, 2.0);
    let coarse = run(77, 3_333.0);
    let one_jump = run(77, 3.0 * 86_400.0);
    assert_eq!(every_tick, coarse);
    assert_eq!(every_tick, one_jump);
    assert!(every_tick.1 > 500);
    assert_ne!(every_tick.0, run(78, 3_333.0).0);
}

#[test]
fn a_clock_that_is_set_starts_the_weather_afresh() {
    let calendar = SeasonCalendar::default();
    let mut grid = grid(4, 4, 11);
    let mut clock = WorldClock::at(0, 10, 0.0);
    grid.update(&clock, &calendar);
    clock.set_seconds(clock.game_seconds + 86_400.0);
    grid.update(&clock, &calendar);
    let taken = grid.decisions_taken();
    assert!(taken > 0);

    // A small step back (a client's correction) keeps the chains.
    let before = bits(&grid);
    clock.set_seconds(clock.game_seconds - 30.0);
    grid.update(&clock, &calendar);
    assert_eq!(grid.decisions_taken(), taken);
    clock.set_seconds(clock.game_seconds + 30.0);
    grid.update(&clock, &calendar);
    assert_eq!(bits(&grid), before);

    // A jump past the catch-up limit starts afresh: no decisions replayed, and the result is
    // the same as a new grid first updated at that time.
    clock.set_seconds(clock.game_seconds + CATCH_UP_LIMIT_S + 100.0 * 86_400.0);
    grid.update(&clock, &calendar);
    assert_eq!(grid.decisions_taken(), taken);
    let mut fresh = self::grid(4, 4, 11);
    fresh.update(&clock, &calendar);
    assert_eq!(bits(&grid), bits(&fresh));
    // So does a jump back in time.
    clock.set_seconds(5.0);
    grid.update(&clock, &calendar);
    let mut fresh = self::grid(4, 4, 11);
    fresh.update(&clock, &calendar);
    assert_eq!(bits(&grid), bits(&fresh));
    assert_eq!(grid.now_s(), 5.0);
}

#[test]
fn the_first_weather_follows_the_season() {
    // 1,024 regions in midwinter and in midsummer: snow only in winter, storms only in summer.
    let calendar = SeasonCalendar::default();
    let count = |day: u16, kind: WeatherKind| {
        let mut grid = grid(32, 32, 2);
        grid.update(&WorldClock::at(0, day, 2.0), &calendar);
        (0..grid.region_count())
            .filter(|i| grid.region_state(RegionId(*i)).unwrap().kind == kind)
            .count()
    };
    assert!(count(20, WeatherKind::Snow) > 50);
    assert_eq!(count(200, WeatherKind::Snow), 0);
    assert_eq!(count(20, WeatherKind::Storm), 0);
    assert!(count(200, WeatherKind::Storm) > 20);
    assert!(count(200, WeatherKind::Clear) > 300);
    assert_eq!(count(200, WeatherKind::Sandstorm), 0);
}

/// Resolved settings from the module's own settings file, with `saved` on top.
fn resolved(
    saved: &[(&str, euc_reflect::settings::SettingValue)],
) -> euc_reflect::settings::Resolved {
    use euc_reflect::settings::{Catalogue, ModuleSettings, Values};
    let text =
        include_str!("../../../../../docs/game-engine/modules/world/time-weather.settings.ron");
    let module = ModuleSettings::from_ron(text).unwrap();
    let mut values = Values::new();
    for (key, value) in saved {
        values.set(*key, value.clone());
    }
    Catalogue::new(vec![module]).resolve(&values, None)
}

#[test]
fn the_grid_reads_its_cell_size_and_ramp_times_from_the_games_settings() {
    use euc_reflect::settings::SettingValue::Int;
    let base = WeatherGridDesc::centred(4, 4, 1024, 1);
    // The file's defaults are the code's.
    let defaults = base.with_settings(&resolved(&[])).unwrap();
    assert_eq!(defaults.cell_m, DEFAULT_CELL_M);
    assert_eq!(
        (defaults.transition_min_s, defaults.transition_max_s),
        (180.0, 600.0)
    );
    assert_eq!(WeatherGridDesc::default().cell_m, DEFAULT_CELL_M);
    let set = base
        .with_settings(&resolved(&[
            ("env.cell_m", Int(4096)),
            ("env.transition_min_s", Int(900)),
            ("env.transition_max_s", Int(3600)),
        ]))
        .unwrap();
    assert_eq!(set.cell_m, 4096);
    assert_eq!(
        (set.transition_min_s, set.transition_max_s),
        (900.0, 3600.0)
    );
    assert_eq!((set.width, set.origin_x_m), (base.width, base.origin_x_m));
    // The least set above the most: both take the most.
    let crossed = base
        .with_settings(&resolved(&[("env.transition_min_s", Int(900))]))
        .unwrap();
    assert_eq!(
        (crossed.transition_min_s, crossed.transition_max_s),
        (600.0, 600.0)
    );
}

#[test]
fn the_plugin_updates_a_grid_in_the_world() {
    let world = Arc::new(Mutex::new(World::new(WorldDesc::default())));
    world.lock().unwrap().insert_resource(grid(4, 4, 6));
    let mut app = App::new(AppDesc {
        mode: AppMode::Headless,
        workers: Some(1),
        ..AppDesc::default()
    })
    .unwrap();
    app.add_plugin(
        &WeatherPlugin::new(Arc::clone(&world))
            .with_clock(WorldClock::new(86_400.0 * 30.0, 1440.0)),
    )
    .unwrap();
    {
        // Installed with its first weather, at the clock's time.
        let world = world.lock().unwrap();
        let grid = world.resource::<WeatherGrid>().unwrap();
        assert_eq!(grid.now_s(), 86_400.0 * 30.0);
    }
    // A game day at 1440x is a minute of ticks.
    app.step_ticks(app.clock().tick_rate() * 60);
    let world = world.lock().unwrap();
    let clock = *world.resource::<WorldClock>().unwrap();
    let grid = world.resource::<WeatherGrid>().unwrap();
    assert_eq!(grid.now_s(), clock.game_seconds);
    assert!(grid.decisions_taken() > 20);
    // The same as a grid moved there in one go.
    let mut direct = self::grid(4, 4, 6);
    let calendar = SeasonCalendar::default();
    direct.update(&WorldClock::new(86_400.0 * 30.0, 1.0), &calendar);
    direct.update(&clock, &calendar);
    assert_eq!(bits(grid), bits(&direct));
}

/// WTHR-06: a grid that another leads draws nothing of its own, and goes on from what it is given.
#[test]
fn a_led_grid_waits_for_its_leader() {
    use euc_weather::{FrontKind, RegionChain, WeatherFront, WeatherOverride};
    let make = || {
        WeatherGrid::new(
            WeatherGridDesc::centred(4, 4, 2_048, 9),
            ClimateProfile::temperate(),
        )
        .unwrap()
    };
    let calendar = SeasonCalendar::default();
    let mut clock = WorldClock::at(0, 120, 12.0);
    let (mut leader, mut led) = (make(), make());
    assert_eq!(leader.fingerprint(), led.fingerprint());
    led.set_led(true);
    let states = |grid: &WeatherGrid| -> Vec<WeatherKind> {
        let ids = (0..16).map(RegionId);
        ids.map(|id| grid.region_state(id).unwrap().kind).collect()
    };
    let chain = |grid: &WeatherGrid, id: u32| grid.region_chain(RegionId(id)).unwrap();
    // The first update and a jump: clear, where the leader has weather.
    leader.update(&clock, &calendar);
    led.update(&clock, &calendar);
    assert_ne!(states(&leader), states(&led));
    assert!(states(&led).iter().all(|kind| *kind == WeatherKind::Clear));
    clock.set_seconds(clock.seconds() + 2.0 * CATCH_UP_LIMIT_S);
    leader.update(&clock, &calendar);
    led.update(&clock, &calendar);
    assert!(states(&led).iter().all(|kind| *kind == WeatherKind::Clear));
    assert_eq!(led.now_s(), leader.now_s());

    // Every region was touched by the start, once. Decisions touch none.
    let mut touched = Vec::new();
    leader.take_touched(&mut touched);
    assert_eq!(touched, (0..16).map(RegionId).collect::<Vec<_>>());
    for id in 0..16 {
        assert!(led.set_region_chain(RegionId(id), chain(&leader, id)));
    }
    let taken = leader.decisions_taken();
    clock.set_seconds(clock.seconds() + 86_400.0);
    leader.update(&clock, &calendar);
    led.update(&clock, &calendar);
    assert!(leader.decisions_taken() > taken + 16);
    leader.take_touched(&mut touched);
    assert!(touched.is_empty(), "{touched:?}");
    for id in 0..16 {
        assert_eq!(chain(&led, id), chain(&leader, id));
    }

    // Under a hold the decision waits, also when the chain is given again, however often. The end
    // of the hold frees nothing: the leader's chain does.
    let hold = WeatherOverride::world(20, WeatherState::default()).holding();
    let id = leader.push_override(hold);
    led.set_overrides(&[(id, hold)]);
    clock.set_seconds(clock.seconds() + 86_400.0);
    for _ in 0..3 {
        leader.update(&clock, &calendar);
        led.update(&clock, &calendar);
        assert!(led.set_region_chain(RegionId(3), chain(&leader, 3)));
    }
    // The update that finds the hold still there parks the region again.
    led.update(&clock, &calendar);
    let held = chain(&leader, 3);
    led.set_overrides(&[]);
    clock.set_seconds(clock.seconds() + 10.0);
    led.update(&clock, &calendar);
    assert_eq!(chain(&led, 3), held);
    led.set_overrides(&[(id, hold)]);
    leader.update(&clock, &calendar);
    leader.pop_override(id);
    led.set_overrides(&[]);
    leader.take_touched(&mut touched);
    assert_eq!(touched.len(), 16);
    for id in 0..16 {
        assert!(led.set_region_chain(RegionId(id), chain(&leader, id)));
    }
    leader.update(&clock, &calendar);
    led.update(&clock, &calendar);
    for id in 0..16 {
        assert_eq!(chain(&led, id), chain(&leader, id));
    }

    // The end of a hold touches what it covered, also where no decision had come due, but not what
    // another hold still covers. The end of an override that holds nothing touches nothing.
    let near = WeatherOverride::region(20, RegionId(2), WeatherState::default());
    let first = leader.push_override(hold);
    let second = leader.push_override(near.holding());
    let third = leader.push_override(near);
    leader.pop_override(third);
    leader.take_touched(&mut touched);
    assert!(touched.is_empty());
    leader.pop_override(first);
    leader.take_touched(&mut touched);
    assert_eq!(touched.len(), 15);
    assert!(!touched.contains(&RegionId(2)));
    leader.pop_override(second);
    leader.take_touched(&mut touched);
    assert_eq!(touched, [RegionId(2)]);

    // A front whose life is over stays until the leader says so.
    let revision = leader.authored_revision();
    let at = WorldPos(DVec3::new(0.0, 0.0, 0.0));
    let front = WeatherFront::new(FrontKind::Cold, at, Vec3::new(1.0, 0.0, 0.0), 3_000.0);
    leader.spawn_front(front.with_lifetime(100.0)).unwrap();
    let fronts: Vec<_> = leader.front_states().collect();
    led.set_fronts(leader.now_s(), &fronts);
    clock.set_seconds(clock.seconds() + 200.0);
    leader.update(&clock, &calendar);
    led.update(&clock, &calendar);
    assert_eq!((leader.fronts().count(), led.fronts().count()), (0, 1));
    assert_eq!(leader.authored_revision(), revision + 2);

    // What cannot be a chain is refused, and nothing moves.
    let before = chain(&led, 5);
    let bad = [
        RegionChain {
            next_decision_s: f64::NAN,
            ..before
        },
        RegionChain {
            next_decision_s: -1.0,
            ..before
        },
        RegionChain {
            ramp_len_s: f32::INFINITY,
            ..before
        },
        RegionChain {
            decisions: u64::MAX,
            ..before
        },
    ];
    for chain in bad {
        assert!(!led.set_region_chain(RegionId(5), chain));
    }
    assert!(!led.set_region_chain(RegionId(16), before));
    assert_eq!(chain(&led, 5), before);

    // Alone again it carries on from the weather it has.
    led.set_led(true);
    led.set_region(
        RegionId(5),
        WeatherState::of_kind(WeatherKind::Fog, 0.6, 10.0, 0.5),
    );
    led.set_led(false);
    clock.set_seconds(clock.seconds() + 86_400.0);
    led.update(&clock, &calendar);
    assert!((0..16).all(|id| chain(&led, id).decisions > 0));
}
