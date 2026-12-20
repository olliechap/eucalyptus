//! WTHR-15: seasons blend into each other, as a pure function of the clock.

use euc_ecs::{World, WorldDesc};
use euc_weather::{
    install_weather, tick_weather, ClimateProfile, Curve24h, EnvError, RegionId, Season,
    SeasonCalendar, SeasonState, SeasonTable, WeatherGrid, WeatherGridDesc, WeatherKind,
    WorldClock, DEFAULT_CELL_M, SECONDS_PER_DAY, SECONDS_PER_YEAR,
};

const HOUR: f64 = 3600.0;

fn at_day(day_of_year: u16, hour: f32) -> WorldClock {
    WorldClock::at(0, day_of_year, hour)
}

/// The season offset a state gives, as the climate lerps it.
fn offset(climate: &ClimateProfile, s: &SeasonState) -> f32 {
    climate.seasonal_temperature_c(s, 0.0) - climate.temperature_c.sample(0.0)
}

#[test]
fn the_season_blend_ramps_over_the_last_days_and_is_continuous() {
    let calendar = SeasonCalendar::northern();
    assert_eq!(calendar.blend_days, 14);
    // Spring runs from day 80 to day 171 (92 days): its last 14 start on day 158.
    let s = calendar.state_at(&at_day(150, 12.0));
    assert_eq!(
        (s.season, s.next, s.blend),
        (Season::Spring, Season::Summer, 0.0)
    );
    assert_eq!(calendar.state_at(&at_day(158, 0.0)).blend, 0.0);
    let half = calendar.state_at(&at_day(165, 0.0));
    assert!((half.blend - 0.5).abs() < 1e-6, "{half:?}");
    let quarter = calendar.state_at(&at_day(161, 12.0));
    assert!((quarter.blend - 0.25).abs() < 1e-6, "{quarter:?}");
    let last = calendar.state_at(&WorldClock::new(
        f64::from(171u16) * SECONDS_PER_DAY - 1.0,
        1.0,
    ));
    assert_eq!(last.season, Season::Spring);
    assert!(last.blend > 0.999 && last.blend <= 1.0, "{last:?}");
    let summer = calendar.state_at(&at_day(172, 0.0));
    assert_eq!(
        (summer.season, summer.next, summer.progress, summer.blend),
        (Season::Summer, Season::Autumn, 0.0, 0.0)
    );
    // Progress is on the fractional day.
    let noon = calendar.state_at(&at_day(80, 12.0));
    assert!((noon.progress - 0.5 / 92.0).abs() < 1e-6, "{noon:?}");

    // Over a year, every hour: blend never falls inside a season, and the offset it lerps
    // never jumps by more than one hour's share of a blend, at a season's start included.
    let climate = ClimateProfile::temperate();
    let largest_step = 10.0 / (14.0 * 24.0) + 1e-4;
    let mut previous = calendar.state_at(&WorldClock::new(0.0, 1.0));
    let mut starts = 0;
    for hour in 1..(365 * 24 + 1) {
        let state = calendar.state_at(&WorldClock::new(f64::from(hour) * HOUR, 1.0));
        assert!((0.0..=1.0).contains(&state.blend));
        assert!((0.0..1.0).contains(&state.progress));
        if state.season == previous.season {
            assert!(state.blend >= previous.blend, "hour {hour}");
        } else {
            starts += 1;
            assert_eq!(state.season, previous.next);
            assert_eq!(state.blend, 0.0);
        }
        let step = (offset(&climate, &state) - offset(&climate, &previous)).abs();
        assert!(step <= largest_step, "hour {hour}: a {step} °C step");
        previous = state;
    }
    assert_eq!(starts, 4);

    // blend_days 0 steps.
    let step = SeasonCalendar {
        blend_days: 0,
        ..calendar
    };
    step.validate().unwrap();
    assert_eq!(step.state_at(&at_day(171, 23.0)).blend, 0.0);
}

#[test]
fn a_calendar_refuses_a_blend_longer_than_a_season() {
    // The northern calendar's shortest season is autumn, days 266 to 354: 89 days.
    let mut calendar = SeasonCalendar::northern();
    calendar.blend_days = 89;
    calendar.validate().unwrap();
    calendar.blend_days = 90;
    assert!(matches!(
        calendar.validate(),
        Err(EnvError::BadCalendar(why)) if why.contains("blend_days")
    ));
    // A calendar written before WTHR-15 reads with the default blend.
    let old: SeasonCalendar = euc_reflect::from_ron(
        "(spring_start_day: 80, summer_start_day: 172, autumn_start_day: 266, \
         winter_start_day: 355)",
    )
    .unwrap();
    assert_eq!(old, SeasonCalendar::northern());
    // A checked calendar with a season shorter than the default blend steps less.
    let short = SeasonCalendar::new(1, 10, 100, 200).unwrap();
    assert_eq!(short.blend_days, 9);
    assert_eq!(
        SeasonCalendar::new(80, 172, 266, 355).unwrap().blend_days,
        14
    );
}

#[test]
fn the_season_state_is_a_pure_function_of_the_clock() {
    let calendar = SeasonCalendar::southern();
    // The same game second, reached by ticking, by a set and by a fresh clock, gives the same
    // state to the bit.
    let target = SECONDS_PER_YEAR + 170.0 * SECONDS_PER_DAY + 7.25 * HOUR;
    let mut ticked = WorldClock::new(target - 600.0 * 24.0, 1440.0);
    for _ in 0..600 {
        ticked.advance(1.0 / 60.0);
    }
    let mut set = WorldClock::new(0.0, 1.0);
    set.set_seconds(ticked.game_seconds);
    let fresh = WorldClock::new(ticked.game_seconds, 0.0);
    let a = calendar.state_at(&ticked);
    assert_eq!(a, calendar.state_at(&set));
    assert_eq!(a, calendar.state_at(&fresh));
    // Every year is the same.
    let a_year_on = WorldClock::new(ticked.game_seconds + SECONDS_PER_YEAR, 0.0);
    let b = calendar.state_at(&a_year_on);
    assert_eq!((a.season, a.next), (b.season, b.next));
    assert!((a.progress - b.progress).abs() < 1e-6 && (a.blend - b.blend).abs() < 1e-6);

    // The plugin's resource is that function of the world's clock and calendar, with no
    // state of its own: a clock set back gives the earlier state again.
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(calendar);
    install_weather(&mut world, WorldClock::new(target, 1440.0));
    let first = *world.resource::<SeasonState>().unwrap();
    assert_eq!(first, calendar.state_at(&WorldClock::new(target, 0.0)));
    for _ in 0..1_000 {
        tick_weather(&mut world, 1.0 / 60.0);
    }
    let clock = *world.resource::<WorldClock>().unwrap();
    assert_eq!(
        *world.resource::<SeasonState>().unwrap(),
        calendar.state_at(&clock)
    );
    world
        .resource_mut::<WorldClock>()
        .unwrap()
        .set_seconds(target - 24.0);
    tick_weather(&mut world, 1.0 / 60.0);
    assert_eq!(*world.resource::<SeasonState>().unwrap(), first);
}

#[test]
fn the_grid_has_no_temperature_jump_at_a_season_start() {
    // Clear weather only, and the same temperature all day, so what moves is the season.
    let mut climate = ClimateProfile::temperate();
    let mut clear = [0.0; WeatherKind::COUNT];
    clear[WeatherKind::Clear.index()] = 1.0;
    climate.probabilities = SeasonTable::uniform(clear);
    climate.temperature_c = Curve24h::constant(10.0);
    let calendar = SeasonCalendar::northern();
    let mut grid =
        WeatherGrid::new(WeatherGridDesc::centred(2, 2, DEFAULT_CELL_M, 7), climate).unwrap();
    let temperature = |grid: &WeatherGrid| grid.region_state(RegionId(0)).unwrap().temperature_c;

    // Autumn (offset 0) into winter (-10) on day 355, every ten game minutes from day 330.
    let start = 329.0 * SECONDS_PER_DAY;
    grid.update(&WorldClock::new(start, 0.0), &calendar);
    assert_eq!(temperature(&grid), 10.0);
    let mut previous = temperature(&grid);
    let mut largest = 0.0f32;
    let mut t = start;
    while t < 365.0 * SECONDS_PER_DAY {
        t += 600.0;
        grid.update(&WorldClock::new(t, 0.0), &calendar);
        let now = temperature(&grid);
        largest = largest.max((now - previous).abs());
        previous = now;
    }
    // Ten degrees over 14 days is 0.005 °C every ten minutes; a step would be 10.
    assert!(largest < 0.01, "a {largest} °C step");
    // Before the blend it is autumn's; from the winter start on it is winter's.
    grid.update(&at_day(340, 12.0), &calendar);
    assert_eq!(temperature(&grid), 10.0);
    grid.update(&at_day(355, 0.0), &calendar);
    assert_eq!(temperature(&grid), 0.0);
    grid.update(&at_day(360, 0.0), &calendar);
    assert_eq!(temperature(&grid), 0.0);
}
