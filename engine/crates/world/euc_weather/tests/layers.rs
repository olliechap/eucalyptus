//! WTHR-15: the weather tells world partition's data layers the hour, the season and whether
//! it is night, through the world's `LayerContext`, with a two-minute latch.

use std::sync::{Arc, Mutex};

use euc_ecs::{World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode};
use euc_reflect::settings::SettingValue;
use euc_weather::{
    install_weather, tick_weather, CelestialSettings, EnvError, LayerSignals, NightHours, Season,
    SeasonCalendar, WeatherPlugin, WorldClock, LAYER_DEADBAND_S, NIGHT_FLAG, SECONDS_PER_DAY,
    SECONDS_PER_YEAR,
};
use euc_world::{DataLayerId, DataLayerTable, LayerContext, LayerState, PartitionRole};

const HOUR: f64 = 3600.0;

/// A clock at `seconds` that does not move by itself.
fn clock(seconds: f64) -> WorldClock {
    WorldClock::new(seconds, 1.0)
}

/// Steps a latch from `from` to `to` (game seconds) a second at a time and returns the game
/// seconds of every change of the night signal.
fn night_switches(signals: &mut LayerSignals, hours: &NightHours, from: f64, to: f64) -> Vec<f64> {
    let calendar = SeasonCalendar::northern();
    let mut out = Vec::new();
    let mut t = from;
    while t <= to {
        let was = signals.night;
        signals.update(&clock(t), &calendar, hours);
        if signals.night != was {
            out.push(t);
        }
        t += 1.0;
    }
    out
}

#[test]
fn night_switches_after_the_set_hours() {
    let hours = NightHours::default();
    assert_eq!((hours.on_hour, hours.off_hour), (19.0, 6.5));
    assert!(hours.is_night(19.0) && hours.is_night(23.9) && hours.is_night(0.0));
    assert!(hours.is_night(6.49) && !hours.is_night(6.5) && !hours.is_night(18.99));
    assert!(hours.is_night(43.0), "hours wrap");
    // Equal hours: no night. A range that does not wrap.
    let none = NightHours {
        on_hour: 5.0,
        off_hour: 5.0,
    };
    assert!(!none.is_night(5.0) && !none.is_night(0.0));
    let day_shift = NightHours {
        on_hour: 1.0,
        off_hour: 4.0,
    };
    assert!(day_shift.is_night(1.0) && day_shift.is_night(3.9) && !day_shift.is_night(4.0));

    // From noon of day 1 through two days, a game second a step: night comes at 19:02 and
    // goes at 06:32, the deadband after each edge.
    let start = 12.0 * HOUR;
    let mut signals = LayerSignals::new(&clock(start), &SeasonCalendar::northern(), &hours);
    assert!(!signals.night);
    let switches = night_switches(&mut signals, &hours, start, start + 2.0 * SECONDS_PER_DAY);
    let deadband = LAYER_DEADBAND_S;
    assert_eq!(
        switches,
        [
            19.0 * HOUR + deadband,
            SECONDS_PER_DAY + 6.5 * HOUR + deadband,
            SECONDS_PER_DAY + 19.0 * HOUR + deadband,
            2.0 * SECONDS_PER_DAY + 6.5 * HOUR + deadband,
        ]
    );
    // Other hours from the settings' resource.
    let late = NightHours {
        on_hour: 22.0,
        off_hour: 4.0,
    };
    let mut signals = LayerSignals::new(&clock(start), &SeasonCalendar::northern(), &late);
    let switches = night_switches(&mut signals, &late, start, start + SECONDS_PER_DAY);
    assert_eq!(
        switches,
        [
            22.0 * HOUR + deadband,
            SECONDS_PER_DAY + 4.0 * HOUR + deadband
        ]
    );
}

#[test]
fn a_clock_stepping_back_inside_the_deadband_does_not_flicker() {
    let hours = NightHours::default();
    let calendar = SeasonCalendar::northern();
    let mut signals = LayerSignals::new(&clock(18.0 * HOUR), &calendar, &hours);
    let edge = 19.0 * HOUR + LAYER_DEADBAND_S;
    assert!(!signals.update(&clock(edge - 1.0), &calendar, &hours));
    assert!(signals.update(&clock(edge), &calendar, &hours));
    assert!(signals.night);
    // A client's clock corrected back by up to the deadband, again and again: it stays night.
    for back in [1.0, 30.0, 90.0, LAYER_DEADBAND_S - 0.5] {
        for t in [edge - back, edge, edge - back, edge + 5.0] {
            assert!(!signals.update(&clock(t), &calendar, &hours), "{t}");
            assert!(signals.night, "{t}");
        }
    }
    // The same at the season edge: winter starts on day 355, and a clock wobbling just after
    // the switch keeps it.
    let winter = 354.0 * SECONDS_PER_DAY;
    let mut signals = LayerSignals::new(&clock(winter - HOUR), &calendar, &hours);
    assert_eq!(signals.season, Season::Autumn);
    signals.update(&clock(winter + 60.0), &calendar, &hours);
    assert_eq!(signals.season, Season::Autumn);
    signals.update(&clock(winter + LAYER_DEADBAND_S), &calendar, &hours);
    assert_eq!(signals.season, Season::Winter);
    for t in [winter + 10.0, winter + 100.0, winter + 1.0] {
        signals.update(&clock(t), &calendar, &hours);
        assert_eq!(signals.season, Season::Winter);
    }
}

#[test]
fn a_clock_set_switches_at_once() {
    let hours = NightHours::default();
    let calendar = SeasonCalendar::northern();
    let mut signals = LayerSignals::new(
        &clock(150.0 * SECONDS_PER_DAY + 12.0 * HOUR),
        &calendar,
        &hours,
    );
    assert_eq!(
        signals,
        LayerSignals {
            night: false,
            season: Season::Spring
        }
    );
    // A set to 22:00: night on that tick, not two minutes later.
    assert!(signals.update(
        &clock(150.0 * SECONDS_PER_DAY + 22.0 * HOUR),
        &calendar,
        &hours
    ));
    assert!(signals.night);
    // A jump into the winter's middle at noon: both change on the tick.
    assert!(signals.update(
        &clock(10.0 * SECONDS_PER_DAY + 12.0 * HOUR),
        &calendar,
        &hours
    ));
    assert_eq!(
        signals,
        LayerSignals {
            night: false,
            season: Season::Winter
        }
    );
    // A set to just after an edge waits out the deadband from the edge, as a running clock
    // would.
    assert!(!signals.update(
        &clock(10.0 * SECONDS_PER_DAY + 19.0 * HOUR + 30.0),
        &calendar,
        &hours
    ));
    assert!(!signals.night);

    // In the world: the first tick takes the pure value, and a set lands on the next tick.
    let mut world = World::new(WorldDesc::default());
    install_weather(&mut world, WorldClock::at(0, 100, 23.99));
    tick_weather(&mut world, 1.0 / 60.0);
    assert!(world
        .resource::<LayerContext>()
        .unwrap()
        .flags
        .contains(NIGHT_FLAG));
    world
        .resource_mut::<WorldClock>()
        .unwrap()
        .set_seconds(99.0 * SECONDS_PER_DAY + 12.0 * HOUR);
    tick_weather(&mut world, 1.0 / 60.0);
    assert!(!world
        .resource::<LayerContext>()
        .unwrap()
        .flags
        .contains(NIGHT_FLAG));
}

#[test]
fn the_season_id_follows_the_calendar_in_both_hemispheres() {
    // Day 200 is summer in the north and winter in the south; day 20 the other way round.
    for (calendar, day, season) in [
        (SeasonCalendar::northern(), 200, Season::Summer),
        (SeasonCalendar::southern(), 200, Season::Winter),
        (SeasonCalendar::northern(), 20, Season::Winter),
        (SeasonCalendar::southern(), 20, Season::Summer),
        (SeasonCalendar::northern(), 100, Season::Spring),
        (SeasonCalendar::southern(), 100, Season::Autumn),
        (SeasonCalendar::northern(), 300, Season::Autumn),
        (SeasonCalendar::southern(), 300, Season::Spring),
    ] {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(calendar);
        install_weather(&mut world, WorldClock::at(3, day, 12.0));
        tick_weather(&mut world, 1.0 / 60.0);
        assert_eq!(world.resource::<LayerSignals>().unwrap().season, season);
        assert_eq!(
            world.resource::<LayerContext>().unwrap().season,
            season.index() as u8,
            "{calendar:?} day {day}"
        );
    }
    // Over a year, a game day a real minute and a tick a real second, the southern id changes
    // on the southern start days.
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(SeasonCalendar::southern());
    install_weather(&mut world, WorldClock::new(0.0, 1440.0));
    world.remove_resource::<CelestialSettings>();
    tick_weather(&mut world, 1.0 / 60.0);
    let mut season = world.resource::<LayerContext>().unwrap().season;
    let mut changes = Vec::new();
    while world.resource::<WorldClock>().unwrap().seconds() < SECONDS_PER_YEAR {
        tick_weather(&mut world, 1.0);
        let now = world.resource::<LayerContext>().unwrap().season;
        if now != season {
            changes.push((world.resource::<WorldClock>().unwrap().day_of_year(), now));
            season = now;
        }
    }
    assert_eq!(changes, [(80, 2), (172, 3), (266, 0), (355, 1)]);
}

#[test]
fn weather_writes_hour_season_and_night_and_keeps_other_flags() {
    let mut world = World::new(WorldDesc::default());
    install_weather(&mut world, WorldClock::at(0, 200, 12.0));
    // No context until the first tick; then one is inserted.
    assert!(world.resource::<LayerContext>().is_none());
    tick_weather(&mut world, 1.0 / 60.0);
    let context = world.resource::<LayerContext>().unwrap().clone();
    let hour = world.resource::<WorldClock>().unwrap().hour();
    assert_eq!(context.hour, hour);
    assert_eq!(context.season, Season::Summer.index() as u8);
    assert!(context.flags.is_empty());

    // Gameplay's flags, and the context's other values, are the game's: weather keeps the
    // flags and writes only its own.
    {
        let context = world.resource_mut::<LayerContext>().unwrap();
        context.flags.insert("heist".into());
        context.flags.insert("envoy".into());
        context.flags.insert("env-night".into());
    }
    world
        .resource_mut::<WorldClock>()
        .unwrap()
        .set_seconds(199.0 * SECONDS_PER_DAY + 21.0 * HOUR);
    tick_weather(&mut world, 1.0 / 60.0);
    let context = world.resource::<LayerContext>().unwrap();
    assert!((context.hour - 21.0).abs() < 0.01);
    let flags: Vec<&str> = context.flags.iter().map(String::as_str).collect();
    assert_eq!(flags, ["env-night", "env.night", "envoy", "heist"]);
    world
        .resource_mut::<WorldClock>()
        .unwrap()
        .set_seconds(199.0 * SECONDS_PER_DAY + 9.0 * HOUR);
    tick_weather(&mut world, 1.0 / 60.0);
    let flags: Vec<&str> = world
        .resource::<LayerContext>()
        .unwrap()
        .flags
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(flags, ["env-night", "envoy", "heist"]);
    // A world without a clock gets no context.
    let mut bare = World::new(WorldDesc::default());
    tick_weather(&mut bare, 1.0 / 60.0);
    assert!(bare.resource::<LayerContext>().is_none());
}

/// The time-weather settings file, with `widen` replacements, resolved over `saved`.
fn resolved_with(
    widen: &[(&str, &str)],
    saved: &[(&str, SettingValue)],
) -> euc_reflect::settings::Resolved {
    use euc_reflect::settings::{Catalogue, ModuleSettings, Values};
    let mut text =
        include_str!("../../../../../docs/game-engine/modules/world/time-weather.settings.ron")
            .to_string();
    for (from, to) in widen {
        assert!(text.contains(from), "{from}");
        text = text.replace(from, to);
    }
    let module = ModuleSettings::from_ron(&text).unwrap();
    let mut values = Values::new();
    for (key, value) in saved {
        values.set(*key, value.clone());
    }
    Catalogue::new(vec![module]).resolve(&values, None)
}

#[test]
fn night_hours_read_from_settings_and_refuse_bad_values() {
    use SettingValue::{Float, Int, Text};
    // The file's defaults are the code's.
    assert_eq!(
        NightHours::from_settings(&resolved_with(&[], &[])).unwrap(),
        NightHours::default()
    );
    let set = resolved_with(
        &[],
        &[
            ("env.night_on_hour", Float(21.5)),
            ("env.night_off_hour", Int(5)),
        ],
    );
    let hours = NightHours {
        on_hour: 21.5,
        off_hour: 5.0,
    };
    assert_eq!(NightHours::from_settings(&set).unwrap(), hours);
    // The plugin inserts the game's hours; hours already in the world win.
    let world = Arc::new(Mutex::new(World::new(WorldDesc::default())));
    let mut app = App::new(AppDesc {
        mode: AppMode::Headless,
        workers: Some(1),
        ..AppDesc::default()
    })
    .unwrap();
    app.add_plugin(&WeatherPlugin::from_settings(Arc::clone(&world), &set).unwrap())
        .unwrap();
    assert_eq!(
        world.lock().unwrap().resource::<NightHours>().copied(),
        Some(hours)
    );
    let kept = Arc::new(Mutex::new(World::new(WorldDesc::default())));
    let own = NightHours {
        on_hour: 20.0,
        off_hour: 7.0,
    };
    kept.lock().unwrap().insert_resource(own);
    let mut app = App::new(AppDesc {
        mode: AppMode::Headless,
        workers: Some(1),
        ..AppDesc::default()
    })
    .unwrap();
    app.add_plugin(&WeatherPlugin::from_settings(Arc::clone(&kept), &set).unwrap())
        .unwrap();
    assert_eq!(
        kept.lock().unwrap().resource::<NightHours>().copied(),
        Some(own)
    );
    let mut bare = World::new(WorldDesc::default());
    install_weather(&mut bare, WorldClock::default());
    assert_eq!(
        bare.resource::<NightHours>().copied(),
        Some(NightHours::default())
    );
    // Values the catalogue would refuse, let through by a widened file, are errors here.
    let widen = [
        (
            "kind: Float(min: 0.0, max: 24.0),\n            default: 19.0,",
            "kind: Float(min: -50.0, max: 50.0),\n            default: 19.0,",
        ),
        (
            "kind: Float(min: 0.0, max: 24.0),\n            default: 6.5,",
            "kind: Text,\n            default: \"6.5\",",
        ),
    ];
    for (key, bad) in [
        ("env.night_on_hour", Float(-1.0)),
        ("env.night_on_hour", Float(24.5)),
        ("env.night_off_hour", Text("dawn".into())),
    ] {
        let values = resolved_with(&widen, &[(key, bad.clone())]);
        assert_eq!(values.get(key), Some(&bad));
        match NightHours::from_settings(&values) {
            Err(EnvError::BadSetting { key: k, .. }) => assert_eq!(k, key),
            other => panic!("{key}: {other:?}"),
        }
        assert!(WeatherPlugin::from_settings(Arc::clone(&world), &values).is_err());
    }
}

const NIGHT: DataLayerId = DataLayerId(1);
const WINTER: DataLayerId = DataLayerId(2);
const WINTER_NIGHT: DataLayerId = DataLayerId(3);

/// A world's layer table as a designer authors it: night on the weather's flag, winter on the
/// season, winter nights on both, all decided by the server.
fn layer_table() -> DataLayerTable {
    DataLayerTable::from_ron(
        PartitionRole::Server,
        r#"[
            (id: (1), name: "night", kind: TimeOfDay, replicated: true,
             condition: Flag("env.night")),
            (id: (2), name: "winter", kind: Seasonal, replicated: true,
             condition: Seasons(in_season: (false, false, false, true))),
            (id: (3), name: "winter_night", kind: Seasonal, priority: 5, replicated: true,
             condition: All([Flag("env.night"), Seasons(in_season: (false, false, false, true))])),
        ]"#,
    )
    .unwrap()
}

#[test]
fn a_layer_table_switches_night_and_season_layers_from_the_weather() {
    // A game year at a game day a real minute, 60 ticks a second: 24 game seconds a tick.
    let mut world = World::new(WorldDesc::default());
    install_weather(&mut world, WorldClock::new(0.0, 1440.0));
    // The sky is not what is tested; leave it out so the year runs quickly.
    world.remove_resource::<CelestialSettings>();
    let mut table = layer_table();
    let calendar = SeasonCalendar::northern();
    let edges = [
        6.5 * HOUR + LAYER_DEADBAND_S,
        19.0 * HOUR + LAYER_DEADBAND_S,
    ];
    let season_edge = LAYER_DEADBAND_S;

    let mut night_switches = Vec::new();
    let mut winter_switches = Vec::new();
    let mut winter_night_switches = 0u32;
    let mut season_ids = Vec::new();
    let mut season_id = u8::MAX;
    let mut previous_seconds = 0.0;
    let mut tick = 0u64;
    let mut sent = 0usize;
    loop {
        tick += 1;
        tick_weather(&mut world, 1.0 / 60.0);
        let clock = *world.resource::<WorldClock>().unwrap();
        if clock.seconds() >= SECONDS_PER_YEAR {
            break;
        }
        let id = world.resource::<LayerContext>().unwrap().season;
        if id != season_id {
            season_ids.push((clock.day_of_year(), clock.seconds_of_day(), id));
            season_id = id;
        }
        let before = [NIGHT, WINTER, WINTER_NIGHT].map(|id| table.state(id));
        table.evaluate(tick, world.resource::<LayerContext>().unwrap());
        sent += table.drain_messages().count();
        let after = [NIGHT, WINTER, WINTER_NIGHT].map(|id| table.state(id));
        if tick == 1 {
            // The first tick takes the pure values: midnight of day 1 is a winter night.
            assert_eq!(after, [LayerState::Active; 3]);
            previous_seconds = clock.seconds();
            continue;
        }
        let second_of_day = clock.seconds_of_day();
        let previous_of_day = previous_seconds % SECONDS_PER_DAY;
        if after[0] != before[0] {
            // The first tick at or after 06:32 or 19:02.
            let edge = if after[0] == LayerState::Active {
                edges[1]
            } else {
                edges[0]
            };
            assert!(
                second_of_day >= edge && previous_of_day < edge,
                "night switched at {second_of_day} of day {}",
                clock.day_of_year()
            );
            night_switches.push(clock.day_of_year());
        }
        if after[1] != before[1] {
            // The first tick at or after 00:02 of the start day.
            assert!(second_of_day >= season_edge && previous_of_day < season_edge);
            winter_switches.push((clock.day_of_year(), after[1]));
        }
        if after[2] != before[2] {
            winter_night_switches += 1;
        }
        // Winter nights are exactly the nights of winter.
        let both = after[0] == LayerState::Active && after[1] == LayerState::Active;
        assert_eq!(after[2] == LayerState::Active, both, "tick {tick}");
        // The layers agree with the weather's own latch.
        let signals = *world.resource::<LayerSignals>().unwrap();
        assert_eq!(after[0] == LayerState::Active, signals.night);
        assert_eq!(
            after[1] == LayerState::Active,
            signals.season == Season::Winter
        );
        previous_seconds = clock.seconds();
    }
    assert!(
        (1_313_999..=1_314_001).contains(&tick),
        "a year of 24-second ticks, not {tick}"
    );
    // Twice a day, every day of the year.
    assert_eq!(night_switches.len(), 2 * 365);
    for day in 1..=365u16 {
        assert_eq!(
            night_switches.iter().filter(|d| **d == day).count(),
            2,
            "day {day}"
        );
    }
    // The season id moves four times, on the start days, at the first tick at or after 00:02;
    // winter goes on at its start and off at spring's.
    assert_eq!(season_ids.len(), 5, "{season_ids:?}");
    assert_eq!(season_ids[0].2, Season::Winter.index() as u8);
    for ((day, second, id), season) in season_ids[1..].iter().zip([
        Season::Spring,
        Season::Summer,
        Season::Autumn,
        Season::Winter,
    ]) {
        assert_eq!(*day, calendar.start_day(season));
        assert_eq!(*id, season.index() as u8);
        assert!(
            *second >= season_edge && *second < season_edge + 24.0,
            "{second}"
        );
    }
    assert_eq!(
        winter_switches,
        [
            (calendar.spring_start_day, LayerState::Inactive),
            (calendar.winter_start_day, LayerState::Active),
        ]
    );
    // Winter nights: days 1 to 79 each go off at 06:32 and on at 19:02; spring's start at
    // 00:02 of day 80 ends the last; winter's start at 00:02 of day 355 begins one, which goes
    // off at 06:32, and days 355 to 365 come on at 19:02 and 356 to 365 go off at 06:32.
    assert_eq!(winter_night_switches, 79 * 2 + 1 + 1 + 1 + 11 + 10);
    // A server queues every change of these replicated layers for clients.
    assert_eq!(
        sent as u32,
        3 + night_switches.len() as u32 + winter_switches.len() as u32 + winter_night_switches
    );
}
