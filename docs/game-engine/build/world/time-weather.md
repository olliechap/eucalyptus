# Time and weather build spec (`euc_weather`)

| | |
|---|---|
| Module spec | [world/time-weather.md](../../modules/world/time-weather.md) |
| Crates | `euc_weather` (L3) |
| Level now | S (the P2 wind field stub) |
| Next level | v1 (P4), shelter and seasons (P5), strikes and competitive lock (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `WindField`: base direction and speed, a height profile, deterministic gusts and turbulence;
  `sample` and `sample_batch` are pure functions of position, altitude and game time;
  `WindProfile` from versioned RON; `set_gust_boost`.
- `WorldClock`, `SeasonCalendar` and `WeatherPlugin` (WTHR-01, review): game time that moves only
  on the fixed tick by the nominal tick length, a derived calendar, and the kernel plugin.
- `celestial` and `CelestialState` (WTHR-02, review): sun and moon directions, moon phase and
  sidereal angle from the clock and a latitude, longitude and tilt, in deterministic maths,
  against a golden table.
- **Missing:** weather states and fronts, wetness, snow, replication, the agent
  surface. Settings: 15 keys, 4 live (there are no wind settings).

P4's WPs are expanded one at a time as they are built; the rest are outlines.

## Work packages

### WTHR-01 Clock, calendar and plugin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | review |

**Goal.** A world has game time: a `WorldClock` resource that moves only on the fixed tick, a
calendar derived from it, and a kernel plugin that servers and clients both install.

**Read first.** Module spec: "Clock", "What to build" items 1 and 2, the clock block of "Public API
sketch", "Season calendar" under "Data formats and schemas", invariant 1. Code:
`euc_kernel` (`TickClock`, `App::step_frames`, `App::step_ticks`, `FramePhase::Tick`),
`euc_gameplay/src/frame_plugin.rs` and `euc_transport/src/plugin.rs` for the plugin pattern.

**Change.** `euc_weather`: new `src/clock.rs` and `src/plugin.rs`, re-exported from `lib.rs`;
`Cargo.toml` gains `euc_kernel` (L0). `EnvError` gains `BadCalendar` and `BadSetting`. New
`tests/clock.rs`. `time-weather.settings.ron`: `env.time_scale` goes live.

**API.**

```rust
pub const SECONDS_PER_DAY: f64 = 86_400.0;
pub const DAYS_PER_YEAR: u16 = 365;
pub const SECONDS_PER_YEAR: f64;
pub const MAX_TIME_SCALE: f64 = 1440.0;      // the top of env.time_scale
pub const DEFAULT_TIME_SCALE: f64 = 120.0;   // env.time_scale's default
pub const TIME_SCALE_SETTING: &str = "env.time_scale";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct WorldClock { pub game_seconds: f64, pub time_scale: f64, pub paused: bool }
impl Resource for WorldClock {}
impl WorldClock {
    pub fn new(game_seconds: f64, time_scale: f64) -> Self;
    pub fn at(year: u32, day_of_year: u16, hour: f32) -> Self;
    pub fn from_settings(values: &Resolved) -> Result<Self, EnvError>;
    pub fn advance(&mut self, tick_dt: f64);
    pub fn effective_time_scale(&self) -> f64;
    pub fn seconds(&self) -> f64;
    pub fn set_seconds(&mut self, game_seconds: f64);
    pub fn set_time_scale(&mut self, time_scale: f64);
    pub fn seconds_of_day(&self) -> f64;       // [0, 86400)
    pub fn hour(&self) -> f32;                 // [0, 24)
    pub fn day(&self) -> u64;                  // whole days since the epoch
    pub fn day_of_year(&self) -> u16;          // 1..=365
    pub fn year(&self) -> u32;
    pub fn season(&self, calendar: &SeasonCalendar) -> Season;
}

pub enum Season { Spring, Summer, Autumn, Winter }   // ALL, index()

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
pub struct SeasonCalendar {
    pub spring_start_day: u16, pub summer_start_day: u16,
    pub autumn_start_day: u16, pub winter_start_day: u16,
}
impl Resource for SeasonCalendar {}
impl SeasonCalendar {
    pub const fn northern() -> Self;           // 80 / 172 / 266 / 355, the default
    pub const fn southern() -> Self;           // 266 / 355 / 80 / 172
    pub fn new(spring: u16, summer: u16, autumn: u16, winter: u16) -> Result<Self, EnvError>;
    pub fn validate(&self) -> Result<(), EnvError>;
    pub fn start_day(&self, season: Season) -> u16;
    pub fn season_of(&self, day_of_year: u16) -> Season;
    pub fn season_progress(&self, day_of_year: u16) -> f32;   // [0, 1)
}

pub const WEATHER_PLUGIN: &str = "weather";
pub const WEATHER_TICK_ORDER: i32 = -50;
pub fn install_weather(world: &mut World, clock: WorldClock);
pub fn tick_weather(world: &mut World, nominal_tick_dt: f64);
pub struct WeatherPlugin { /* Arc<Mutex<World>>, the clock to insert */ }
impl WeatherPlugin {
    pub fn new(world: Arc<Mutex<World>>) -> Self;
    pub fn from_settings(world: Arc<Mutex<World>>, values: &Resolved) -> Result<Self, EnvError>;
    pub fn with_clock(self, clock: WorldClock) -> Self;
}
impl EnginePlugin for WeatherPlugin {}
```

**Steps.**
1. `WorldClock`: `game_seconds` is the only stored time. The epoch is midnight at the start of day 1
   of year 0; a year is 365 days, with no leap years. Hour, day, day of year, year and season are
   derived. `advance` does nothing while paused or for a `tick_dt` that is not finite and
   positive; it clamps `time_scale` to `0..=1440` and reads NaN as 0. `set_seconds` clamps
   negatives to 0 and ignores non-finite values. The readers treat a bad stored `game_seconds`
   as 0, so a field written past the setters cannot give a calendar value out of range.
2. `SeasonCalendar`: the start day of each season, a resource. `WorldClock::season` takes it as an
   argument, so the clock stays one number and a world can change its calendar.
3. `WeatherPlugin`: `build` calls `install_weather` (the clock and the calendar where absent, both
   registered as reflected resources) and registers one `FramePhase::Tick` callback,
   `weather.tick`, at `WEATHER_TICK_ORDER`. It advances the clock by `1.0 / tick_rate`, not
   `TickClock::tick_dt()`: `tick_dt` carries the kernel's clock-sync nudge, and a nudged client
   must agree with its server about the game time of a tick.
4. `from_settings` reads `env.time_scale` from the game's resolved values for the clock the plugin
   inserts.

**Tests.** `tests/clock.rs`:
- `advance_scales_pauses_and_ignores_bad_input`: the `advance` unit test.
- `set_seconds_and_scale_clean_their_input`.
- `calendar_values_are_derived_from_game_seconds`: epoch, noon of day 2, the year boundary, `at`,
  and the hour staying below 24 on the last instant of 10k random days.
- `seasons_follow_the_calendar_in_both_hemispheres`: every boundary day, both hemispheres,
  `season_progress`, and `new` refusing bad calendars.
- `random_time_scale_sequences_sum_within_tolerance`: the spec's property, 10k seeded cases.
- `wall_time_does_not_move_the_clock`: an app stepped with frames of mixed lengths lands on
  bit-identical `game_seconds` to one stepped the same number of ticks with `step_ticks`.
- `a_clock_sync_nudge_does_not_change_the_game_time_of_a_tick`.
- `the_plugin_inserts_the_clock_once_and_orders_its_tick_before_gameplay`.
- `a_world_without_an_app_ticks_the_same_way`.
- `the_clock_runs_at_the_games_time_scale_setting`.

**Settings.** `env.time_scale` becomes `live: true`.

**Done when.** `cargo test -p euc_weather`, `cargo run -p xtask -- check-settings`,
`cargo run -p xtask -- check-server` and `cargo run -p xtask -- ci` pass.

**Review.** No wall clock anywhere in the crate; the tick callback uses the nominal tick; nothing
stores a calendar value; `euc_weather` gains no dependency above L0 beyond what it had.

**Built (review).** As the text, in `clock.rs` and `plugin.rs`.
- **Nominal tick.** The callback passes `1.0 / ctx.clock.tick_rate()`. The module spec's "Clock"
  says `tick_dt` comes from the kernel's `TickClock`; `TickClock::tick_dt()` is scaled by the
  clock-sync nudge, so reading it would give a nudged client a different game time for the same
  tick than its server. The spec's sentence should read "the nominal tick length"; that is a
  wording fix for a person to make.
- **Order.** `WEATHER_TICK_ORDER` is -50: after physics records the previous poses (-100), before
  netcode (-10) and anything at 0, so every system of a tick reads that tick's game time.
- **`season(&calendar)`.** The spec's sketch has `season(&self)`. The calendar is a separate
  `SeasonCalendar` resource passed in, so the clock stays `Copy` and one stored number. The
  spec's season calendar also names the data-layer ids and night hours; those arrive with
  WTHR-09, which reads them.
- **Extras beyond the sketch.** `year`, `day`, `seconds_of_day`, `at`, `new`, `set_time_scale`,
  `effective_time_scale`, `seconds`, `SeasonCalendar::season_progress` (WTHR-09's seasonal blends
  need it), and `install_weather` / `tick_weather` for a world stepped without a kernel app.
  `WorldClock` and `SeasonCalendar` are `Serialize`/`Deserialize` for saves.
- **A clock already in the world wins** over the plugin's, so a game or a loaded save sets the
  time before or after installing the plugin without a second API.
- **Scale range.** The clamp is `0..=1440` in `advance` rather than on write, because the field
  is public; `time_scale` is not rewritten by `advance`.
- **Precision.** `f64` seconds hold a 1/240 s tick exactly enough for thousands of game years
  (the spacing of `f64` at 1e11 s is 1.5e-5 s); the property test covers starts up to year 100.
- **Mutations run, with the test that fails:** the callback reading `ctx.clock.tick_dt()`
  (`a_clock_sync_nudge_…`); `advance` ignoring `paused` (`advance_…`, the property test); the
  callback at order 10 (the constant assertion in `the_plugin_inserts_…` no longer compiles).
- **Still open.** `env.latitude_deg`, `env.longitude_deg` and `env.axial_tilt_deg` wait for
  WTHR-02. Scripted holds (spec item 1) are `paused`; an override stack for the clock is not
  built and no WP names one.

### WTHR-02 Sun and moon

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-01 | review |

**Goal.** The world has a sky that follows its clock: sun and moon directions, the moon's phase and
the turn of the stars, for a latitude, longitude and axial tilt, the same bits on every machine.

**Read first.** Module spec: "Celestial model", "What to build" item 3, ENV-D9, the two table rows
of "Performance budgets", "Open-source starting points". Code: `euc_weather/src/clock.rs` and
`plugin.rs` (WTHR-01), `euc_math::det::soft`.

**Change.** `euc_weather`: new `src/celestial.rs`, re-exported; `plugin.rs` keeps a `CelestialState`
resource in step with the clock. New `tests/celestial.rs` and `tests/data/celestial_golden.txt`.
`time-weather.settings.ron`: `env.latitude_deg`, `env.longitude_deg` and `env.axial_tilt_deg` go
live.

**API.**

```rust
pub const REFERENCE_JULIAN_DAY: f64 = 2_451_910.5;   // 2001-01-01 00:00 UT
pub const TROPICAL_YEAR_DAYS: f64 = 365.2422;
pub const DEFAULT_AXIAL_TILT_DEG: f64 = 23.44;
pub const LATITUDE_SETTING: &str = "env.latitude_deg";
pub const LONGITUDE_SETTING: &str = "env.longitude_deg";
pub const AXIAL_TILT_SETTING: &str = "env.axial_tilt_deg";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct CelestialSettings {          // Resource
    pub latitude_deg: f64, pub longitude_deg: f64,
    pub axial_tilt_deg: f64, pub utc_offset_hours: f64,
}
impl CelestialSettings {
    pub fn new(latitude_deg: f64, longitude_deg: f64) -> Self;   // local mean time, Earth's tilt
    pub fn with_axial_tilt(self, axial_tilt_deg: f64) -> Self;
    pub fn with_utc_offset(self, utc_offset_hours: f64) -> Self;
    pub fn cleaned(&self) -> Self;
    pub fn from_settings(values: &Resolved, profile: Option<(f64, f64)>) -> Result<Self, EnvError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct SkyPosition { pub to_body: [f32; 3], pub azimuth_deg: f32, pub elevation_deg: f32 }
impl SkyPosition {
    pub fn from_angles(azimuth_deg: f64, elevation_deg: f64) -> Self;
    pub fn direction(&self) -> Vec3;
    pub fn is_up(&self) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct CelestialState {             // Resource
    pub sun: SkyPosition, pub moon: SkyPosition,
    pub moon_phase: f32,                // [0, 1): 0 new, 0.5 full
    pub moon_illumination: f32,         // 0..=1
    pub celestial_pole: [f32; 3],
    pub sidereal_angle_rad: f32,        // [0, 2π)
}

pub fn celestial(clock: &WorldClock, settings: &CelestialSettings) -> CelestialState;
pub fn celestial_at_julian_day(julian_day_ut: f64, settings: &CelestialSettings) -> CelestialState;
```

**Steps.**
1. Sun: the NOAA Solar Calculator's equations (mean longitude, mean anomaly, equation of centre,
   apparent longitude, declination, equation of time), with the world's `axial_tilt_deg` as the
   obliquity. Azimuth and elevation come from `atan2` of the east, north and up parts, so the
   poles and the zenith need no special case. Elevation is geometric; refraction is the sky
   renderer's.
2. Moon: the Astronomical Almanac's low-precision series for ecliptic longitude, latitude and
   parallax, then the observer's own place on the world's surface taken out (up to a degree).
   Phase from the moon's elongation from the sun; lit share from the angle between them.
3. Stars: local sidereal time is the sun's hour angle plus its right ascension, so the star field
   and the sun always agree; the pole is due north at the latitude's height.
4. Every `sin`, `cos` and `atan2` is `euc_math::det::soft`'s `f64` form: IEEE basic operations
   only, never the platform's libm.
5. Directions are world space: Y up, north −Z, east +X (math spec's 2D mapping).
6. The game year: `celestial` maps the 365-day year onto one reference orbit starting at
   `REFERENCE_JULIAN_DAY`, stretched to one tropical year, so every year is the same and nothing
   jumps at the new year; the hour angle comes from the game clock; the moon runs on unwrapped
   game time. `celestial_at_julian_day` is the same model on real dates.
7. The golden table holds NOAA values and an independent ephemeris's for the sun, and the
   ephemeris's for the moon; its header says how it was made.
8. `tick_weather` writes `CelestialState` after the clock moves; `install_weather` inserts
   `CelestialSettings` where absent.

**Tests.** `tests/celestial.rs`:
- `test_solar_table`: within 0.05° of the NOAA columns and of the ephemeris columns, 432 rows.
- `test_lunar_table`: within 0.5° of the ephemeris; lit share within 0.01.
- `the_direction_vector_matches_the_angles_and_the_axes`.
- `the_sun_follows_the_clock_and_the_seasons`: noon due south, solstice and equinox heights, the
  southern hemisphere, a world with no tilt, local mean time against a civil zone.
- `every_game_year_is_the_same_and_nothing_jumps_at_the_new_year`.
- `the_moon_cycles_through_its_phases_about_every_29_and_a_half_days`.
- `the_stars_turn_once_a_sidereal_day_about_the_pole`.
- `the_model_is_pure_and_survives_odd_input`.
- `latitude_longitude_and_tilt_come_from_the_games_settings`.
- `the_plugin_keeps_the_sky_in_step_with_the_clock`.

**Settings.** `env.latitude_deg`, `env.longitude_deg`, `env.axial_tilt_deg` become `live: true`.

**Done when.** `cargo test -p euc_weather`, `cargo run -p xtask -- check-settings` and
`cargo run -p xtask -- ci` pass.

**Review.** No `f64::sin`/`cos`/`atan2`/`asin` from std in `celestial.rs`; no new dependency; the
table's header matches how the test reads it.

**Built (review).** As the text. Provisional on: WTHR-01 (review).
- **Measured against the table:** the sun is at most 0.005° from the NOAA columns and 0.007° from
  the ephemeris; the moon at most 0.19°; the lit share at most 0.0014 off. One `celestial` call
  took about 0.9 µs in a release build on the build container while it was busy with another
  job (a rough reading, not a budget run).
- **The golden table.** The NOAA columns are the NOAA spreadsheet's equations evaluated in double
  precision by a script outside the repository (the repository holds no Python); the ephemeris
  columns are PyEphem 4.2.1 topocentric positions with pressure 0. The two sun columns agree
  within 0.007°, so the table is not just the model written twice. Six dates, three latitudes,
  24 hours each.
- **The game year (a design choice the spec leaves open).** The spec's sun is Earth's on real
  dates; the clock is a 365-day year with no leap years from a year 0. Mapping game days
  straight onto Julian days would drift a day every four years and shift the solstices.
  Instead each game year is one whole orbit: `year fraction × 365.2422` days from the
  reference epoch. The hour angle uses the game clock, so a day is still one turn. The golden
  tests go through `celestial_at_julian_day`, where nothing is stretched; a game set on real
  dates can call it too.
- **Time zone.** `CelestialSettings::new` puts the clock on local mean time (`longitude / 15`
  hours ahead of UT), so 12:00 on the clock is solar noon within the equation of time, wherever
  the world is. `with_utc_offset` sets a civil zone. There is no setting for it yet.
- **Axial tilt** replaces the obliquity outright, in the declination and in the equation of
  time. Earth's default, 23.44°, is within 0.004° of NOAA's value for the reference year.
- **`[f32; 3]` in the reflected types.** `Vec3` is not `Reflect`, so `SkyPosition::to_body` and
  `CelestialState::celestial_pole` are arrays, with `direction()` giving a `Vec3`.
- **The profile's place** is passed to `from_settings` as a plain `(latitude, longitude)` pair:
  `ClimateProfile` arrives with WTHR-03.
- **Illuminance hints** (spec, "Celestial model") are not built: nothing reads one yet, and the
  sky renderer derives its own from the elevation.
- **Mutations run, with the tests that fail:** the moon without the observer's parallax
  (`test_lunar_table`); the hour angle without the equation of time (`test_solar_table`,
  `test_lunar_table`); `tick_weather` not refreshing the sky (`the_plugin_keeps_…`).
- **Still open.**
  - Person check: the NOAA constants in `celestial.rs` against the golden table's header and
    the NOAA calculator, once (module spec, "Human review required"); the table then gates
    them.
  - `bench_celestial` is not written; the budget row has a baseline entry and no samples.
  - Environment rendering does not read `CelestialState` yet; that is its WP.

### WTHR-03 Weather grid and Markov states

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-01 | todo |

**Scope.** `WeatherGrid` regions with Markov transitions and one climate fixture. Gate: dwell time and
bilinear sampling tests.

**Spec.** Task slicing step 3.

### WTHR-04 Fronts and overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-03 | todo |

**Scope.** Fronts that move across the grid and the override stack for scripts and missions. Gate:
the rank test; a front leaves the map and despawns.

**Spec.** Task slicing step 4.

### WTHR-05 Wind from the weather state

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-04 | todo |

**Scope.** `WindField` driven by regions and fronts, still pure; no clipmap yet. Gate: the purity test.

**Spec.** Task slicing step 5.

### WTHR-06 Snapshot and replication

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-04, REPL-02 | todo |

**Scope.** A 1 Hz snapshot encode and decode under its size cap, registered with replication.

**Spec.** Task slicing step 6.

### WTHR-07 Coarse wetness

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-04 | todo |

**Scope.** Per-region wetness that accumulates and dries. Gate: unit tests.

**Spec.** Task slicing step 7.

### WTHR-08 Agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-07 | todo |

**Scope.** `env.*` tools including `env.fast_forward`. Gate: fast-forward matches a live run's
`game_seconds`.

**Spec.** Task slicing step 8.

### WTHR-09 Clipmap, shelter, seasons and data layers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | WTHR-08, WPART-10 | todo |

**Scope.** Wetness clipmap, `ShelterMask` so roofs stay dry, seasons, and night and season ids sent
to world partition's data layers.

**Spec.** Task slicing step 9.

### WTHR-10 Lightning strikes and the competitive lock

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | WTHR-09 | todo |

**Scope.** Replicated `LightningStrike`, `env.competitive_lock` so clients cannot set weather in
competitive sessions, snapshot cost inside the 12 ms tick. Gate: the client-set test.

**Spec.** Task slicing step 10.

### WTHR-11 v3: altitude wind and local sources

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | WTHR-10 | todo |

**Scope.** 10,240-region cap, altitude wind for clouds, local wind sources and channelling.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Weather state is a pure function of seed, clock and overrides; servers own it.
2. Wind sampling stays pure (no hidden state), so every reader agrees.
