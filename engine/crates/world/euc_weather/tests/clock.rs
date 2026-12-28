//! WTHR-01: the world clock, the calendar and the kernel plugin.

use std::sync::{Arc, Mutex};

use euc_ecs::{World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode, FramePhase};
use euc_math::{Rng, StreamId};
use euc_weather::{
    install_weather, tick_weather, EnvError, Season, SeasonCalendar, WeatherPlugin, WorldClock,
    DEFAULT_TIME_SCALE, MAX_TIME_SCALE, SECONDS_PER_DAY, SECONDS_PER_YEAR, WEATHER_PLUGIN,
    WEATHER_TICK_ORDER,
};

fn headless(tick_rate: u32) -> App {
    App::new(AppDesc {
        mode: AppMode::Headless,
        workers: Some(1),
        tick_rate,
        ..AppDesc::default()
    })
    .unwrap()
}

fn app_with_clock(tick_rate: u32, clock: WorldClock) -> (App, Arc<Mutex<World>>) {
    let world = Arc::new(Mutex::new(World::new(WorldDesc::default())));
    let mut app = headless(tick_rate);
    app.add_plugin(&WeatherPlugin::new(Arc::clone(&world)).with_clock(clock))
        .unwrap();
    (app, world)
}

fn seconds(world: &Arc<Mutex<World>>) -> f64 {
    world
        .lock()
        .unwrap()
        .resource::<WorldClock>()
        .unwrap()
        .game_seconds
}

#[test]
fn advance_scales_pauses_and_ignores_bad_input() {
    let mut clock = WorldClock::default();
    assert_eq!(clock.time_scale, DEFAULT_TIME_SCALE);
    clock.advance(0.5);
    assert_eq!(clock.game_seconds, 60.0);

    clock.time_scale = 1.0;
    clock.advance(0.25);
    assert_eq!(clock.game_seconds, 60.25);

    // Bad tick lengths do nothing.
    for dt in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        clock.advance(dt);
    }
    assert_eq!(clock.game_seconds, 60.25);

    // Paused: nothing moves, and the scale is kept for the resume.
    clock.paused = true;
    clock.advance(10.0);
    assert_eq!(clock.game_seconds, 60.25);
    assert_eq!(clock.time_scale, 1.0);
    clock.paused = false;

    // A frozen clock, and scales outside the range.
    clock.time_scale = 0.0;
    clock.advance(1.0);
    assert_eq!(clock.game_seconds, 60.25);
    clock.time_scale = -5.0;
    clock.advance(1.0);
    assert_eq!(clock.game_seconds, 60.25);
    clock.time_scale = f64::NAN;
    clock.advance(1.0);
    assert_eq!(clock.game_seconds, 60.25);
    clock.time_scale = 1.0e9;
    clock.advance(1.0);
    assert_eq!(clock.game_seconds, 60.25 + MAX_TIME_SCALE);
    clock.time_scale = f64::INFINITY;
    assert_eq!(clock.effective_time_scale(), MAX_TIME_SCALE);
}

#[test]
fn set_seconds_and_scale_clean_their_input() {
    let mut clock = WorldClock::new(100.0, 2.0);
    clock.set_seconds(-3.0);
    assert_eq!(clock.game_seconds, 0.0);
    clock.set_seconds(42.0);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        clock.set_seconds(bad);
        assert_eq!(clock.game_seconds, 42.0);
    }
    clock.set_time_scale(f64::NAN);
    assert_eq!(clock.time_scale, 0.0);
    clock.set_time_scale(5000.0);
    assert_eq!(clock.time_scale, MAX_TIME_SCALE);
    clock.set_time_scale(-1.0);
    assert_eq!(clock.time_scale, 0.0);

    // A field written past the setters still reads in range.
    let odd = WorldClock {
        game_seconds: f64::NAN,
        time_scale: 1.0,
        paused: false,
    };
    assert_eq!(odd.seconds(), 0.0);
    assert_eq!(odd.day_of_year(), 1);
    assert_eq!(odd.hour(), 0.0);
    let negative = WorldClock {
        game_seconds: -500.0,
        ..odd
    };
    assert_eq!(negative.day_of_year(), 1);
    assert_eq!(negative.hour(), 0.0);
}

#[test]
fn calendar_values_are_derived_from_game_seconds() {
    let epoch = WorldClock::new(0.0, 1.0);
    assert_eq!(
        (epoch.hour(), epoch.day(), epoch.day_of_year(), epoch.year()),
        (0.0, 0, 1, 0)
    );

    let clock = WorldClock::new(SECONDS_PER_DAY * 1.5, 1.0);
    assert_eq!(clock.hour(), 12.0);
    assert_eq!(clock.day(), 1);
    assert_eq!(clock.day_of_year(), 2);
    assert_eq!(clock.seconds_of_day(), 43_200.0);

    // The last day of year 0, then the first of year 1.
    let last = WorldClock::new(SECONDS_PER_YEAR - 1.0, 1.0);
    assert_eq!((last.day_of_year(), last.year()), (365, 0));
    assert!(last.hour() < 24.0 && last.hour() > 23.99);
    let first = WorldClock::new(SECONDS_PER_YEAR, 1.0);
    assert_eq!((first.day_of_year(), first.year()), (1, 1));
    assert_eq!(first.hour(), 0.0);

    // `at` is the inverse.
    let at = WorldClock::at(3, 200, 18.5);
    assert_eq!((at.year(), at.day_of_year(), at.hour()), (3, 200, 18.5));
    assert_eq!(WorldClock::at(0, 0, f32::NAN).day_of_year(), 1);
    assert_eq!(WorldClock::at(0, 900, 0.0).day_of_year(), 365);

    // The hour never reaches 24, even on the last representable instant of a day, and far
    // from the epoch.
    let mut rng = Rng::stream(11, StreamId::from_name("test.hours"));
    for _ in 0..10_000 {
        let day = f64::from(rng.range_u32(0..4_000_000));
        let edge = WorldClock::new(day * SECONDS_PER_DAY + 86_399.999_999_9, 1.0);
        assert!((0.0..24.0).contains(&edge.hour()), "{}", edge.hour());
        assert!((1..=365).contains(&edge.day_of_year()));
    }
}

#[test]
fn seasons_follow_the_calendar_in_both_hemispheres() {
    let north = SeasonCalendar::default();
    assert_eq!(north, SeasonCalendar::northern());
    let cases = [
        (1, Season::Winter),
        (79, Season::Winter),
        (80, Season::Spring),
        (171, Season::Spring),
        (172, Season::Summer),
        (265, Season::Summer),
        (266, Season::Autumn),
        (354, Season::Autumn),
        (355, Season::Winter),
        (365, Season::Winter),
    ];
    let south = SeasonCalendar::southern();
    let opposite = |s: Season| Season::ALL[(s.index() + 2) % 4];
    for (day, season) in cases {
        assert_eq!(north.season_of(day), season, "day {day}");
        assert_eq!(south.season_of(day), opposite(season), "day {day} south");
        let clock = WorldClock::at(2, day, 12.0);
        assert_eq!(clock.season(&north), season);
    }
    north.validate().unwrap();
    south.validate().unwrap();

    // Progress runs from 0 on a season's first day toward 1, across the new year too.
    assert_eq!(north.season_progress(80), 0.0);
    assert!((north.season_progress(126) - 0.5).abs() < 1e-6);
    assert_eq!(north.season_progress(355), 0.0);
    let jan = north.season_progress(1);
    let march = north.season_progress(79);
    assert!(jan > 0.1 && march > jan && march < 1.0, "{jan} {march}");

    // A calendar that starts the year with spring, and bad ones.
    let even = SeasonCalendar::new(1, 92, 183, 274).unwrap();
    assert_eq!(even.season_of(1), Season::Spring);
    assert_eq!(even.season_of(365), Season::Winter);
    for bad in [
        (0, 92, 183, 274),
        (1, 92, 183, 366),
        (80, 80, 266, 355),
        (80, 266, 172, 355),
        (80, 172, 355, 266),
    ] {
        assert!(
            matches!(
                SeasonCalendar::new(bad.0, bad.1, bad.2, bad.3),
                Err(EnvError::BadCalendar(_))
            ),
            "{bad:?}"
        );
    }
}

/// The module spec's property: over random `time_scale` sequences, `game_seconds` equals the
/// sum of `tick_dt * scale` within 1e-6 relative. 10k cases from a seeded stream.
#[test]
fn random_time_scale_sequences_sum_within_tolerance() {
    let mut rng = Rng::stream(0x5eed, StreamId::from_name("test.time_scale"));
    for case in 0..10_000 {
        let rate = [20.0, 30.0, 60.0, 64.0, 128.0, 240.0][rng.range_u32(0..6) as usize];
        let dt = 1.0 / rate;
        let start = if rng.chance(0.5) {
            0.0
        } else {
            rng.f64() * 100.0 * SECONDS_PER_YEAR
        };
        let mut clock = WorldClock::new(start, 1.0);
        // The reference sum, in compensated (Kahan) arithmetic, kept apart from the start.
        let (mut sum, mut carry) = (0.0f64, 0.0f64);
        let steps = 1 + rng.range_u32(0..400);
        for _ in 0..steps {
            let pick = rng.range_u32(0..10);
            let scale = match pick {
                0 => 0.0,
                1 => 1.0,
                2 => MAX_TIME_SCALE,
                3 => -rng.f64() * 10.0,    // reads as 0
                4 => MAX_TIME_SCALE * 2.0, // reads as the maximum
                _ => rng.f64() * MAX_TIME_SCALE,
            };
            let paused = rng.chance(0.05);
            clock.time_scale = scale;
            clock.paused = paused;
            clock.advance(dt);
            if !paused {
                let term = dt * scale.clamp(0.0, MAX_TIME_SCALE) - carry;
                let next = sum + term;
                carry = (next - sum) - term;
                sum = next;
            }
        }
        let expected = start + sum;
        let error = (clock.game_seconds - expected).abs();
        assert!(
            error <= 1e-6 * expected.abs().max(1.0),
            "case {case}: {} vs {expected}",
            clock.game_seconds
        );
        assert!(clock.game_seconds >= start);
    }
}

/// The wall-time gate: the clock moves by ticks alone. An app stepped with frames of mixed
/// lengths lands on bit-identical `game_seconds` to one stepped the same number of ticks with
/// `step_ticks`, whose frames have no length at all.
#[test]
fn wall_time_does_not_move_the_clock() {
    let start = WorldClock::at(0, 100, 6.0);
    let (mut framed, framed_world) = app_with_clock(60, start);
    let mut rng = Rng::stream(3, StreamId::from_name("test.frames"));
    let before = framed.clock().tick().0;
    for _ in 0..500 {
        // 0 to 50 ms: some frames run no tick, some several.
        framed.step_frames(1, rng.f64() * 0.05);
    }
    // A frame with no time in it runs no tick and moves nothing.
    let held = seconds(&framed_world);
    framed.step_frames(10, 0.0);
    assert_eq!(seconds(&framed_world).to_bits(), held.to_bits());
    let ticks = framed.clock().tick().0 - before;
    assert!(ticks > 300, "the frames should have run ticks: {ticks}");

    let (mut ticked, ticked_world) = app_with_clock(60, start);
    ticked.step_ticks(ticks as u32);
    assert_eq!(
        seconds(&framed_world).to_bits(),
        seconds(&ticked_world).to_bits()
    );
    // And it is the nominal tick, summed.
    let mut by_hand = start;
    for _ in 0..ticks {
        by_hand.advance(1.0 / 60.0);
    }
    assert_eq!(
        seconds(&ticked_world).to_bits(),
        by_hand.game_seconds.to_bits()
    );
    assert!(by_hand.game_seconds > start.game_seconds);
}

/// A client whose kernel clock is nudged for clock sync runs its ticks a little faster in wall
/// time, but tick `n` is the same game time as on its server.
#[test]
fn a_clock_sync_nudge_does_not_change_the_game_time_of_a_tick() {
    let start = WorldClock::new(1000.0, 60.0);
    let (mut server, server_world) = app_with_clock(60, start);
    let (mut client, client_world) = app_with_clock(60, start);
    client
        .frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "test.nudge", |ctx| {
            ctx.request_time_scale_nudge(1.02)
        });
    client.step_ticks(1);
    server.step_ticks(1);
    assert!(client.clock().tick_dt() > server.clock().tick_dt());
    client.step_ticks(599);
    server.step_ticks(599);
    assert_eq!(
        seconds(&client_world).to_bits(),
        seconds(&server_world).to_bits()
    );
}

#[test]
fn the_plugin_inserts_the_clock_once_and_orders_its_tick_before_gameplay() {
    let world = Arc::new(Mutex::new(World::new(WorldDesc::default())));
    // A clock the game put in the world first wins over the plugin's.
    world
        .lock()
        .unwrap()
        .insert_resource(WorldClock::new(500.0, 1.0));
    let mut app = headless(64);
    app.add_plugin(&WeatherPlugin::new(Arc::clone(&world)))
        .unwrap();
    assert!(app.plugins().contains(&WEATHER_PLUGIN));
    assert!(app
        .frame_loop()
        .callbacks()
        .any(|(phase, name)| phase == FramePhase::Tick && name == "weather.tick"));
    const { assert!(WEATHER_TICK_ORDER < -10 && WEATHER_TICK_ORDER > -100) };

    // A callback at order 0, where a game's schedule runs, sees this tick's time already.
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (w, s) = (Arc::clone(&world), Arc::clone(&seen));
    app.frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "test.read", move |_| {
            s.lock().unwrap().push(seconds(&w));
        });
    app.step_ticks(2);
    assert_eq!(*seen.lock().unwrap(), vec![500.015625, 500.03125]);

    {
        let world = world.lock().unwrap();
        assert!(world.resource::<SeasonCalendar>().is_some());
        // Reflected: readable by path for agents and snapshots.
        let value = world.resource_value("WorldClock").unwrap();
        assert!(value.is_some());
    }

    // The same plugin twice is refused by the app.
    assert!(app
        .add_plugin(&WeatherPlugin::new(Arc::clone(&world)))
        .is_err());
}

#[test]
fn a_world_without_an_app_ticks_the_same_way() {
    let mut world = World::new(WorldDesc::default());
    tick_weather(&mut world, 1.0 / 60.0); // no clock: nothing to do, no panic
    install_weather(&mut world, WorldClock::new(0.0, 120.0));
    install_weather(&mut world, WorldClock::new(999.0, 1.0)); // the first clock stays
    for _ in 0..60 {
        tick_weather(&mut world, 1.0 / 60.0);
    }
    let clock = *world.resource::<WorldClock>().unwrap();
    assert!((clock.game_seconds - 120.0).abs() < 1e-9);
}

/// Resolved settings from the module's own settings file, with `saved` on top. `widen`
/// replaces text in the file first, so a test can let through a value the real catalogue
/// would refuse.
fn resolved_with(
    widen: (&str, &str),
    saved: &[(&str, euc_reflect::settings::SettingValue)],
) -> euc_reflect::settings::Resolved {
    use euc_reflect::settings::{Catalogue, ModuleSettings, Values};
    let text =
        include_str!("../../../../../docs/game-engine/modules/world/time-weather.settings.ron");
    assert!(text.contains(widen.0));
    let module = ModuleSettings::from_ron(&text.replace(widen.0, widen.1)).unwrap();
    let mut values = Values::new();
    for (key, value) in saved {
        values.set(*key, value.clone());
    }
    Catalogue::new(vec![module]).resolve(&values, None)
}

fn resolved(
    saved: &[(&str, euc_reflect::settings::SettingValue)],
) -> euc_reflect::settings::Resolved {
    resolved_with(("env.", "env."), saved)
}

/// `env.time_scale` is live: the plugin's clock runs at the game's resolved value.
#[test]
fn the_clock_runs_at_the_games_time_scale_setting() {
    use euc_reflect::settings::SettingValue::{Float, Int};
    // The file's default is the code's default.
    let defaults = resolved(&[]);
    assert_eq!(
        WorldClock::from_settings(&defaults).unwrap(),
        WorldClock::default()
    );
    assert_eq!(
        defaults.get("env.time_scale").unwrap().as_f64(),
        Some(DEFAULT_TIME_SCALE)
    );

    let frozen = resolved(&[("env.time_scale", Float(0.0))]);
    assert_eq!(WorldClock::from_settings(&frozen).unwrap().time_scale, 0.0);
    let real = resolved(&[("env.time_scale", Int(1))]);
    assert_eq!(WorldClock::from_settings(&real).unwrap().time_scale, 1.0);

    let world = Arc::new(Mutex::new(World::new(WorldDesc::default())));
    let mut app = headless(64);
    app.add_plugin(&WeatherPlugin::from_settings(Arc::clone(&world), &real).unwrap())
        .unwrap();
    app.step_ticks(64);
    assert_eq!(seconds(&world), 1.0);

    // A value the catalogue would refuse, let through by a widened range, is an error here.
    let widen = (
        "Float(min: 0.0, max: 1440.0)",
        "Float(min: -10.0, max: 5000.0)",
    );
    for bad in [-1.0, 1441.0] {
        let values = resolved_with(widen, &[("env.time_scale", Float(bad))]);
        assert_eq!(values.get("env.time_scale"), Some(&Float(bad)));
        assert!(matches!(
            WorldClock::from_settings(&values),
            Err(EnvError::BadSetting {
                key: "env.time_scale",
                ..
            })
        ));
        assert!(WeatherPlugin::from_settings(Arc::clone(&world), &values).is_err());
    }
}

/// `env.snapshot_hz` is live: a server takes its rate from the game's resolved value.
#[test]
fn the_snapshot_rate_is_the_games_setting() {
    use euc_reflect::settings::SettingValue::Int;
    use euc_weather::{snapshot_hz, DEFAULT_SNAPSHOT_HZ};
    let defaults = resolved(&[]);
    assert!(defaults.get("env.snapshot_hz").is_some());
    assert_eq!(snapshot_hz(&defaults).unwrap(), DEFAULT_SNAPSHOT_HZ);
    let four = resolved(&[("env.snapshot_hz", Int(4))]);
    assert_eq!(snapshot_hz(&four).unwrap(), 4);
    // A rate the catalogue lets through and the engine cannot use.
    let widen = ("kind: Int(min: 1, max: 10)", "kind: Int(min: 0, max: 100)");
    for bad in [0, 11] {
        let values = resolved_with(widen, &[("env.snapshot_hz", Int(bad))]);
        assert!(snapshot_hz(&values).is_err(), "{bad}");
    }
}
