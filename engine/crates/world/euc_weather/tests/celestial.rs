//! WTHR-02: sun, moon and stars against the golden table, and the game year.

use std::sync::{Arc, Mutex};

use euc_ecs::{World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode};
use euc_math::Vec3;
use euc_weather::{
    celestial, celestial_at_julian_day, CelestialSettings, CelestialState, EnvError, SkyPosition,
    WeatherPlugin, WorldClock, DEFAULT_AXIAL_TILT_DEG,
};

/// The golden table. `tests/data/celestial_golden.txt` says where each column comes from.
const GOLDEN: &str = include_str!("data/celestial_golden.txt");

/// The spec's budgets: the sun within 0.05° of the NOAA table (hard limit 0.1°), the moon
/// within 0.5° (hard limit 1.0°).
const SUN_TARGET_DEG: f64 = 0.05;
const MOON_TARGET_DEG: f64 = 0.5;

/// The angle between two sky positions given as azimuth and elevation, in degrees.
fn separation(a: (f64, f64), b: (f64, f64)) -> f64 {
    let unit = |(az, el): (f64, f64)| {
        let (az, el) = (az.to_radians(), el.to_radians());
        [az.sin() * el.cos(), el.sin(), az.cos() * el.cos()]
    };
    let (a, b) = (unit(a), unit(b));
    let dot: f64 = (0..3).map(|i| a[i] * b[i]).sum();
    dot.clamp(-1.0, 1.0).acos().to_degrees()
}

fn angles(position: &SkyPosition) -> (f64, f64) {
    (
        f64::from(position.azimuth_deg),
        f64::from(position.elevation_deg),
    )
}

struct Row {
    body: String,
    values: Vec<f64>,
}

fn golden_rows() -> Vec<Row> {
    GOLDEN
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| {
            let mut fields = line.split_whitespace();
            let body = fields.next().unwrap().to_string();
            let values = fields.map(|f| f.parse().unwrap()).collect();
            Row { body, values }
        })
        .collect()
}

#[test]
fn test_solar_table() {
    let rows = golden_rows();
    let (mut worst_noaa, mut worst_ephemeris, mut count) = (0.0f64, 0.0f64, 0);
    let mut latitudes = std::collections::BTreeSet::new();
    for row in rows.iter().filter(|row| row.body == "sun") {
        let v = &row.values;
        let state = celestial_at_julian_day(v[0], &CelestialSettings::new(v[1], v[2]));
        worst_noaa = worst_noaa.max(separation(angles(&state.sun), (v[3], v[4])));
        worst_ephemeris = worst_ephemeris.max(separation(angles(&state.sun), (v[5], v[6])));
        latitudes.insert((v[1] * 100.0) as i64);
        count += 1;
    }
    // 24 hours at three latitudes on six dates.
    assert_eq!(count, 24 * 3 * 6);
    assert_eq!(latitudes.len(), 3);
    assert!(
        worst_noaa <= SUN_TARGET_DEG,
        "sun is {worst_noaa}° from the NOAA table"
    );
    // The independent ephemeris column agrees too, so the table itself is not the model.
    assert!(
        worst_ephemeris <= SUN_TARGET_DEG,
        "sun is {worst_ephemeris}° from the ephemeris"
    );
}

/// The table's moon is seen from the surface: without the observer's parallax the model
/// would miss it by up to a degree.
#[test]
fn test_lunar_table() {
    let rows = golden_rows();
    let (mut worst, mut worst_lit, mut count) = (0.0f64, 0.0f64, 0);
    for row in rows.iter().filter(|row| row.body == "moon") {
        let v = &row.values;
        let state = celestial_at_julian_day(v[0], &CelestialSettings::new(v[1], v[2]));
        worst = worst.max(separation(angles(&state.moon), (v[3], v[4])));
        worst_lit = worst_lit.max((f64::from(state.moon_illumination) - v[5]).abs());
        count += 1;
    }
    assert_eq!(count, 24 * 3 * 6);
    assert!(worst <= MOON_TARGET_DEG, "moon is {worst}° from the table");
    assert!(worst_lit <= 0.01, "lit share is {worst_lit} off");
}

#[test]
fn the_direction_vector_matches_the_angles_and_the_axes() {
    // Due north on the horizon is −Z, due east +X, the zenith +Y.
    let close = |a: Vec3, b: Vec3| (a - b).length() < 1e-6;
    assert!(close(
        SkyPosition::from_angles(0.0, 0.0).direction(),
        -Vec3::Z
    ));
    assert!(close(
        SkyPosition::from_angles(90.0, 0.0).direction(),
        Vec3::X
    ));
    assert!(close(
        SkyPosition::from_angles(180.0, 0.0).direction(),
        Vec3::Z
    ));
    assert!(close(
        SkyPosition::from_angles(123.0, 90.0).direction(),
        Vec3::Y
    ));
    let settings = CelestialSettings::new(45.0, 0.0);
    for hour in 0..24 {
        let state = celestial(&WorldClock::at(0, 100, hour as f32 + 0.25), &settings);
        for body in [state.sun, state.moon] {
            let again = SkyPosition::from_angles(
                f64::from(body.azimuth_deg),
                f64::from(body.elevation_deg),
            );
            assert!((body.direction() - again.direction()).length() < 1e-4);
            assert!((body.direction().length() - 1.0).abs() < 1e-5);
            assert!((0.0..360.0).contains(&body.azimuth_deg));
            assert_eq!(body.is_up(), body.direction().y > 0.0);
        }
    }
}

#[test]
fn the_sun_follows_the_clock_and_the_seasons() {
    let north = CelestialSettings::new(45.0, 0.0);
    // Local mean time: the sun is highest near 12:00 on the clock, due south in the north.
    for day in [1u16, 80, 172, 266, 355] {
        let noon = celestial(&WorldClock::at(0, day, 12.0), &north).sun;
        assert!(
            (noon.azimuth_deg - 180.0).abs() < 5.0,
            "day {day}: {}",
            noon.azimuth_deg
        );
        let morning = celestial(&WorldClock::at(0, day, 9.0), &north).sun;
        let evening = celestial(&WorldClock::at(0, day, 15.0), &north).sun;
        assert!(morning.elevation_deg < noon.elevation_deg);
        assert!(evening.elevation_deg < noon.elevation_deg);
        // It rises in the east and sets in the west.
        assert!(morning.direction().x > 0.0 && evening.direction().x < 0.0);
        let midnight = celestial(&WorldClock::at(0, day, 0.0), &north).sun;
        assert!(!midnight.is_up());
    }
    // Noon height: 90 − latitude ± tilt at the solstices, 90 − latitude at the equinoxes.
    let noon = |day: u16, settings: &CelestialSettings| {
        celestial(&WorldClock::at(0, day, 12.0), settings)
            .sun
            .elevation_deg
    };
    assert!((noon(172, &north) - (45.0 + 23.44)).abs() < 0.2);
    assert!((noon(355, &north) - (45.0 - 23.44)).abs() < 0.2);
    assert!((noon(80, &north) - 45.0).abs() < 0.5);
    // South of the equator the seasons swap and the noon sun is in the north.
    let south = CelestialSettings::new(-45.0, 0.0);
    assert!(noon(355, &south) > noon(172, &south) + 40.0);
    let southern_noon = celestial(&WorldClock::at(0, 172, 12.0), &south).sun;
    assert!(southern_noon.azimuth_deg < 5.0 || southern_noon.azimuth_deg > 355.0);
    // A world with no tilt has no seasons.
    let upright = north.with_axial_tilt(0.0);
    assert!((noon(172, &upright) - noon(355, &upright)).abs() < 0.01);
    assert!((noon(172, &upright) - 45.0).abs() < 0.01);
    // Longitude on local mean time does not move clock noon; a civil zone does.
    let east = CelestialSettings::new(45.0, 120.0);
    assert!((noon(100, &east) - noon(100, &north)).abs() < 0.3);
    let zoned = CelestialSettings::new(45.0, 120.0).with_utc_offset(7.0);
    let zoned_sun = celestial(&WorldClock::at(0, 100, 12.0), &zoned).sun;
    assert!(zoned_sun.azimuth_deg > 195.0, "{}", zoned_sun.azimuth_deg);
}

#[test]
fn every_game_year_is_the_same_and_nothing_jumps_at_the_new_year() {
    let settings = CelestialSettings::default();
    // The sun repeats exactly from year to year.
    for (day, hour) in [(1u16, 0.0f32), (80, 6.5), (200, 13.0), (365, 23.5)] {
        let first = celestial(&WorldClock::at(0, day, hour), &settings);
        let later = celestial(&WorldClock::at(250, day, hour), &settings);
        assert_eq!(first.sun, later.sun, "day {day}");
        assert_eq!(first.sidereal_angle_rad, later.sidereal_angle_rad);
    }
    // Across the new year, a minute apart, the sun and the stars move by a minute's worth.
    let before = celestial(&WorldClock::at(0, 365, 24.0 - 1.0 / 60.0), &settings);
    let after = celestial(&WorldClock::at(1, 1, 0.0), &settings);
    assert!((before.sun.direction() - after.sun.direction()).length() < 0.006);
    let turn =
        (after.sidereal_angle_rad - before.sidereal_angle_rad).rem_euclid(std::f32::consts::TAU);
    assert!(turn > 0.003 && turn < 0.006, "{turn}");
    // The solstice stays on its day: the highest noon of year 300 is still day 172 ± 1.
    let highest = (1..=365u16)
        .max_by(|a, b| {
            let at = |d: &u16| {
                celestial(&WorldClock::at(300, *d, 12.0), &settings)
                    .sun
                    .elevation_deg
            };
            at(a).total_cmp(&at(b))
        })
        .unwrap();
    assert!((171..=173).contains(&highest), "{highest}");
}

#[test]
fn the_moon_cycles_through_its_phases_about_every_29_and_a_half_days() {
    let settings = CelestialSettings::default();
    // Count new moons (phase wrapping from near 1 to near 0) over ten game years, by the hour.
    let mut clock = WorldClock::new(0.0, 1.0);
    let mut last = celestial(&clock, &settings).moon_phase;
    let (mut new_moons, mut first, mut latest) = (0u32, 0.0f64, 0.0f64);
    let hours = 10 * 365 * 24;
    for hour in 1..=hours {
        clock.set_seconds(f64::from(hour) * 3600.0);
        let state = celestial(&clock, &settings);
        assert!((0.0..1.0).contains(&state.moon_phase));
        assert!((0.0..=1.0).contains(&state.moon_illumination));
        if state.moon_phase < 0.25 && last > 0.75 {
            new_moons += 1;
            if new_moons == 1 {
                first = clock.game_seconds;
            }
            latest = clock.game_seconds;
        }
        // Lit share follows the phase: dark when new, full at half way.
        if (state.moon_phase - 0.5).abs() < 0.01 {
            assert!(state.moon_illumination > 0.98);
        }
        if state.moon_phase < 0.01 {
            assert!(state.moon_illumination < 0.02);
        }
        last = state.moon_phase;
    }
    let month_days = (latest - first) / f64::from(new_moons - 1) / 86_400.0;
    assert!(
        (month_days - 29.53).abs() < 0.05,
        "the month is {month_days} days"
    );
    // A full moon is opposite the sun: up at midnight.
    let mut seen_full = false;
    for day in 1..=60u16 {
        let state = celestial(&WorldClock::at(0, day, 0.0), &settings);
        if (state.moon_phase - 0.5).abs() < 0.02 {
            assert!(state.moon.is_up() && !state.sun.is_up());
            seen_full = true;
        }
    }
    assert!(seen_full);
}

#[test]
fn the_stars_turn_once_a_sidereal_day_about_the_pole() {
    let settings = CelestialSettings::new(52.0, 13.0);
    let state = celestial(&WorldClock::at(0, 40, 3.0), &settings);
    // The pole is due north, as high as the latitude.
    let pole = state.celestial_pole;
    assert_eq!(pole[0], 0.0);
    assert!((pole[1].atan2(-pole[2]).to_degrees() - 52.0).abs() < 1e-4);
    // In a day of 24 hours the stars turn a little more than once: 360° × 366.2422 / 365.2422.
    let a = celestial(&WorldClock::at(0, 40, 0.0), &settings).sidereal_angle_rad;
    let b = celestial(&WorldClock::at(0, 41, 0.0), &settings).sidereal_angle_rad;
    let extra = (b - a).rem_euclid(std::f32::consts::TAU).to_degrees();
    assert!((extra - 0.9856).abs() < 0.05, "{extra}");
    // The sun is on the meridian when the sidereal angle equals its right ascension; at the
    // March equinox that is 0, so local noon has a sidereal angle near 0 (or a full turn).
    let equinox = celestial(
        &WorldClock::at(0, 79, 12.0),
        &CelestialSettings::new(0.0, 0.0),
    );
    let angle = equinox.sidereal_angle_rad.to_degrees();
    assert!(!(5.0..=355.0).contains(&angle), "{angle}");
}

#[test]
fn the_model_is_pure_and_survives_odd_input() {
    let settings = CelestialSettings::new(-33.87, 151.21).with_utc_offset(10.0);
    let clock = WorldClock::at(7, 222, 17.25);
    assert_eq!(celestial(&clock, &settings), celestial(&clock, &settings));
    // Poles, the date line, bad numbers: finite unit vectors, never a panic.
    let odd = [
        CelestialSettings::new(90.0, 0.0),
        CelestialSettings::new(-90.0, 180.0),
        CelestialSettings::new(0.0, -180.0).with_axial_tilt(90.0),
        CelestialSettings {
            latitude_deg: f64::NAN,
            longitude_deg: f64::INFINITY,
            axial_tilt_deg: -5.0,
            utc_offset_hours: 1.0e9,
        },
    ];
    for settings in odd {
        for seconds in [0.0, 1.0, 86_399.999, 3.0e9, 1.0e15] {
            let state = celestial(&WorldClock::new(seconds, 1.0), &settings);
            for v in [state.sun.direction(), state.moon.direction()] {
                assert!((v.length() - 1.0).abs() < 1e-4, "{v:?}");
            }
            assert!(state.sidereal_angle_rad.is_finite());
            assert!(state.sidereal_angle_rad < std::f32::consts::TAU);
        }
        assert!(celestial_at_julian_day(f64::NAN, &settings)
            .sun
            .elevation_deg
            .is_finite());
    }
    let cleaned = odd[3].cleaned();
    assert_eq!(
        (
            cleaned.latitude_deg,
            cleaned.longitude_deg,
            cleaned.axial_tilt_deg,
            cleaned.utc_offset_hours
        ),
        (0.0, 0.0, 0.0, 14.0)
    );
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
fn latitude_longitude_and_tilt_come_from_the_games_settings() {
    use euc_reflect::settings::SettingValue::{Float, Text};
    // Unset: the climate profile's place when there is one, the default when not; the file's
    // default tilt is the code's.
    let defaults = resolved(&[]);
    assert_eq!(
        CelestialSettings::from_settings(&defaults, None).unwrap(),
        CelestialSettings::default()
    );
    assert_eq!(
        defaults.get("env.axial_tilt_deg").unwrap().as_f64(),
        Some(DEFAULT_AXIAL_TILT_DEG)
    );
    assert_eq!(
        CelestialSettings::from_settings(&defaults, Some((-12.5, 131.0))).unwrap(),
        CelestialSettings::new(-12.5, 131.0)
    );
    // Set: the settings win over the profile.
    let set = resolved(&[
        ("env.latitude_deg", Text(" 64.1 ".into())),
        ("env.longitude_deg", Text("-21.9".into())),
        ("env.axial_tilt_deg", Float(10.0)),
    ]);
    assert_eq!(
        CelestialSettings::from_settings(&set, Some((1.0, 2.0))).unwrap(),
        CelestialSettings::new(64.1, -21.9).with_axial_tilt(10.0)
    );
    for (key, text) in [
        ("env.latitude_deg", "north"),
        ("env.latitude_deg", "91"),
        ("env.longitude_deg", "-181"),
        ("env.longitude_deg", "NaN"),
    ] {
        let bad = resolved(&[(key, Text(text.into()))]);
        assert!(
            matches!(
                CelestialSettings::from_settings(&bad, None),
                Err(EnvError::BadSetting { key: k, .. }) if k == key
            ),
            "{key} = {text}"
        );
    }
}

#[test]
fn the_plugin_keeps_the_sky_in_step_with_the_clock() {
    let world = Arc::new(Mutex::new(World::new(WorldDesc::default())));
    let settings = CelestialSettings::new(10.0, 20.0);
    world.lock().unwrap().insert_resource(settings);
    let mut app = App::new(AppDesc {
        mode: AppMode::Headless,
        workers: Some(1),
        ..AppDesc::default()
    })
    .unwrap();
    app.add_plugin(&WeatherPlugin::new(Arc::clone(&world)))
        .unwrap();
    {
        // Installed with the sky of the starting clock, at the place already in the world.
        let world = world.lock().unwrap();
        assert_eq!(world.resource::<CelestialSettings>(), Some(&settings));
        let clock = *world.resource::<WorldClock>().unwrap();
        assert_eq!(
            world.resource::<CelestialState>(),
            Some(&celestial(&clock, &settings))
        );
    }
    app.step_ticks(600);
    let world = world.lock().unwrap();
    let clock = *world.resource::<WorldClock>().unwrap();
    assert!(clock.game_seconds > 500.0);
    assert_eq!(
        world.resource::<CelestialState>(),
        Some(&celestial(&clock, &settings))
    );
    assert!(world.resource_value("CelestialState").unwrap().is_some());
}
