//! WTHR-07: coarse surface wetness that accumulates and dries.

use std::sync::{Arc, Mutex};

use euc_ecs::{World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode};
use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_weather::{
    ClimateProfile, FrontKind, RegionId, SeasonCalendar, SeasonTable, SurfaceSample,
    SurfaceWetness, WeatherFront, WeatherGrid, WeatherGridDesc, WeatherKind, WeatherOverride,
    WeatherPlugin, WeatherState, WetnessDrivers, WetnessModel, WorldClock, RANK_MISSION,
    WETNESS_CATCH_UP_LIMIT_S,
};

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn rain(mm_per_h: f32) -> WeatherState {
    WeatherState {
        precip_mm_per_h: mm_per_h,
        temperature_c: 12.0,
        humidity: 0.95,
        cloud_cover: 1.0,
        ..WeatherState::of_kind(WeatherKind::Rain, 0.5, 12.0, 0.5)
    }
}

fn fair(temperature_c: f32, humidity: f32) -> WeatherState {
    WeatherState {
        temperature_c,
        humidity,
        ..WeatherState::of_kind(WeatherKind::Clear, 0.0, temperature_c, humidity)
    }
}

/// Runs `model.step` for `hours` in one-minute steps.
fn run(
    model: &WetnessModel,
    mut surface: SurfaceSample,
    weather: &WeatherState,
    wind: f32,
    sun: f32,
    hours: f32,
) -> SurfaceSample {
    for _ in 0..(hours * 60.0).round() as u32 {
        surface = model.step(surface, weather, wind, sun, 60.0);
    }
    surface
}

/// The gate, accumulation: rain soaks the ground at `rate / saturation`, then fills puddles.
#[test]
fn rain_wets_the_ground_then_fills_puddles() {
    let model = WetnessModel::default();
    let dry = SurfaceSample::default();
    assert_eq!(
        (dry.wetness, dry.puddle, dry.snow_m, dry.exposure),
        (0.0, 0.0, 0.0, 1.0)
    );
    // 12 mm/h on 2 mm of saturation: half soaked in five minutes, soaked in a little over ten.
    let wet = rain(12.0);
    let five = run(&model, dry, &wet, 0.0, 0.0, 5.0 / 60.0);
    assert!((five.wetness - 0.5).abs() < 0.02, "{}", five.wetness);
    assert_eq!(five.puddle, 0.0);
    let eleven = run(&model, dry, &wet, 0.0, 0.0, 11.0 / 60.0);
    assert_eq!(eleven.wetness, 1.0);
    assert!(eleven.puddle > 0.0 && eleven.puddle < 0.05);
    // Puddles fill at (rate - drain) / capacity and stop at full.
    let hour = run(&model, dry, &wet, 0.0, 0.0, 1.0);
    assert!(hour.puddle > 0.8, "{}", hour.puddle);
    let day = run(&model, dry, &wet, 0.0, 0.0, 24.0);
    assert_eq!((day.wetness, day.puddle), (1.0, 1.0));
    // Harder rain wets faster; no rain, no water.
    let light = run(&model, dry, &rain(2.0), 0.0, 0.0, 0.25);
    let heavy = run(&model, dry, &rain(20.0), 0.0, 0.0, 0.25);
    assert!(light.wetness < heavy.wetness);
    assert_eq!(run(&model, dry, &fair(15.0, 0.5), 3.0, 40.0, 5.0), dry);
    // Wet ground turns to mud in a couple of hours, not at once.
    assert!(five.mud < 0.05);
    assert!(day.mud > 0.95);
}

/// The gate, drying: puddles go first, then the ground; sun, wind, warmth and dry air speed it.
#[test]
fn the_ground_dries_when_the_rain_stops() {
    let model = WetnessModel::default();
    let soaked = SurfaceSample {
        wetness: 1.0,
        puddle: 1.0,
        mud: 1.0,
        ..SurfaceSample::default()
    };
    let sunny = fair(22.0, 0.4);
    let mut surface = soaked;
    let (mut puddle_gone, mut dry_at) = (None, None);
    let mut last = surface;
    for minute in 1..=(72 * 60) {
        surface = model.step(surface, &sunny, 4.0, 50.0, 60.0);
        // It only ever dries.
        assert!(surface.wetness <= last.wetness && surface.puddle <= last.puddle);
        // The ground stays soaked while a puddle stands on it.
        if surface.puddle > 0.0 {
            assert_eq!(surface.wetness, 1.0);
        } else if puddle_gone.is_none() {
            puddle_gone = Some(minute);
        }
        if surface.wetness == 0.0 && dry_at.is_none() {
            dry_at = Some(minute);
        }
        last = surface;
    }
    let (puddle_gone, dry_at) = (puddle_gone.unwrap(), dry_at.unwrap());
    // Hours, not minutes and not days.
    assert!(
        puddle_gone > 3 * 60 && puddle_gone < 24 * 60,
        "{puddle_gone}"
    );
    assert!(dry_at > puddle_gone && dry_at < 30 * 60, "{dry_at}");
    // Mud outlasts the water, then firms up.
    assert!(surface.mud < 0.05);

    // What speeds drying, each on its own, from the same damp ground over three hours.
    let damp = SurfaceSample {
        wetness: 1.0,
        ..SurfaceSample::default()
    };
    let left = |weather: &WeatherState, wind: f32, sun: f32| {
        run(&model, damp, weather, wind, sun, 3.0).wetness
    };
    let base = left(&fair(15.0, 0.6), 2.0, 30.0);
    assert!(base > 0.0 && base < 1.0, "{base}");
    assert!(left(&fair(15.0, 0.6), 2.0, 70.0) < base); // higher sun
    assert!(left(&fair(15.0, 0.6), 2.0, -10.0) > base); // night
    assert!(left(&fair(15.0, 0.6), 12.0, 30.0) < base); // wind
    assert!(left(&fair(30.0, 0.6), 2.0, 30.0) < base); // warmth
    assert!(left(&fair(15.0, 0.2), 2.0, 30.0) < base); // dry air
    assert_eq!(left(&fair(15.0, 1.0), 2.0, 30.0), 1.0); // saturated air dries nothing
    let overcast = WeatherState {
        cloud_cover: 1.0,
        ..fair(15.0, 0.6)
    };
    assert!(left(&overcast, 2.0, 30.0) > base);
    // The rate itself.
    let rate = model.evaporation_mm_per_h(&fair(20.0, 0.0), 0.0, 90.0, 1.0);
    assert!((rate - model.evaporation_mm_per_h).abs() < 1e-5);
    assert_eq!(
        model.evaporation_mm_per_h(&fair(20.0, 1.0), 9.0, 90.0, 1.0),
        0.0
    );
}

/// The spec's unit case: under a roof (exposure 0) rain does not land, and wet ground there
/// dries as in shade.
#[test]
fn sheltered_ground_stays_dry_and_dries_in_the_shade() {
    let model = WetnessModel::default();
    let roofed = SurfaceSample {
        exposure: 0.0,
        ..SurfaceSample::default()
    };
    let after = run(&model, roofed, &rain(30.0), 5.0, 0.0, 6.0);
    assert_eq!(
        (after.wetness, after.puddle, after.snow_m, after.mud),
        (0.0, 0.0, 0.0, 0.0)
    );
    assert_eq!(after.exposure, 0.0);
    // Half shelter takes half the rain.
    let half = SurfaceSample {
        exposure: 0.5,
        ..SurfaceSample::default()
    };
    let open = run(&model, SurfaceSample::default(), &rain(6.0), 0.0, 0.0, 0.1);
    let partly = run(&model, half, &rain(6.0), 0.0, 0.0, 0.1);
    assert!((partly.wetness - open.wetness / 2.0).abs() < 0.01);
    // Snow does not lie under a roof either.
    let cold = WeatherState {
        temperature_c: -5.0,
        ..rain(4.0)
    };
    assert_eq!(run(&model, roofed, &cold, 0.0, 0.0, 6.0).snow_m, 0.0);
    // Wet ground under a roof dries, but slower than in the sun.
    let wet_roofed = SurfaceSample {
        wetness: 1.0,
        exposure: 0.0,
        ..SurfaceSample::default()
    };
    let wet_open = SurfaceSample {
        wetness: 1.0,
        ..SurfaceSample::default()
    };
    let sunny = fair(20.0, 0.4);
    let (shade, sun) = (
        run(&model, wet_roofed, &sunny, 3.0, 60.0, 2.0),
        run(&model, wet_open, &sunny, 3.0, 60.0, 2.0),
    );
    assert!(shade.wetness < 1.0 && shade.wetness > sun.wetness);
}

#[test]
fn snow_lies_below_freezing_and_melts_into_the_ground() {
    let model = WetnessModel::default();
    let snowing = WeatherState {
        precip_mm_per_h: 2.0,
        ..WeatherState::of_kind(WeatherKind::Snow, 0.5, -4.0, 0.8)
    };
    assert!(snowing.temperature_c < model.snow_below_c);
    // 2 mm/h of water is 2 cm of snow an hour, and the ground under it stays as it was.
    let five = run(&model, SurfaceSample::default(), &snowing, 0.0, 0.0, 5.0);
    assert!((five.snow_m - 0.10).abs() < 0.002, "{}", five.snow_m);
    assert_eq!((five.wetness, five.puddle), (0.0, 0.0));
    // It stops at the cap.
    let deep = run(&model, SurfaceSample::default(), &snowing, 0.0, 0.0, 100.0);
    assert_eq!(deep.snow_m, model.snow_cap_m);
    // Cold and dry: it keeps.
    let kept = run(&model, five, &fair(-8.0, 0.5), 2.0, 20.0, 24.0);
    assert_eq!(kept.snow_m, five.snow_m);
    // A thaw melts it, faster when warmer, and the meltwater wets the ground.
    let humid_thaw = |t: f32| fair(t, 1.0); // saturated air, so nothing evaporates
    let cool = run(&model, five, &humid_thaw(2.5), 0.0, 0.0, 4.0);
    let warm = run(&model, five, &humid_thaw(8.5), 0.0, 0.0, 4.0);
    assert!(cool.snow_m < five.snow_m && warm.snow_m < cool.snow_m);
    // 0.4 mm/h per degree: two degrees over for four hours is 3.2 mm, 3.2 cm of snow.
    assert!((five.snow_m - cool.snow_m - 0.032).abs() < 0.002);
    assert!(warm.wetness == 1.0 && warm.puddle > 0.0);
    let gone = run(&model, five, &humid_thaw(8.5), 0.0, 0.0, 48.0);
    assert_eq!(gone.snow_m, 0.0);
    // Rain on snow above freezing falls as water.
    let rain_on_snow = run(&model, five, &rain(10.0), 0.0, 0.0, 0.5);
    assert!(rain_on_snow.wetness == 1.0 && rain_on_snow.snow_m < five.snow_m);
}

#[test]
fn a_step_is_pure_and_in_range_whatever_it_is_given() {
    let model = WetnessModel::default();
    let mut rng = Rng::stream(77, StreamId::from_name("test.wetness"));
    let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0e30, 1.0e30];
    let any = |rng: &mut Rng, lo: f32, hi: f32| {
        if rng.chance(0.1) {
            odd[rng.range_u32(0..5) as usize]
        } else {
            lo + (hi - lo) * rng.f32()
        }
    };
    for _ in 0..20_000 {
        let surface = SurfaceSample {
            wetness: any(&mut rng, -0.5, 1.5),
            puddle: any(&mut rng, -0.5, 1.5),
            snow_m: any(&mut rng, -1.0, 3.0),
            mud: any(&mut rng, -0.5, 1.5),
            exposure: any(&mut rng, -0.5, 1.5),
        };
        let weather = WeatherState {
            kind: WeatherKind::ALL[rng.range_u32(0..8) as usize],
            intensity: any(&mut rng, 0.0, 1.0),
            cloud_cover: any(&mut rng, 0.0, 1.0),
            precip_mm_per_h: any(&mut rng, -5.0, 80.0),
            fog_density: any(&mut rng, 0.0, 1.0),
            temperature_c: any(&mut rng, -40.0, 50.0),
            humidity: any(&mut rng, -0.2, 1.2),
            lightning_per_min: 0.0,
        };
        let (wind, sun, dt) = (
            any(&mut rng, -5.0, 60.0),
            any(&mut rng, -90.0, 120.0),
            any(&mut rng, -10.0, 4_000.0),
        );
        let out = model.step(surface, &weather, wind, sun, dt);
        assert_eq!(out, model.step(surface, &weather, wind, sun, dt));
        for value in [out.wetness, out.puddle, out.mud, out.exposure] {
            assert!((0.0..=1.0).contains(&value), "{out:?}");
        }
        assert!((0.0..=model.snow_cap_m).contains(&out.snow_m), "{out:?}");
        // A puddle stands only on soaked ground.
        assert!(out.puddle == 0.0 || out.wetness == 1.0, "{out:?}");
    }
}

/// A clear-sky climate, so only what a test adds is wet.
fn always_clear() -> ClimateProfile {
    let mut row = [0.0; 8];
    row[WeatherKind::Clear.index()] = 1.0;
    ClimateProfile {
        probabilities: SeasonTable::uniform(row),
        ..ClimateProfile::temperate()
    }
}

fn clear_grid() -> (WeatherGrid, WorldClock, SeasonCalendar) {
    let mut grid =
        WeatherGrid::new(WeatherGridDesc::centred(8, 8, 2048, 4), always_clear()).unwrap();
    let clock = WorldClock::at(0, 150, 12.0);
    let calendar = SeasonCalendar::default();
    grid.update(&clock, &calendar);
    (grid, clock, calendar)
}

#[test]
fn regions_under_a_storm_get_wet_and_the_rest_stay_dry() {
    let (mut grid, mut clock, calendar) = clear_grid();
    let mut wetness = SurfaceWetness::default();
    // Before the first update: dry open ground everywhere.
    assert_eq!(wetness.sample(at(0.0, 0.0)), SurfaceSample::default());
    assert_eq!(wetness.region(RegionId(0)), None);
    let under = RegionId(27);
    let centre = grid.region_centre(under).unwrap();
    grid.spawn_front(WeatherFront::new(
        FrontKind::StormCell,
        centre,
        Vec3::ZERO,
        5_000.0,
    ))
    .unwrap();
    let drivers = WetnessDrivers::default();
    wetness.update(&grid, drivers);
    // One game hour of ticks at two game seconds each.
    for _ in 0..1_800 {
        clock.set_seconds(clock.game_seconds + 2.0);
        grid.update(&clock, &calendar);
        wetness.update(&grid, drivers);
    }
    assert_eq!(wetness.at_s(), clock.game_seconds);
    let soaked = wetness.region(under).unwrap();
    assert_eq!(soaked.wetness, 1.0);
    assert!(soaked.puddle > 0.5);
    let far = wetness.region(RegionId(0)).unwrap();
    assert_eq!((far.wetness, far.puddle), (0.0, 0.0));
    // Sampling blends between region centres, like the weather.
    assert_eq!(wetness.sample(centre), wetness.sample_coarse(centre));
    assert!((wetness.sample_coarse(centre).puddle - soaked.puddle).abs() < 1e-5);
    let mut last = soaked.puddle + soaked.wetness;
    for cells in 1..=4 {
        let s = wetness.sample_coarse(at(centre.0.x + 2048.0 * f64::from(cells), centre.0.z));
        assert!(s.puddle + s.wetness <= last + 1e-5);
        last = s.puddle + s.wetness;
        assert_eq!(s.exposure, 1.0);
    }
    assert_eq!(
        wetness.sample_coarse(at(1.0e9, 1.0e9)),
        wetness.region(RegionId(63)).unwrap()
    );
    assert_eq!(wetness.sample_coarse(at(f64::NAN, 0.0)).exposure, 1.0);

    // The storm ends; a sunny afternoon and the night dry it out.
    let front = grid.fronts().next().unwrap().0;
    grid.despawn_front(front);
    let sunny = WetnessDrivers {
        sun_elevation_deg: 55.0,
        wind_speed_m_s: 5.0,
    };
    let mut seen = soaked;
    for _ in 0..(48 * 60) {
        clock.set_seconds(clock.game_seconds + 60.0);
        grid.update(&clock, &calendar);
        wetness.update(&grid, sunny);
        let now = wetness.region(under).unwrap();
        assert!(now.wetness <= seen.wetness && now.puddle <= seen.puddle);
        seen = now;
    }
    assert_eq!((seen.wetness, seen.puddle), (0.0, 0.0));
}

#[test]
fn the_surface_integrates_the_same_whatever_the_update_rate() {
    let run = |step_s: f64| {
        let (mut grid, mut clock, calendar) = clear_grid();
        grid.push_override(WeatherOverride::region(
            RANK_MISSION,
            RegionId(10),
            rain(3.0),
        ));
        let mut wetness = SurfaceWetness::default();
        wetness.update(&grid, WetnessDrivers::default());
        let mut left = 1_800.0f64;
        while left > 1e-9 {
            let dt = step_s.min(left);
            clock.set_seconds(clock.game_seconds + dt);
            grid.update(&clock, &calendar);
            wetness.update(&grid, WetnessDrivers::default());
            left -= dt;
        }
        wetness.region(RegionId(10)).unwrap()
    };
    // Steady weather: a 60 Hz clock at 1:1, a fast clock and one long step agree closely.
    let (tick, fast, long) = (run(1.0 / 60.0), run(2.0), run(1_800.0));
    assert!(tick.wetness > 0.5 && tick.wetness < 1.0, "{}", tick.wetness);
    assert!((tick.wetness - fast.wetness).abs() < 1e-3);
    assert!((tick.wetness - long.wetness).abs() < 1e-3);
    // The same run twice is the same to the bit.
    assert_eq!(run(2.0), fast);
}

#[test]
fn a_set_clock_does_not_flood_or_bake_the_ground() {
    let (mut grid, mut clock, calendar) = clear_grid();
    grid.push_override(WeatherOverride::world(RANK_MISSION, rain(10.0)));
    let mut wetness = SurfaceWetness::default();
    wetness.update(&grid, WetnessDrivers::default());
    clock.set_seconds(clock.game_seconds + 600.0);
    grid.update(&clock, &calendar);
    wetness.update(&grid, WetnessDrivers::default());
    let before = wetness.region(RegionId(0)).unwrap();
    assert!(before.wetness > 0.5);
    // A jump past the limit, and a jump back: the time moves, the ground does not.
    for jump in [WETNESS_CATCH_UP_LIMIT_S + 86_400.0, -30.0 * 86_400.0] {
        clock.set_seconds(clock.game_seconds + jump);
        grid.update(&clock, &calendar);
        wetness.update(&grid, WetnessDrivers::default());
        assert_eq!(wetness.region(RegionId(0)).unwrap(), before);
        assert_eq!(wetness.at_s(), clock.game_seconds);
    }
    // A long stretch inside the limit is integrated in bounded steps.
    clock.set_seconds(clock.game_seconds + 86_400.0);
    grid.update(&clock, &calendar);
    wetness.update(&grid, WetnessDrivers::default());
    assert_eq!(wetness.region(RegionId(0)).unwrap().puddle, 1.0);
    // set_region cleans what it is given; a grid of another size starts dry.
    wetness.set_region(
        RegionId(3),
        SurfaceSample {
            wetness: 9.0,
            puddle: f32::NAN,
            snow_m: 50.0,
            mud: -1.0,
            exposure: 0.5,
        },
    );
    let set = wetness.region(RegionId(3)).unwrap();
    assert_eq!(
        (set.wetness, set.puddle, set.snow_m, set.mud, set.exposure),
        (1.0, 0.0, wetness.model().snow_cap_m, 0.0, 0.5)
    );
    wetness.set_region(RegionId(999), SurfaceSample::default());
    let mut small =
        WeatherGrid::new(WeatherGridDesc::centred(2, 2, 2048, 1), always_clear()).unwrap();
    small.update(&clock, &calendar);
    wetness.update(&small, WetnessDrivers::default());
    assert_eq!(wetness.region(RegionId(3)), Some(SurfaceSample::default()));
    assert_eq!(wetness.region(RegionId(4)), None);
}

#[test]
fn the_model_reads_from_ron_and_keeps_its_defaults() {
    let model: WetnessModel = euc_reflect::from_ron("(saturation_mm: 0.5)").unwrap();
    assert_eq!(model.saturation_mm, 0.5);
    assert_eq!(
        model.puddle_capacity_mm,
        WetnessModel::default().puddle_capacity_mm
    );
    // Thin ground soaks sooner.
    let quick = run(&model, SurfaceSample::default(), &rain(6.0), 0.0, 0.0, 0.05);
    let slow = run(
        &WetnessModel::default(),
        SurfaceSample::default(),
        &rain(6.0),
        0.0,
        0.0,
        0.05,
    );
    assert!(quick.wetness > slow.wetness * 3.0);
    assert_eq!(SurfaceWetness::new(model).model(), &model);
}

#[test]
fn the_plugin_wets_the_ground_under_the_grids_rain() {
    let world = Arc::new(Mutex::new(World::new(WorldDesc::default())));
    {
        let mut world = world.lock().unwrap();
        let mut grid =
            WeatherGrid::new(WeatherGridDesc::centred(4, 4, 2048, 1), always_clear()).unwrap();
        grid.push_override(WeatherOverride::region(
            RANK_MISSION,
            RegionId(5),
            rain(8.0),
        ));
        world.insert_resource(grid);
        world.insert_resource(SurfaceWetness::default());
    }
    let mut app = App::new(AppDesc {
        mode: AppMode::Headless,
        workers: Some(1),
        ..AppDesc::default()
    })
    .unwrap();
    app.add_plugin(
        &WeatherPlugin::new(Arc::clone(&world))
            .with_clock(WorldClock::new(86_400.0 * 150.0, 120.0)),
    )
    .unwrap();
    // Half a game hour at 120x.
    app.step_ticks(app.clock().tick_rate() * 15);
    let world = world.lock().unwrap();
    let clock = *world.resource::<WorldClock>().unwrap();
    let wetness = world.resource::<SurfaceWetness>().unwrap();
    assert_eq!(wetness.at_s(), clock.game_seconds);
    assert_eq!(wetness.region(RegionId(5)).unwrap().wetness, 1.0);
    assert_eq!(wetness.region(RegionId(0)).unwrap().wetness, 0.0);
}
