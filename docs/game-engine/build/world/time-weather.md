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
- `WorldClock`, `SeasonCalendar` and `WeatherPlugin` (WTHR-01, done): game time that moves only
  on the fixed tick by the nominal tick length, a derived calendar, and the kernel plugin.
- `celestial` and `CelestialState` (WTHR-02, done): sun and moon directions, moon phase and
  sidereal angle from the clock and a latitude, longitude and tilt, in deterministic maths,
  against a golden table.
- `WeatherGrid`, `ClimateProfile`, `WeatherState` (WTHR-03, done): regions that each run a
  Markov chain over weather kinds, event-driven and counter-seeded so the result does not depend
  on update cadence; dwell times, ramped changes, bilinear `sample`.
- `WeatherFront` and `WeatherOverride` (WTHR-04, done): up to 32 fronts that move in game time
  and blend the regions under them toward their weather, and a ranked override stack with holds,
  both inside the grid.
- Weather-driven `WindField` (WTHR-05, done): a prevailing wind drawn from the climate's wind
  rose each six game hours, scaled per region by the weather, cross-faded between epochs; pure.
  WTHR-13 (review) caches the epoch draws in `follow` and hoists the noise's hash products: a
  following query about 108 ns and a batch of 1,024 about 0.11 ms, bit-identical.
- `SurfaceWetness` (WTHR-07, done): per-region wetness, puddles, snow depth and mud that build
  up under the grid's weather and dry under sun, wind and warmth; a pure `WetnessModel::step`.
- `EnvSurface` (WTHR-08, done): eleven `env_*` tools over a host's sessions behind the `tools`
  feature, registered by `euc_engine_mcp`.
- Shelter mask and wetness clipmap (WTHR-09, done): four exposure classes per region sliced
  at `env.wetness_hz`, `sample_sheltered` over a `ShelterMap` the `"shelter"` cell payload
  fills (`SHLT` v1), and `WetnessClipmap`, a client render cache of three 256² levels.
- Seasons and data-layer signals (WTHR-15, done): `SeasonState` from
  `SeasonCalendar::state_at`, blended over `blend_days`, drives the grid's temperature; the
  hour, season id and `env.night` flag go into the world's `LayerContext` through the
  `LayerSignals` latch, and `WorldPartitionPlugin` evaluates the layers against it.
- Shelter from data layers (WTHR-16, review): a layer's mask replaces the cell's while the layer
  is active, by priority, then id. Several active layers combine texel by texel (WTHR-17,
  review): the highest that differs from the base wins.
- The `SHLT` cook is terrain's (TERR-39, review).
- The server's weather on every client (WTHR-06, review): `NetWeatherPlugin` in `euc_gameplay_net`
  sends the clock, the chains, the fronts, the overrides and the ground's wetness.
- **Missing:** `LightningStrike`, presets as assets and `env.competitive_lock`.
  Settings: 15 keys, 12 live (there are no wind settings).

P4's WPs are expanded one at a time as they are built; the rest are outlines.

## Work packages

### WTHR-01 Clock, calendar and plugin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-b.md` B16; record `reviews/done-sweep/WTHR-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### WTHR-02 Sun and moon

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-01 | done |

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
  - Person check (delegated, Decision Maker, 2026-11-20): the NOAA constants in `celestial.rs` against the golden
    table's header and the NOAA calculator, met term by term except the disclosed 23.44° tilt
    setting in place of NOAA's corrected obliquity (at most 0.0048° against the 0.05° budget);
    `reviews/done-sweep/wthr02-noaa-check.md` and batch7-ruling-a A9.
  - `bench_celestial` is not written; the budget row has a baseline entry and no samples.
  - Environment rendering does not read `CelestialState` yet; that is its WP.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-a.md` A9, with its NOAA Person check made by the delegate (`reviews/done-sweep/wthr02-noaa-check.md`); record `reviews/done-sweep/WTHR-02.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### WTHR-03 Weather grid and Markov states

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-01 | done |

**Goal.** The world has weather: a grid of regions that each run a Markov chain over weather kinds
from a climate profile, with dwell times and ramped changes, sampled anywhere without a seam.

**Read first.** Module spec: "Weather regions, chains and fronts", "What to build" items 4, 5 and
7, the weather and asset blocks of "Public API sketch", ENV-D3, module rule 1 of this file. Code:
`euc_weather/src/clock.rs`, `plugin.rs`, `euc_math::HashRng`.

**Change.** `euc_weather`: new `src/state.rs`, `src/climate.rs`, `src/grid.rs`, re-exported;
`plugin.rs` updates a `WeatherGrid` resource each tick; `EnvError` gains `BadClimate` and
`BadGrid`. New `tests/grid.rs`. Settings: `env.cell_m`, `env.transition_min_s` and
`env.transition_max_s` go live.

**API.**

```rust
pub struct RegionId(pub u32);                       // z * width + x
pub enum WeatherKind { Clear, Cloudy, Overcast, Rain, Storm, Fog, Snow, Sandstorm }
impl WeatherKind {
    pub const COUNT: usize = 8; pub const ALL: [WeatherKind; 8];
    pub fn index(self) -> usize;
    pub fn leads_to(self, next: WeatherKind) -> bool;
    pub fn temperature_offset_c(self) -> f32; pub fn humidity_offset(self) -> f32;
}
pub struct WeatherState { kind, intensity, cloud_cover, precip_mm_per_h, fog_density,
                          temperature_c, humidity, lightning_per_min }   // as the module spec
impl WeatherState {
    pub fn of_kind(kind: WeatherKind, intensity: f32, base_temperature_c: f32, base_humidity: f32) -> Self;
    pub fn cleaned(&self) -> Self;
    pub fn lerp(&self, other: &WeatherState, t: f32) -> Self;
    pub fn blend(parts: &[(WeatherState, f32)]) -> Self;
}

pub const CLIMATE_PROFILE_VERSION: u16 = 1; pub const HOUR_BUCKETS: usize = 8;
pub struct Curve24h { pub samples: [f32; 24] }       // constant, day_night, sample(hour)
pub struct WindRose { pub speed_m_s: [f32; 8], pub weight: [f32; 8] }
pub struct SeasonTable { pub weights: [[[f32; 8]; 8]; 4] }   // uniform, by_season, row(season, hour)
pub struct ClimateProfile { version, name, latitude_deg, longitude_deg, probabilities,
    temperature_c, season_temperature_offset_c: [f32; 4], humidity: Curve24h, wind_rose,
    dwell_min_s, dwell_max_s }
impl ClimateProfile {
    pub fn temperate() -> Self;                      // the default and the fixture
    pub fn from_ron(text: &str) -> Result<Self, EnvError>; pub fn to_ron(&self) -> Result<String, EnvError>;
    pub fn validate(&self) -> Result<(), EnvError>;
    pub fn base_temperature_c(&self, season: Season, hour: f32) -> f32;
    pub fn transition_row(&self, season: Season, hour: f32, from: WeatherKind) -> [f32; 8];
}

pub const MAX_REGIONS: u32 = 10_240; pub const DEFAULT_CELL_M: u32 = 2048;
pub const CATCH_UP_LIMIT_S: f64; pub const REWIND_TOLERANCE_S: f64;
pub struct WeatherGridDesc { origin_x_m, origin_z_m, width, height, cell_m, seed,
                             transition_min_s, transition_max_s }
impl WeatherGridDesc {
    pub fn centred(width: u32, height: u32, cell_m: u32, seed: u64) -> Self;
    pub fn covering(min: WorldPos, max: WorldPos, cell_m: u32, seed: u64) -> Self;
    pub fn with_settings(self, values: &Resolved) -> Result<Self, EnvError>;
    pub fn validate(&self) -> Result<(), EnvError>; pub fn region_count(&self) -> u32;
}
pub struct WeatherGrid { /* regions, schedule */ }   // Resource
impl WeatherGrid {
    pub fn new(desc: WeatherGridDesc, climate: ClimateProfile) -> Result<Self, EnvError>;
    pub fn update(&mut self, clock: &WorldClock, calendar: &SeasonCalendar);
    pub fn region_at(&self, pos: WorldPos) -> RegionId;
    pub fn sample(&self, pos: WorldPos) -> WeatherState;
    pub fn set_region(&mut self, id: RegionId, state: WeatherState);
    pub fn region_state(&self, id: RegionId) -> Option<WeatherState>;
    pub fn region_base(&self, id: RegionId) -> Option<WeatherState>;
    pub fn region_forecast(&self, id: RegionId) -> Option<(WeatherKind, f64)>;
    pub fn region_xz / region_coords / region_centre / region_count / desc / climate / now_s / decisions_taken;
}
```

**Steps.**
1. `WeatherState::of_kind` gives each kind its look at an intensity; `lerp` and `blend` mix
   numbers and take the kind of the nearer or heaviest part.
2. `ClimateProfile` is versioned RON like `WindProfile`. `transition_row` is the chain's row: the
   table's weights for the season and three-hour bucket over the kinds the current one
   `leads_to`, normalised; with none, the weather stays.
3. Each region holds a ramp (`from`, `to`, start, length) and the game time of its next decision.
   `update` takes every due decision in time order from a heap. A decision draws the next kind
   from `transition_row`, an intensity, a ramp length within the transition settings (never
   longer than the dwell) and a dwell within the climate's range. Every draw is `HashRng` keyed
   by region and decision number.
4. The first `update` gives each region a first weather from the table's raw weights, with its
   first decision spread over a dwell. A clock moved more than `CATCH_UP_LIMIT_S` forward or
   `REWIND_TOLERANCE_S` back starts afresh at the new time.
5. Temperature and humidity are not stored: they are the climate's curves at the clock's hour and
   season plus the weather's offsets, which ramp with the rest.
6. `sample` blends the four nearest regions by the distance to their centres; past the edge the
   edge regions carry on.
7. All durations are game seconds.

**Tests.** `tests/grid.rs`:
- `weather_values_blend_and_stay_in_range`, `weather_kinds_change_only_to_their_neighbours`.
- `the_climate_fixture_round_trips_and_bad_profiles_are_refused`,
  `curves_and_tables_read_by_hour_and_season`, `transition_rows_are_probabilities_over_neighbours`.
- `grid_descriptions_are_checked`, `positions_map_to_regions_and_clamp_at_the_edge`.
- `regions_dwell_before_they_change` (gate): 16 regions over 40 game days; every dwell within the
  climate's range, every change to a neighbouring kind, no kind the climate gives no weight.
- `a_change_of_weather_ramps_in_without_a_jump`.
- `sampling_blends_the_four_nearest_regions` (gate): centres, midpoints, the four-way corner, no
  seam at a border, the edge.
- `set_region_holds_for_a_dwell_then_the_chain_carries_on`.
- `the_weather_does_not_depend_on_how_often_the_grid_updates`: bit-identical states for 2 s,
  3,333 s and one three-day step.
- `a_clock_that_is_set_starts_the_weather_afresh`, `the_first_weather_follows_the_season`.
- `the_grid_reads_its_cell_size_and_ramp_times_from_the_games_settings`,
  `the_plugin_updates_a_grid_in_the_world`.

**Settings.** `env.cell_m`, `env.transition_min_s`, `env.transition_max_s` become `live: true`.

**Done when.** `cargo test -p euc_weather`, `cargo run -p xtask -- check-settings` and
`cargo run -p xtask -- ci` pass.

**Review.** No `HashMap`; no stateful RNG in the grid; nothing in `update` reads a player position
or the tick count.

**Built (review).** As the text.
- **Event-driven, not rate-sliced (the main design choice).** The spec updates regions at 1 Hz
  near players and 0.1 Hz far away. That makes the weather depend on where players stand and on
  how updates are sliced, against this file's module rule 1 (weather is a pure function of seed,
  clock and overrides). Instead each region schedules its next decision at a game time and the
  grid pops due decisions from a heap. Regions between decisions cost nothing, so a 10,240-region
  grid at a 120x clock takes a decision or two a tick; states are computed when read. The result
  is bit-identical whatever the update cadence (tested). `env.far_region_hz` therefore has
  nothing to drive and stays not live; a person may want to retire it.
- **Game seconds.** Dwell and ramp times are on the world clock, so weather relates to the
  calendar and fast-forward carries it. A game on a fast clock sees fast weather: at
  `env.time_scale` 120 the default 180 to 600 s ramp is 1.5 to 5 real seconds. Such a game
  raises `env.transition_*` (the range allows an hour) and its climate's dwell.
- **The chain.** The spec's `SeasonTable` holds weights per kind, not a transition matrix. The
  row from kind A is those weights over A's neighbours (`leads_to`: clear, cloudy, overcast,
  rain, storm in a line, with fog, snow and sandstorm branching off), so weather passes through
  cloud before rain and a zero weight rules a kind out. The stationary mix is close to the
  weights but not equal to them.
- **`SeasonTable.weights` is `[[[f32; 8]; 8]; 4]`**, not the sketch's flat `[f32; 256]`: serde
  has no impl for arrays over 32, and the nested form reads as season, bucket, kind in RON.
- **`ClimateProfile` additions:** `version`, `humidity` (the spec's text names humidity curves;
  the sketch omits the field), `season_temperature_offset_c` (one daily curve cannot give both
  summer and snow), `dwell_min_s` / `dwell_max_s` (2 to 6 game hours in the fixture). It is
  plain versioned RON, not `#[derive(Asset)]`: there is no such derive yet, and no `AssetId`
  dependency is taken until a loader needs it.
- **Fixture.** `ClimateProfile::temperate()` is the engine's default and the one fixture; the
  desert and coastal profiles the spec wants before P4 closes are content for the P4 game.
- **`set_region`** sets the look and restarts the dwell; temperature and humidity keep following
  the climate. An override (WTHR-04) fixes a whole state.
- **Temperature and humidity ramp.** They are offsets on the look, so neither jumps when the kind
  flips half way through a ramp (found by `a_change_of_weather_ramps_in_without_a_jump`).
- **No spatial correlation between neighbouring chains.** Regions draw independently; the
  bilinear blend hides borders and fronts (WTHR-04) carry weather across the map, as the spec's
  risks section says. Correlated draws are a possible later refinement.
- **Mutations run, with the tests that fail:** `transition_row` ignoring `leads_to`
  (`regions_dwell_…`, `transition_rows_…`, `set_region_…`); a tenth of the least dwell
  (`regions_dwell_…`); `sample` reading the nearest region only (`sampling_blends_…`).
- **Still open.** `bench_regions` is not written (WTHR-12). `WeatherPreset` and `EnvError::Asset` wait for
  the WP that loads assets by id.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-b.md` B9, with WTHR-12 filed; record `reviews/done-sweep/WTHR-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### WTHR-04 Fronts and overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-03 | done |

**Goal.** Weather travels and can be authored: fronts move across the grid and overwrite the regions
under them with falloff, and a ranked override stack lets a match, a mission or a cinematic replace
what the simulation gives.

**Read first.** Module spec: "Weather regions, chains and fronts" (the fronts paragraphs), "What to
build" items 6 and 15, `WeatherFront` and `WeatherOverride` in "Public API sketch", ENV-D10,
invariant 4. Code: `euc_weather/src/grid.rs` (WTHR-03).

**Change.** `euc_weather`: new `src/front.rs`; `grid.rs` holds the fronts and the override stack and
applies them in `region_state`; `EnvError` gains `BadFront` and `TooManyFronts`. New
`tests/fronts.rs`.

**API.**

```rust
pub const MAX_FRONTS: usize = 32;
pub const FRONT_RADIUS_MIN_M: f32 = 2_000.0; pub const FRONT_RADIUS_MAX_M: f32 = 15_000.0;
pub const FRONT_FADE_S: f32 = 600.0;
pub const RANK_SIM: i16 = 0; pub const RANK_MATCH: i16 = 10;
pub const RANK_MISSION: i16 = 20; pub const RANK_CINEMATIC: i16 = 30;

pub enum FrontKind { Warm, Cold, StormCell, FogBank, Sandstorm }   // ALL, profile(), temperature_delta_c()
pub struct FrontId(pub u32);
pub struct WeatherFront { pub kind: FrontKind, pub centre: WorldPos, pub velocity_m_s: Vec3,
    pub radius_m: f32, pub profile: WeatherState, pub age_s: f32, pub lifetime_s: f32 }
impl WeatherFront {
    pub fn new(kind: FrontKind, centre: WorldPos, velocity_m_s: Vec3, radius_m: f32) -> Self;
    pub fn with_lifetime(self, lifetime_s: f32) -> Self;
    pub fn with_profile(self, profile: WeatherState) -> Self;
    pub fn weight_at(&self, distance_m: f64) -> f32;   pub fn envelope(&self) -> f32;
}
pub struct OverrideId(pub u32);
pub struct WeatherOverride { pub rank: i16, pub region: Option<RegionId>, pub state: WeatherState, pub hold: bool }
impl WeatherOverride { pub fn world(rank, state) -> Self; pub fn region(rank, region, state) -> Self;
    pub fn holding(self) -> Self; pub fn covers(&self, region: RegionId) -> bool; }

impl WeatherGrid {
    pub fn spawn_front(&mut self, front: WeatherFront) -> Result<FrontId, EnvError>;
    pub fn despawn_front(&mut self, id: FrontId) -> bool;
    pub fn front(&self, id: FrontId) -> Option<&WeatherFront>;
    pub fn fronts(&self) -> impl Iterator<Item = (FrontId, &WeatherFront)>;
    pub fn push_override(&mut self, over: WeatherOverride) -> OverrideId;
    pub fn pop_override(&mut self, id: OverrideId);
    pub fn overrides(&self) -> impl Iterator<Item = (OverrideId, &WeatherOverride)>;
    pub fn winning_override(&self, region: RegionId) -> Option<&WeatherOverride>;
}
```

**Steps.**
1. A front's weight at a distance is a smoothstep from 1 at its centre to 0 at its rim, times an
   envelope that builds over `FRONT_FADE_S` after it spawns and fades before its lifetime ends.
2. `region_state` is the chain's look, blended toward each front's profile by its weight at the
   region's centre (in spawn order), then replaced whole by the winning override. `sample` blends
   those region states, as the spec says ("after fronts and overrides").
3. `update` moves every front by its velocity times the game time passed and drops one that is past
   its lifetime, has crossed the grid and left it, or is off the grid and not closing in.
4. The winning override of a region is the highest rank covering it, the later push of equals.
5. `hold`: a decision that comes due for a region under a holding override is parked; popping the
   override (when no other hold covers the region) puts it back on the schedule for the next
   update.

**Tests.** `tests/fronts.rs`:
- `a_front_falls_off_from_its_centre_to_its_rim`.
- `a_front_overwrites_the_regions_under_it_with_falloff`.
- `a_front_crosses_the_map_then_leaves_and_despawns` (gate): it rains on the west before the east,
  the front's position is start plus velocity times age, and it is gone within a step of the
  moment its footprint clears the far edge.
- `fronts_that_miss_or_expire_are_dropped_and_bad_ones_refused`: also the radius range, the cap
  of 32 and ids never reused.
- `two_fronts_blend_in_spawn_order_and_do_not_depend_on_update_rate`.
- `the_highest_rank_override_wins` (gate): cinematic over mission over match over the simulation,
  pushed out of order; a region override against a world one; equal ranks; an override over a
  front.
- `a_holding_override_stops_the_chain_underneath`.

**Settings.** None.

**Done when.** `cargo test -p euc_weather` and `cargo run -p xtask -- ci` pass.

**Review.** `sample` reads nothing outside the grid; fronts and overrides are kept in order in
`Vec`s, not hashed.

**Built (review).** As the text.
- **Fronts live in the grid, not as ECS entities.** The spec's sketch makes `WeatherFront` a
  component. `WeatherGrid::sample` has to see fronts, the snapshot (WTHR-06) has to list them,
  and there are at most 32, so the grid owns them in spawn order and hands out a `FrontId`.
  `sample` stays a pure function of one resource, with no per-tick query. `WeatherFront` is
  plain data (its `WorldPos` and `Vec3` fields are not `Reflect`), and gains `lifetime_s`.
- **A front's profile temperature and humidity are not read.** Like a region's own weather, a
  front shifts the climate's temperature by its weather's offset plus
  `FrontKind::temperature_delta_c` (a cold front −6 °C, a warm front +4 °C), so a front that
  lives through a night follows the night instead of holding one authored temperature.
- **Movement is in game seconds**, like the rest of the weather: at `env.time_scale` 120 a
  15 m/s front crosses a 16 km map in about nine real seconds, in step with a twelve-minute
  day.
- **Despawn rule.** A front spawned off the grid is kept while it is closing in, so a script can
  start a storm beyond the horizon; one that has crossed and left, or is off the grid and not
  approaching, is dropped at the next update.
- **Overrides replace the state whole and at once**, temperature and humidity included. The
  spec's blended corrections (10 s for region intensity) are the client's when a snapshot
  arrives (WTHR-06); a consumer that wants a soft cut blends what it reads.
- **Equal ranks go to the later push**, whether world-wide or for one region. `WeatherOverride`
  is not `Reflect` (`i16` is not a reflected type yet); it is serde data.
- **`pop_override` takes an id anywhere in the stack**, since a mission can end before the match
  rule under it.
- **Presets.** `WeatherPreset` assets and `override_preset` wait for asset loading by id; a preset
  is a `WeatherOverride` built from one.
- **Mutations run, with the tests that fail:** the lowest rank winning
  (`the_highest_rank_override_wins`); a front never dropped after it leaves
  (`a_front_crosses_…`); holds ignored (`a_holding_override_…`).
- **Still open.** Fronts are not spawned from climate statistics ("front frequencies" in the
  spec's climate profile): scripts, tools and games spawn them. `bench_fronts` is not written (WTHR-12).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-b.md` B9; record `reviews/done-sweep/WTHR-04.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### WTHR-05 Wind from the weather state

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-04 | done |

**Goal.** The wind follows the weather: a prevailing wind from the climate's wind rose, scaled in
speed and gustiness by each region's weather, fronts and overrides included, and still a pure
function every machine computes alike.

**Read first.** Module spec: "Wind field", "What to build" item 8, ENV-D4 and ENV-D6, invariant 2,
module rule 2 of this file. Code: `WindField` in `euc_weather/src/lib.rs` (the P2 stub),
`grid.rs`, `climate.rs` (`WindRose`).

**Change.** `euc_weather`: `WindField` gains a weather-driven mode in `lib.rs`; `WeatherKind` gains
wind and gust factors (`state.rs`); the grid's looks carry them and `grid.rs` gains
`region_wind`; `plugin.rs` makes a `WindField` in the world follow its `WeatherGrid`. New
`tests/wind.rs`.

**API.**

```rust
pub const WIND_EPOCH_S: f64 = 6.0 * 3600.0;
pub const WIND_TURN_SHARE: f64 = 0.25;
pub const FRONT_WIND_FACTOR: f32 = 1.5;

impl WindField {
    pub fn follow(&mut self, grid: &WeatherGrid);
    pub fn unfollow(&mut self);
    pub fn follows_weather(&self) -> bool;
    pub fn set_auto_follow(&mut self, on: bool);   pub fn auto_follow(&self) -> bool;
    pub fn prevailing(&self, t_game_s: f64) -> (Vec3, f32);
    pub fn front_velocity(&self, t_game_s: f64) -> Vec3;
    // sample and sample_batch keep their signatures.
}
impl WeatherKind { pub fn wind_factor(self) -> f32; pub fn gust_factor(self) -> f32; }
impl WeatherGrid { pub fn region_wind(&self, id: RegionId) -> Option<(f32, f32)>; }
```

**Steps.**
1. Prevailing wind: one draw from the climate's `WindRose` per `WIND_EPOCH_S` of game time (a
   compass bin by weight, a direction within the bin, the bin's speed give or take a quarter),
   counter-based on the grid's seed and the epoch number. The rose names where the wind comes
   from, clockwise from north.
2. Within an epoch the wind is a steady flow with the profile's height curve, gusts and
   turbulence, its gust pattern keyed by the epoch and carried along from the epoch's start. Over
   the last `WIND_TURN_SHARE` of an epoch the sample cross-fades to the next epoch's flow, so the
   wind turns without a jump and no state is kept.
3. Each region's weather scales the mean speed and the gusts (`region_wind`); the factors are part
   of the look, so they ramp with the weather and blend under fronts. `sample` blends the four
   nearest regions' factors like the weather.
4. `follow` copies the grid's layout, seed and rose and one `(speed, gust)` pair per region. The
   plugin calls it each tick for a world with both resources, unless the field's auto-follow is
   off. A field that follows nothing is the P2 wind, bit for bit.

**Tests.** `tests/wind.rs`:
- `wind_from_the_weather_is_pure` (gate): two fields built apart from one seed and clock history
  give bit-identical samples for 10k queries across several epochs; repeated and batched samples
  agree; another seed differs.
- `the_prevailing_wind_comes_from_the_climates_wind_rose`.
- `the_wind_turns_between_epochs_without_a_jump`.
- `stormy_regions_are_windier_and_gustier_than_clear_ones`.
- `fronts_and_overrides_reach_the_wind`.
- `a_field_that_follows_nothing_is_the_p2_wind`.
- `the_plugin_makes_a_wind_field_follow_the_grid`.
The stub's seven unit tests in `lib.rs` are unchanged and still pass.

**Settings.** None (there are no wind settings).

**Done when.** `cargo test -p euc_weather` and `cargo run -p xtask -- ci` pass.

**Review.** `sample` takes `&self` and reads no clock; nothing in the wind is replicated state of
its own.

**Built (review).** As the text.
- **Purity with a turning wind.** A prevailing wind that changes direction cannot carry one gust
  pattern (the pattern's travel would be an integral over history). Each epoch has its own
  steady flow and pattern, and the turn is a cross-fade of two flows; the sample is a closed
  form of `(pos, altitude, t)` and the field's state, at twice the cost only during a turn.
- **The spec's gust model is not built as written.** The spec names an Ornstein–Uhlenbeck process
  per region; that is state integrated tick by tick, which a pure sample cannot read at an
  arbitrary `t`. Gusts stay the stub's travelling value noise, with their strength scaled per
  region by the weather. Channelling, curl noise and local sources are WTHR-11's.
- **Per-region factors are copied every tick** by `follow`: one pass over the regions, so its cost grows with the region
  count (not measured; WTHR-11's 10,240-region grid should refresh changed regions only). The copy is what lets `sample` keep the spec's signature without
  reaching into the grid.
- **Factors, not kinds.** Speed and gust multipliers ramp with the look (storm 2.2 and 2.5, fog
  0.4 and 0.5 at full intensity), so the wind does not jump when a region's kind flips half way
  through a ramp.
- **The profile's `direction_xz` and `speed_m_s` are not used while following**; the rose's are.
  `prevailing` and `front_velocity` (the prevailing wind times 1.5, the spec's wind aloft) are
  for callers that spawn fronts.
- **Wind time is game time**, as `sample`'s `t_game_s` always was: on a fast clock gusts move
  fast.
- **Mutations run, with the tests that fail:** region factors ignored (`stormy_regions_…`,
  `fronts_and_overrides_…`); no cross-fade (`the_wind_turns_…`); the plugin not following
  (`the_plugin_makes_…`).
- **Still open.** `bench_wind_one` and `bench_wind_batch` are not written. Environment rendering's
  GPU wind texture still uploads the P2 parameters; reading a following field is its WP (ENV-12).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-a.md` A8, with ENV-12 filed; record `reviews/done-sweep/WTHR-05.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### WTHR-06 The server's weather on every client

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-04, WTHR-07, REPL-02 | review |

**Goal.** Everybody in a networked game is under the same sky: the same time, rain, fog, fronts and wet ground, for
those who join late too.

**Read first.** `reviews/next2-ruling.md`; `euc_weather`'s `src/grid.rs`, `src/front.rs`, `src/wetness.rs` and
`src/plugin.rs`; `euc_narrative`'s `src/net.rs`, the pattern; `euc_gameplay_net`'s `src/harness.rs`.

**Change.**

| File | Change |
|---|---|
| `euc_weather` `src/grid.rs`, `src/lib.rs` | The chain in public form, the led grid, what was touched. |
| `euc_gameplay_net` `src/weather.rs` (new), `src/lib.rs`, `Cargo.toml` | The components, `NetWeatherPlugin`, the status. |
| `euc_gameplay_net` `tests/weather.rs`, `tests/weather_alloc.rs` (new) | Below. |
| Docs | Below, under Changes elsewhere. |

**API.**

```rust
// euc_weather

/// A region's weather without what the climate adds. Today's private `Look`.
pub struct WeatherLook { /* the fields of `Look`, public */ }

/// All that another grid needs to go on with a region as this one will.
pub struct RegionChain {
    pub from: WeatherLook,
    pub to: WeatherLook,
    pub ramp_start_s: f64,
    pub ramp_len_s: f32,
    pub next_decision_s: f64,
    pub decisions: u64,
}

/// A front as another grid has to have it, at the grid's time.
pub struct FrontState { pub id: FrontId, pub front: WeatherFront, pub entered: bool }

impl WeatherGrid {
    /// Of what two grids must share to go on alike: layout, seed, transition times, climate, calendar.
    pub fn fingerprint(&self) -> u64;
    pub fn region_chain(&self, id: RegionId) -> Option<RegionChain>;
    /// Regions whose chain something other than time changed since the last call, ascending.
    pub fn take_touched(&mut self, out: &mut Vec<RegionId>);
    /// Changes whenever a front or an override comes or goes.
    pub fn authored_revision(&self) -> u64;
    pub fn front_states(&self) -> impl Iterator<Item = FrontState> + '_;

    /// Another grid leads this one: it draws no first weather and drops no front by itself.
    pub fn set_led(&mut self, led: bool);
    /// False for an id outside the grid, or a chain with a number that is not finite.
    pub fn set_region_chain(&mut self, id: RegionId, chain: RegionChain) -> bool;
    /// Replaces the fronts with these as they were at `at_s`, moved on to the grid's time.
    pub fn set_fronts(&mut self, at_s: f64, fronts: &[FrontState]);
    pub fn set_overrides(&mut self, overrides: &[(OverrideId, WeatherOverride)]);
}

// euc_gameplay_net

pub struct NetWeatherPlugin { pub side: NetSide }

impl NetWeatherPlugin {
    pub fn register_replication(builder: &mut ReplicationRegistryBuilder) -> Result<(), RegistryError>;
    /// `snapshot_hz` is the game's `env.snapshot_hz`. The server side makes its entities here.
    pub fn install(&self, world: &mut World, registry: &ReplicationRegistry, snapshot_hz: u32);
}

/// How a client stands to the server's weather. A resource.
pub enum WeatherSync { Waiting, Following, ClockOnly, OtherGrid }
```

**The wire.** Numbers that a chain depends on go as their raw 64 or 32 bits, never rounded.

| Component | Stream | Holds |
|---|---|---|
| `NetWeatherClock` | `snapshot` | `game_seconds`, `time_scale`, `paused` |
| `NetWeatherAuthored` | `event` | The fingerprint; `at_s`; up to 32 fronts; up to 16 overrides |
| `NetWeatherRegions` | `event` | The first region's id; up to 8 chains; a wetness for each, if the server has it |

- **A look** is its kind and intensity, with one bit that says it is exactly `of_kind` of them. Otherwise every field.
- **A chain at rest** (its ramp is over) is one look, the next decision and the count. The ramp is left out.
- **A front** has its centre as two `f32`, speed, radius, age, lifetime, `entered` and id. Its profile goes only when it
  is not its kind's own.
- **An override** has its rank, region, state, `hold` and id. Over 16, the lowest ranks stay behind, warned about once.
- **Wetness** is four bytes for the shares and a `u16` for the snow's depth.

**Steps.**

1. **The grid.** Make `Look` public as `WeatherLook`. Mark a region touched in `start`, `set_region` and
   `pop_override`, and never in `decide`. Raise the revision when a front or an override comes or goes, also when
   `move_fronts` drops one. No draw, order or number of the simulation changes.
2. **The led grid.** `update` moves the time, takes the decisions that are due, and never calls `start`. Past
   `CATCH_UP_LIMIT_S`, or on a jump back past the tolerance, it only moves the time. `set_region_chain` puts the
   region in the schedule and takes it off the parked list. `set_overrides` frees no parked region: its chain comes
   from the server.
3. **The server's system,** after the weather's tick. It rewrites the regions that were touched, and the authored part
   when the revision moved. By `env.snapshot_hz` it writes the clock and the next eight regions. A changed scale,
   pause, or jump of the clock is written in the same tick. It writes nothing on other ticks.
4. **The client's system.** The authored part and the regions are applied when their component changed, or its entity
   is new. The clock takes scale and pause at once. A clock that is off by up to a quarter of a second of real time is
   left alone. Up to five seconds off, it is brought in over two seconds and never runs backwards. Beyond that, and at
   the first message, it is set.
5. **Wetness.** Taken at a region's first message. Later only when a share is off by more than 0.1 or the snow by more
   than 5 cm.
6. **A world without a grid** sends the clock alone, and its client is at `ClockOnly`. One that gets its grid later
   starts then.
7. **A replay** needs nothing more: the player gives the same components. A seek makes the entities anew, which step 4
   treats as a first message.
8. The bench and the docs.

**Tests** (each control must fail if the rule is taken out).

| Test | Shows | Control |
|---|---|---|
| `a_late_joiner_has_the_servers_weather` | Joined after 6 game days of 256 regions: every kind, count and next decision equal bit for bit then and 2 days on; looks within 1e-5 | A client that is not led has other weather |
| `regions_go_on_alike_without_messages` | With the turn stopped, a client stays equal for 100 decisions a region | Chains sent as looks |
| `what_is_set_by_hand_arrives` | `set_region`, a front, an override of each rank, a hold and its pop, under 5% loss | No touch at the pop |
| `a_joiner_under_a_hold_waits_with_it` | The region's decision comes at the pop, on both | The parked region freed by the client |
| `fronts_agree` | Centre within 0.1 m, age and end alike, for one that joined half way through its life | `entered` left out |
| `the_clock_follows` | Scale, pause, a jump on and back; drift brought in without a step back | Set at each message |
| `wet_ground_is_wet_for_a_joiner` | After an hour of rain, within 0.02; afterwards the classes are not started again | Nothing sent |
| `another_grid_is_not_followed` | Another seed, climate or size: `OtherGrid`, one warning, the clock still followed | No fingerprint |
| `a_quiet_second_is_small` | The three components' bytes for 256 regions: at most 200; with 32 fronts at most 2 KB a message | Ramps always sent |
| `no_bytes_can_break_it` | 100,000 damaged messages: an error or a finite grid, no panic | |
| `nothing_is_allocated_in_a_quiet_tick` | Both sides, once warm | |
| `a_replay_has_the_weather` | Played and after a seek: equal to the server at that tick | |

The WTHR tests that pin the simulation's numbers must pass unchanged.

**Bench.** `bench_snapshot`, the row that is waiting: writing and encoding 64 touched regions and 8 fronts. Target
0.05 ms, limit 0.10. Print as well the client's time to join with 256 and with 10,240 regions, without recording it.
If the join with 10,240 takes over 5 ms, spread the first messages over ticks. Do not skip decisions.

**Settings.** `env.snapshot_hz` is read now: `live: true`. **Goldens.** None changes, except replication's own if the
tests' registry gains the components; keep them out of it.

**Done when.** The tests pass, `bench_snapshot` is under its limit in release, and `cargo run -p xtask -- ci
--affected --test-jobs 4` passes.

**Review.** Look above all at step 2 and the pop of a hold; that no simulated number moved; that a tick with no news
writes no component.

**Not in it.** `LightningStrike`; `env.competitive_lock`; presets as assets; the shelter map and the clipmap, which
each machine makes itself; wind, which follows from the clock and the grid; weather by interest:
everyone gets all of it.

**Spec.** Item 14; "Networking and determinism"; task slicing step 6.

**Built (review).** As the text, with these differences:

- **The components hold one state each.** Replication registers only derived codecs, so
  `NetWeatherClock`, `NetWeatherAuthored` and `NetWeatherRegions` each have a field `state`
  (`ClockState`, `AuthoredState`, `RegionsState`) whose codec is written by hand, as `NetJournal`'s
  objectives are.
- **Ground carries its time.** A late joiner gets what was written at a region's last turn, up to 32
  seconds ago (over an hour of game time), which was up to 0.18 off after an hour of rain.
  `RegionsState::ground_at_s` says when it was, and `SurfaceWetness::set_region_from` brings it to
  the client's time in at most four steps. `SurfaceWetness::skip_to` moves the surface's time when
  the clock is set, and `wetness_drivers` is the plugin's sun and wind, now public.
- **A clock that was set rewrites everything:** the authored part and every region, in the same tick.
  The client reads all components again when it set its own clock by more than
  `REWIND_TOLERANCE_S`, since its grid then lets go of its chains. For less it keeps them, and the
  ground under roofs with them, and only places the fronts again.
- **The clock may step back when time slows.** A difference is judged in real seconds. 20 game seconds are nothing at 120 and far at 1, and to wait for them
  would take that long.
- **A pop touches every region that the hold covered,** not only those that waited. A client that
  hears of the pop a moment later may have kept a decision waiting that the server took.
- **Both event components carry the authored part's revision.** They can arrive ticks apart. When the
  authored part changes, a client asks again the chains that are not older than it.
- **A grid that has touched all its regions is another grid,** and everything is written. A match's new
  grid can be made like the last one and be changed as often. A grid that was put in and has had no
  update yet is not sent: it has no weather and no calendar.
- **A client's grid is led from the first tick on,** so that it is clear while it waits, and it is
  emptied when the server's grid goes away.
- **A client takes 128 entities a tick, 1,024 regions.** A server writes a region at its turn, so on
  a map of 10,240 a joiner has up to 43 game hours of decisions to catch up on, and 73 at the fastest
  clock: 13 and 19 ms in one tick.
- **A turn takes more entities on a big or fast world,** so that every region has had its turn within
  half of `CATCH_UP_LIMIT_S`: 10,240 regions at the fastest clock take 7 a turn.
- **`WeatherGrid::set_led(true)` empties the grid,** so that a client whose grid had started, or was put
  in later, shows none of its own weather. `set_led(false)` lets it go on alone.
- **`entered`** shows only when a grid goes on alone after it was led, since a led grid drops no
  front. `the_wire_keeps_every_number` tests that it arrives.
- `a_quiet_second_is_small` holds the mean of 64 seconds, 193 bytes. The largest of them, with four
  ramps under way, is 222. 32 fronts are 1,066 bytes. The most that a message can be is 2.6 KB.
- **`euc_weather::snapshot_hz`** reads `env.snapshot_hz` from the game's resolved settings, for
  `install`. An engine crate has to read a setting that is `live`.

Checked:

- **Tests.** 24 in `euc_gameplay_net`'s `tests/weather.rs`, one of `per_turn` beside the code,
  `tests/weather_alloc.rs` (nothing is allocated in a quiet tick on either side), and
  `a_led_grid_waits_for_its_leader` in `euc_weather`'s `tests/grid.rs`. `euc_weather`'s other tests
  pass unchanged, so no simulated number moved.
- **Controls.** Each mistake was put in by itself, and a test failed for it. First these: chains sent
  as looks; no touch at a hold's pop; a parked region freed by the client; `entered` left out; fronts
  not moved on to the client's time; the clock set at each message; no wetness sent; wetness set
  when it was close enough; ground not carried on; no fingerprint; ramps always sent; a led grid that
  draws its own weather; one entity a turn on any world; nothing read again after a set clock; the
  components written every tick. After the review also: a pop that touches only what waited; chains not
  asked again after a pop; chains from before the pop asked too; a new grid of the same make not
  noticed; any set starting everything again; the fronts not placed again after a set; a client that
  waits under its own weather; the weather kept when the server's grid is gone; a fingerprint without the
  calendar; a grid sent before its first update; everything taken in one tick.
- **`bench_snapshot`** (64 touched regions and 8 fronts, written and encoded, release, in a cloud
  container and not on reference hardware): median 0.0078 ms over 150 samples, target 0.05, limit
  0.10. The longest tick of a joiner, from a server that has gone round once: 0.09 ms at 256 regions,
  and at 10,240 regions 1.8 ms in each of 10 ticks, or 2.8 ms at the fastest clock.
- **Damaged messages:** of 100,000, 73,825 were taken and 26,175 refused, without a panic.
- **Review.** [wthr06-review.md](../../../../reviews/wthr06-review.md), Decision Maker (delegated).
  All it asked for is in. Of its options, `the_clock_follows` over a bad link is in as a case of
  `a_clock_that_slows_keeps_the_ground`. A look's numbers are not held to a range, and a ramp's last
  quarter of a second may be skipped by a client that is behind.

### WTHR-07 Coarse wetness

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-04, WTHR-02, WTHR-05 | done |

**Goal.** The ground remembers the weather: per region, how wet, puddled, snowy and muddy it is,
building up under rain and snow and drying under sun, wind and warmth.

**Read first.** Module spec: "Surface wetness, puddles and snow", "What to build" item 10, the
surfaces block of "Public API sketch", the wetness note under "Performance budgets" (P4 is the
coarse path), ENV-D4. Code: `euc_weather/src/grid.rs`, `plugin.rs`.

**Change.** `euc_weather`: new `src/wetness.rs`, re-exported; `plugin.rs` updates a
`SurfaceWetness` resource after the grid and the wind. New `tests/wetness.rs`.

**API.**

```rust
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct SurfaceSample { pub wetness: f32, pub puddle: f32, pub snow_m: f32, pub mud: f32, pub exposure: f32 }
pub struct WetnessDrivers { pub sun_elevation_deg: f32, pub wind_speed_m_s: f32 }
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct WetnessModel { pub saturation_mm, puddle_capacity_mm, puddle_drain_mm_per_h,
    evaporation_mm_per_h, shade_evaporation, snow_below_c, snow_m_per_mm, snow_cap_m,
    melt_mm_per_h_per_c, mud_rise_h, mud_fall_h: f32 }
impl WetnessModel {
    pub fn evaporation_mm_per_h(&self, weather: &WeatherState, wind_speed_m_s: f32,
                                sun_elevation_deg: f32, exposure: f32) -> f32;
    pub fn step(&self, surface: SurfaceSample, weather: &WeatherState, wind_speed_m_s: f32,
                sun_elevation_deg: f32, dt_s: f32) -> SurfaceSample;
}
pub const WETNESS_STEP_MIN_S: f64 = 1.0; pub const WETNESS_STEP_MAX_S: f64 = 300.0;
pub const WETNESS_CATCH_UP_LIMIT_S: f64 = 7.0 * 86_400.0;
pub struct SurfaceWetness { /* one SurfaceSample per region */ }   // Resource
impl SurfaceWetness {
    pub fn new(model: WetnessModel) -> Self;   pub fn model(&self) -> &WetnessModel;
    pub fn update(&mut self, grid: &WeatherGrid, drivers: WetnessDrivers);
    pub fn region(&self, id: RegionId) -> Option<SurfaceSample>;
    pub fn set_region(&mut self, id: RegionId, surface: SurfaceSample);
    pub fn sample(&self, pos: WorldPos) -> SurfaceSample;
    pub fn sample_coarse(&self, pos: WorldPos) -> SurfaceSample;
    pub fn at_s(&self) -> f64;
}
```

**Steps.**
1. `WetnessModel::step` is the whole model, pure, in millimetres of water: precipitation times
   exposure falls as water above `snow_below_c` and as snow at or below it; lying snow melts by
   degrees above it; water soaks the ground up to `saturation_mm`, then fills puddles up to
   `puddle_capacity_mm`; puddles drain; evaporation (dry air, sun under the cloud, wind,
   warmth; a share of it in shade) takes water from puddles first; mud follows soaked ground
   slowly and firms up more slowly.
2. `SurfaceWetness::update` integrates every region from its time to the grid's, under the grid's
   weather now (fronts and overrides included) and each region's wind factor: nothing until
   `WETNESS_STEP_MIN_S` has passed, steps of at most `WETNESS_STEP_MAX_S`, and no integration
   over a jump of more than a week or back in time.
3. `sample_coarse` blends the four nearest regions like the weather. `sample` is the same until
   the clipmap (WTHR-09). Exposure is 1 everywhere until the shelter mask (WTHR-09).
4. The plugin updates a `SurfaceWetness` in the world after the grid and the wind, with the sun's
   elevation from `CelestialState` and the prevailing wind speed from a following `WindField`.

**Tests.** `tests/wetness.rs`:
- `rain_wets_the_ground_then_fills_puddles` (gate, accumulation).
- `the_ground_dries_when_the_rain_stops` (gate, drying): puddles first, then the ground; each of
  sun, wind, warmth and dry air speeds it; cloud and night slow it.
- `sheltered_ground_stays_dry_and_dries_in_the_shade` (the spec's exposure 0 case).
- `snow_lies_below_freezing_and_melts_into_the_ground`.
- `a_step_is_pure_and_in_range_whatever_it_is_given`: 20k seeded cases with NaN and infinities.
- `regions_under_a_storm_get_wet_and_the_rest_stay_dry`.
- `the_surface_integrates_the_same_whatever_the_update_rate`.
- `a_set_clock_does_not_flood_or_bake_the_ground`.
- `the_model_reads_from_ron_and_keeps_its_defaults`.
- `the_plugin_wets_the_ground_under_the_grids_rain`.

**Settings.** None. `env.wetness_hz` and `env.server_precise_wetness` are the clipmap's (WTHR-09).

**Done when.** `cargo test -p euc_weather` and `cargo run -p xtask -- ci` pass.

**Review.** `step` is pure; no clipmap, no shelter payload and no terrain dependency arrived early.

**Built (review).** As the text.
- **Wetness is integrated state, not a pure function of the snapshot.** ENV-D4 and the spec's
  networking section say wetness is not sent because it is a function of replicated state. It
  is a function of the weather's history, so a client that joins late, or a server restored
  from a save without it, starts dry and only converges as the ground wets and dries. The
  coarse values are small (five numbers a region), and WTHR-06 sends them. `set_region` and serde on `SurfaceSample` are there for
  it. This is the one place the spec's claim does not hold as built.
- **The model's numbers are data, not settings or constants.** `WetnessModel` is a serde and
  `Reflect` struct with temperate defaults, so a game with other ground sets its own; no key
  was added to the settings file.
- **Game seconds, with a floor on the step.** At a 1:1 clock the surface integrates once a game
  second (the spec's 1 Hz region rate); on a fast clock every tick. Results for one tick
  sequence are bit-identical; different cadences agree to about 1e-3 under steady weather
  (tested), not to the bit, because each step reads the weather as it is at the update.
- **Every region is stepped on each integration**, so the cost grows with the region count: fine
  for P4 maps (64 to a few hundred regions); the 10,240-region grid needs the dirty-region
  treatment WTHR-11 gives the wind. Not measured against the 0.05 ms row.
- **Exposure is carried per region** and is 1 until WTHR-09 reads the shelter mask; `step`
  already honours it (rain and sun scale with it), which is what the spec's "drying under
  exposure 0" unit case tests.
- **Dust**, which the spec's scope lists beside mud, is not built: no WP or API names it.
- **Mutations run, with the tests that fail:** rain ignoring exposure (`sheltered_ground_…`); no
  evaporation (`the_ground_dries_…`, `regions_under_a_storm_…`, `sheltered_ground_…`); no
  snow threshold (`snow_lies_…`, `sheltered_ground_…`).
- **Still open.** `bench_wetness` is not written. The model's defaults are plausible, not
  calibrated: a person should look at drying times in the P4 game (about a day for full
  puddles in fair weather).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-a.md` A7, its provisional dependency WTHR-05 now done (`reviews/done-sweep/batch8-ruling-a.md` A8); record `reviews/done-sweep/WTHR-07.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### WTHR-08 Agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-07 | done |

**Goal.** An agent can give a headless session time and weather, read and change them, and run the
session forward to a game time, through `env_*` tools registered with the engine's MCP server.

**Read first.** Module spec: "Agent surface". Build README rule 12. Code:
`euc_agent_surface::session` (`SessionAccess`, `SessionMut`), `euc_physics/src/agent_surface.rs`
as the model of a session surface, `euc_engine_mcp/src/lib.rs` (`engine_registry`),
`euc_engine_mcp/tests/contract.rs`.

**Change.** `euc_weather`: a `tools` feature over optional `euc_agent_surface` and `serde_json`;
new `src/agent_surface.rs`; new `tests/agent_surface.rs` (needs `tools`). `euc_engine_mcp`:
depends on `euc_weather` with `tools`, re-exports and registers `EnvSurface`, new `tests/env.rs`.
`euc_engine_mcp_client/catalogue.json` regenerated. `docs/agents.md` gains the `env` rows.

**API.**

```rust
#[cfg(feature = "tools")]
pub struct EnvSurface { /* Arc<dyn SessionAccess> */ }
impl EnvSurface { pub fn new(sessions: Arc<dyn SessionAccess>) -> Self; }
impl AgentSurface for EnvSurface {}          // namespace "env"
pub const ENV_INVARIANTS: [&str; 7];
```

| Tool | Input | Permission |
|---|---|---|
| `env_setup` | `session`, `width?`, `height?`, `cell_m?`, `seed?`, `latitude_deg?`, `longitude_deg?`, `game_seconds?`, `time_scale?`, `paused?` | `world.write` |
| `env_time_get` | `session` | `world.read` |
| `env_time_set` | `session`, `game_seconds?`, `time_scale?`, `paused?` | `world.write` |
| `env_weather_at` | `session`, `pos` | `world.read` |
| `env_weather_set` | `session`, `region`, `state` | `world.write` |
| `env_front_spawn` | `session`, `kind`, `centre`, `velocity_m_s?`, `radius_m?`, `lifetime_s?`, `profile?` | `world.write` |
| `env_override_push` | `session`, `state`, `rank?`, `region?`, `hold?` | `world.write` |
| `env_override_pop` | `session`, `override_id` | `world.write` |
| `env_wind_sample` | `session`, `pos`, `altitude_m?`, `t_game_s?` | `world.read` |
| `env_wetness_sample` | `session`, `pos`, `coarse?` | `world.read` |
| `env_fast_forward` | `session`, `game_seconds`, `max_ticks?` | `session.manage` |

**Steps.**
1. `env_setup` puts a clock, a place under the sky, a `WeatherGrid` under the temperate climate,
   a `WindField` and a `SurfaceWetness` in the session's world, and adds a `weather.tick` system
   to its schedule that calls `tick_weather` with the nominal tick. A session's world is owned
   by the host, so the system, not `WeatherPlugin`, is what steps it. The other tools return a
   not-found error naming `env_setup` until it has run.
2. Every `env_*` call refreshes the tick length from the session's tick rate. Writes bring the sky,
   grid, wind and wetness to the clock at once (`tick_weather` with no time).
3. `env_fast_forward` steps the session's own ticks (`SessionMut::step_ticks`) in batches until the
   clock reaches the target or `max_ticks` (at most 10,000 a call) is spent, and reports the
   ticks and whether it got there. It refuses a paused or frozen clock.
4. A state argument is a kind and an intensity (the kind's usual look) with any other field given
   in its place.

**Tests.** `euc_weather/tests/agent_surface.rs`, over a host that is not the MCP server:
- `a_session_has_no_weather_until_setup`.
- `the_clock_reads_and_sets_and_ticks_with_the_session`.
- `fast_forward_matches_a_live_run` (gate): one session fast-forwards six game hours, another is
  stepped the same number of ticks by its host; `game_seconds` is equal to the bit, and so are
  the weather, wetness and wind read back. Also: the 10,000-tick cap, `max_ticks`, already
  there, a frozen clock.
- `weather_fronts_and_overrides_are_set_through_the_tools`.
- `reads_need_world_read_writes_world_write_and_fast_forward_session_manage`.
`euc_engine_mcp/tests/env.rs`: `fast_forward_matches_session_step_on_a_real_session`, the same gate
on the server's own sessions against `session_step`. `tests/contract.rs` and the client's
catalogue test cover the new tools.

**Settings.** None.

**Done when.** `cargo test -p euc_weather --features tools`, `cargo test -p euc_engine_mcp --test env
--test contract`, `cargo test -p euc_engine_mcp_client` and `cargo run -p xtask -- ci` pass.

**Review.** `euc_weather` without `tools` links no `euc_agent_surface` (`xtask ci` checks it); the
surface holds no state of its own outside the session's world.

**Built (review).** As the text.
- **Names.** The spec writes `env.time_get`; tools here are `env_time_get` and so on, the
  repository's underscore rule (EMCP-D9).
- **`env_setup` is new**, and explicit: a session has no weather until asked, so a read tool
  never changes a world, and sessions that do not want weather pay nothing. Its grid is centred
  on the origin under `ClimateProfile::temperate()`; loading a game's climate asset into a
  session waits for assets by id.
- **Not built from the spec's table:** `env.preset` (needs `WeatherPreset` assets by `AssetId`;
  `env_override_push` and `env_override_pop` do the same job with an inline state) and
  `env.snapshot` (WTHR-06). `env_front_spawn` returns a front id, not an entity (fronts live in
  the grid, WTHR-04).
- **One permission a tool.** `ToolDesc` carries one permission, so `env_fast_forward` needs
  `session.manage` (it steps the session) and not also `world.write`. Audit is the registry's.
  The competitive-lock rejection is WTHR-10's.
- **Fast-forward is ordinary stepping**, so everything else in the session's world runs too. That
  is the point of the gate (the same state as a live run) and the reason for the 10,000-tick
  cap; a caller raises `time_scale` with `env_time_set` to cover more game time per tick.
- **A changed tick rate reaches the weather at the next `env_*` call**, not at once: the
  session's rate lives in the host, below which this crate cannot look. The tests cover the
  refresh.
- **`ENV_INVARIANTS`** holds the spec's seven invariants as text; `AgentSurface` has no
  invariants hook yet, so nothing serves them.
- **Mutations run, with the tests that fail:** fast-forward setting the clock instead of stepping
  (`fast_forward_matches_a_live_run`); fast-forward under `world.write` (`reads_need_…`); the
  system not ticking (four of the five tests).
- **Still open.** Sessions opened as child processes route `env_*` like other session tools; not
  exercised here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-b.md` B6 (doubled sample, read in full), with `cargo test -p euc_weather --features tools` logged (`ci-logs/done-sweep/extra-b10.log`:29 to :47); record `reviews/done-sweep/WTHR-08.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### WTHR-09 Shelter mask and wetness clipmap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | WTHR-08, WPART-06 | done |

**Ruling.** `reviews/wthr09-ruling.md` (Decision Maker, 2026-12-18) split the old "Clipmap,
shelter, seasons and data layers" into this WP and WTHR-15 (seasons and data-layer signals).
Both are CPU-only. The ruling's sections 1, 2 and 5 are this WP's design; its "must not" list
binds it: no GPU, render types or `euc_terrain`, no shelter derived from geometry at run time,
no replicated clipmap or class tables, no gameplay or `sample_sheltered` read of the clipmap, no
Markov blending, snapshot or WTHR-03 to WTHR-05 result change, no new settings keys or budget
rows, and no `verify/baselines` change.

**Goal.** Roofs, bridges and canopy keep the ground under them dry and free of snow, puddles
pool where the ground can hold them, and a client has the sheltered surface around its camera
as a render cache.

**Change.** `euc_weather`: new `shelter.rs`, `clipmap.rs`; edits to `wetness.rs`, `plugin.rs`,
`agent_surface.rs` (`env_wetness_sample` reads the shelter when the world has one; fix
`coarse`'s description, regenerate the client catalogue), `lib.rs`; `EnvError::BadShelter`; the
`euc_world` edge. Docs: Implementation status, the `SHLT` bullet, `progress.md`, ENV-09's Scope
sentence.

**API.**

```rust
pub const SHELTER_KIND: &str = "shelter"; pub const SHELTER_MAGIC: [u8; 4] = *b"SHLT"; pub const SHELTER_VERSION: u16 = 1;
pub struct ShelterMask { pub cell: CellId, pub resolution_m: f32, pub side: u16, pub exposure: Vec<u8>, pub puddle_capacity: Vec<u8> }
impl ShelterMask { pub fn open(cell: CellId, resolution_m: f32, side: u16) -> Self; pub fn encode(&self) -> Vec<u8>;
    pub fn decode(bytes: &[u8]) -> Result<Self, EnvError>; }
pub struct ShelterMap; /* Resource */ impl ShelterMap { pub fn new(grid: GridDesc) -> Self;
    pub fn insert(&mut self, m: ShelterMask) -> Result<(), EnvError>; pub fn remove(&mut self, c: CellId);
    pub fn exposure_at(&self, p: WorldPos) -> Option<f32>; pub fn capacity_at(&self, p: WorldPos) -> Option<f32>;
    pub fn len(&self) -> usize; pub fn heap_bytes(&self) -> usize; pub fn revision(&self) -> u64; }
pub struct ShelterKind; impl ShelterKind { pub fn new(grid: GridDesc, server_relevant: bool) -> Self;
    pub fn ignored_layer_payloads(&self) -> u64; }  impl CellPayloadKind for ShelterKind {}
pub struct WetnessSettings { pub refresh_hz: u32, pub server_precise: bool } // Resource; from_settings
pub const EXPOSURE_CLASSES: [f32; 4] = [0.0, 0.25, 0.5, 0.75];          // 1.0 is the coarse cell
impl SurfaceWetness { pub fn update_classes(&mut self, grid: &WeatherGrid, drivers: WetnessDrivers, regions: u32);
    pub fn sample_sheltered(&self, p: WorldPos, shelter: &ShelterMap) -> SurfaceSample;
    pub fn region_classes(&self, id: RegionId) -> Option<[SurfaceSample; 4]>; }
pub const CLIPMAP_LEVELS: usize = 3; pub const CLIPMAP_SIDE: u32 = 256; pub const CLIPMAP_TEXEL_M: [f64; 3] = [1.0, 4.0, 16.0];
pub struct WetnessClipmap; /* Resource */ impl WetnessClipmap { pub fn new() -> Self; pub fn set_centre(&mut self, p: WorldPos);
    pub fn refresh(&mut self, w: &SurfaceWetness, s: Option<&ShelterMap>, max_rows: u32) -> u32;
    pub fn level(&self, i: usize) -> Option<ClipLevel<'_>>; }
pub struct ClipLevel<'a> { pub texel_m: f64, pub min_texel: [i64; 2], pub texels: &'a [[u8; 4]], pub revision: u64 } // toroidal
```

**Steps.**
1. **Classes.** Each region keeps four more `SurfaceSample`s at exposure 0, 0.25, 0.5 and 0.75
   (1 is the coarse cell), under the coarse step, catch-up and reset rules. They are sliced
   round-robin by `RegionId`, `regions × env.wetness_hz × nominal_tick_dt` a tick by
   accumulator: camera-independent, the same on server and client. `set_region` also resets
   that region's classes.
2. **`sample_sheltered(pos, &ShelterMap)`.** Exposure `e` and capacity from the nearest 1 m
   texel; lerp the two classes around `e` in the four nearest regions; blend with
   `sample_coarse`'s weights; `puddle *= capacity / 255`. No mask resident: exactly
   `sample_coarse`. At 255/255: equal to it bit for bit. `sample` keeps WTHR-07's meaning.
3. **`WetnessClipmap`**, a client render cache; servers never make one. 3 levels of 256² at 1,
   4 and 16 m; 4 bytes a texel (wetness, puddle already gated, snow / cap, mud), about 786 KB;
   toroidal by world texel. A move past 1/8 of a level shifts it by whole texels; `refresh`
   fills exposed bands first, uncapped, then `max_rows` round-robin; the plugin passes
   `768 × wetness_hz × nominal_tick_dt` (26 rows a tick at 60 Hz, 2 Hz). Levels 1–2 read the
   mask's 4 m and 16 m means. A `revision` per level. ENV-09 inserts, centres and uploads it.
   Gameplay never reads the clipmap; server gameplay reads `sample_coarse` unless precise
   wetness is on.
4. **`ShelterMask`**, a cooked top-down mask per leaf cell, never geometry at run time (ENV-D8,
   invariant 7); TERR-39 cooks it, tests build masks in code. Layout (LE): `b"SHLT"`, `u16`
   version 1, `f32 resolution_m`, `u64` cell, `u16 side`, then two `u8` planes of `side²`,
   z-major: exposure (0 roof, 255 sky), puddle capacity (255 = the model's capacity, 0 sheds
   water). Level-0 cells only; `side × resolution_m = leaf_size_m`; `side` ≤ 1024. Heap
   `BTreeMap<CellId, _>`, 4 m and 16 m means made at insert.
5. **`ShelterKind`** (`"shelter"`, `TerrainTileKind`'s pattern): decodes in `on_loaded` (a bad
   blob fails the cell), inserts into a `ShelterMap` on activate, removes on deactivate.
   `server_relevant` = `env.server_precise_wetness`. A `SHLT` in a data layer is counted in
   `ignored_layer_payloads`, not applied (until WTHR-16). The map changes only on cell activation,
   and the clipmap marks those texels stale.
6. **Settings.** `env.wetness_hz` (class and clipmap rates; its help text fixed) and
   `env.server_precise_wetness` go live: `WetnessSettings::from_settings` and
   `WeatherPlugin::from_settings` read them, `install_weather` inserts the defaults, a bad
   value is `BadSetting`.

**Tests.** `tests/shelter.rs`: `a_shelter_mask_round_trips_and_its_layout_is_locked`;
`a_bad_shelter_blob_is_an_error_not_a_panic` (plus 10k seeded blobs);
`the_shelter_kind_follows_cells_in_and_out`; `a_layer_shelter_payload_is_counted_not_applied`;
`servers_load_shelter_only_with_precise_wetness`; **`roofs_stay_dry_in_the_rain`** (gate: after
two game hours of storm, exposure 0 has zero wetness, puddle and snow, open ground is soaked,
0.5 lies between); `sheltered_ground_dries_in_the_shade`;
`open_sky_with_a_mask_equals_the_coarse_value` (bits); `without_a_mask_the_sample_is_the_coarse_one`;
`puddles_follow_the_capacity_plane`; `class_tables_agree_whatever_the_slice_rate` (1e-3);
`the_sheltered_sample_does_not_depend_on_the_camera`. `tests/clipmap.rs`:
`three_levels_of_256_texels_at_1_4_and_16_m`; `texels_match_the_sheltered_sample` (1/255);
`recentring_shifts_whole_texels_and_fills_the_exposed_band`; `a_teleport_refills_every_level`;
`every_texel_refreshes_at_the_wetness_rate`; `wetness_settings_read_and_refuse_bad_values`.
Agent surface: `wetness_sample_reads_the_shelter_when_there_is_one`.
`fast_forward_matches_a_live_run` and `wind_samples_keep_their_bits` pass unchanged.

**Budget.** `bench_wetness` times the P5 tick its row names (coarse step, one class slice, 26
rows, 256 regions, masks resident): 0.15 ms target, 0.30 ms hard. Recentre and teleport costs
are printed, not recorded. No row changes; `verify/baselines` untouched; the reference run is
VER-20's.

**Done when.** `cargo test -p euc_weather` with and without `tools`, `cargo test -p
euc_engine_mcp --test env --test contract`, `cargo test -p euc_engine_mcp_client`, and `xtask
check-server`, `check-settings` and `ci` pass; the container's `bench_wetness` median is
recorded.

**Review.** No tick allocation after warm-up; a server without precise wetness loads no mask.

**Spec.** [time-weather.md](../../modules/world/time-weather.md) ("Surface wetness, puddles and
snow", the `SHLT` bullet, budgets); task slicing step 9.

**Built (review).** As the text, in `euc_weather/src/shelter.rs`, `clipmap.rs`, `wetness.rs`,
`plugin.rs`, `agent_surface.rs` and `lib.rs`, with the peer edge `("euc_weather", "euc_world")`
in `engine/layers.ron`. Choices made here:
- **`sample` keeps WTHR-07's meaning** (the coarse value), a deviation from the spec's sketch,
  where `sample` reads the clipmap: gameplay never reads the clipmap, and the clipmap is
  `sample_sheltered` at texel centres, so a reader that wants shelter calls that with the
  world's `ShelterMap`.
- **Class times.** Each region's classes keep their own game time (NaN before the first
  visit). The coarse surface's start, a resize, a jump back and a jump past a week restart them
  all at the grid's time; a slice visit then integrates a region from its own time as the
  coarse cell is. `set_region` gives each class the set values at the class's exposure, timed
  from the surface's time. The slice's accumulator lives in `SurfaceWetness` (crate-private);
  a world tick with no time (`install_weather`, the agent surface's writes) slices nothing.
- **The plugin** steps the classes after the coarse update each tick and refreshes a
  `WetnessClipmap` only where the world has one (a client renderer inserts it); `WetnessSettings`
  falls back to its defaults in a world without one (an agent session).
- **Blob rules.** `decode` refuses a short or long blob, another magic, a resolution that is not
  positive and finite, a side of 0 or past 1,024, and a cell that is not level 0 **and slab 0**
  (the slab rule is added: a top-down mask covers a whole leaf column); a newer version is
  `EnvError::BadVersion`, everything else `BadShelter`. `ShelterMap::insert` also checks the
  planes' lengths, that the grid holds the cell, and `side × resolution_m` against the leaf edge
  (to 1e-6 of it). `ShelterKind` refuses a mask whose header names another cell.
- **Layer payloads** are counted and not decoded; `ShelterKind` overrides `on_layer_activate` to
  do nothing. `ignored_layer_payloads` is the kind's own counter, read before it is boxed into
  `Activation` (the test calls the kind directly for it).
- **Means.** The 4 m and 16 m means are rounded averages of `round(4 / resolution_m)` and
  `round(16 / resolution_m)` texels a side, for both planes; level 1 and 2 texels use them in
  `sample_sheltered`'s formula.
- **Clipmap.** `new()` is centred on the origin with every texel to fill. A level holds
  exposed rows and columns by toroidal index (filled first, uncapped; a move of a whole level
  or more marks every row) and rows a shelter change touched (filled first inside `max_rows`,
  then the round-robin over the three levels' 768 rows). The shelter map keeps its last 64
  changes with their revisions; a clipmap further behind, or one that sees a map come or go,
  marks every row. `refresh` returns rows written, a column counted as a row. A row is filled
  by a row sampler that blends each region column's classes along z once and reuses a column
  pair's values while the exposure repeats: the same sums as `sample_sheltered` in another
  order, so texels match it to 1/255 (tested), not to the bit.
- **Agent surface.** `env_wetness_sample` reads `sample_sheltered` when the session's world has
  a `ShelterMap`; `coarse: true` reads `sample_coarse`. Its descriptions changed and
  `euc_engine_mcp_client/catalogue.json` is regenerated.
- **Outside the WP, the smallest fix that keeps the browser build.** `euc_world`'s IO bridge
  named `std::time::Instant` where `euc_io`'s deadline takes `web_time::Instant`, so
  `euc_world` did not compile for wasm32; until now nothing in the 3D browser client linked it.
  This WP links it there through `euc_weather`, so the bridge now names `web_time::Instant`
  (the same type on native) and `euc_world` depends on `web-time`.
- **Memory.** `ShelterMap::heap_bytes` reports what the masks and their means hold (about 33
  KB a 128 m leaf at 1 m); it is not charged to a `MemTag`, since `euc_weather` does not link
  `euc_memory`.
- **Tracy and `dlclose`.** Linking `euc_world` put Tracy's C++ client into `euc_script`'s plugin
  host, and on Linux that client makes `dlclose` a no-op, so no plugin was unmapped. Tracy is
  now behind `euc_diagnostics`' `tracy` feature, off by default, with `manual-lifetime`
  (reviews/wthr09-dlclose-ruling-2026-12-19.md).

**Measured.** `bench_wetness` on the 4-core cloud container (Xeon @ 2.30 GHz, release, 15
samples): medians 0.196 to 0.234 ms over the last five runs, 0.196 ms in the final one,
against the 0.15 ms target and 0.30 ms hard limit. The coarse step is about 0.02 ms, a class slice a few µs, and the 26 rows
the rest (about 0.1 to 0.13 ms with masks, 13 to 18 ns a texel). Printed: a recentre of every
level (630 rows and columns) about 3.4 to 3.6 ms, a teleport (768 rows) about 2.7 to 3.0 ms. These
are not the reference runner's numbers (VER-20).

**Still open.**
- `bench_wetness` is over its 0.15 ms target on the container (under the 0.30 ms hard limit);
  the reference run decides the row (VER-20). The texel fill is the cost; a further step would
  fill a row in exposure runs or in four-lane batches.
- `SHLT` is cooked by TERR-39 (review). Shelter from data layers is
  WTHR-16 (review), which replaced `ignored_layer_payloads`. Seasons and the data-layer signals
  are WTHR-15. Late-joiner wetness, classes included, is WTHR-06's.
- `xtask ci` (hours long) was not run for this WP. The commands under "Done when" but `ci`
  were, with fmt, clippy (native, `tools` and wasm32), `check-plan`, `check-deps`,
  `check-det-math`, `check-feature-tests` and `budgets-sync --check`.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1115. `bench_wetness` misses its 0.15 ms target on a container (0.196 to 0.234 ms) and is inside its 0.30 ms hard limit; its reference run is carried to VER-20. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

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

### WTHR-12 Weather benches

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-03 | done |

**Goal.** Write `bench_regions` against `verify/baselines/reference/euc_weather.json`; its budget
row is in the module spec and has a target in the baselines (VER-12), and no WP owned it. The row
measures decisions per tick under the event-driven grid, so its "sliced across the 1 Hz bucket"
wording is for a person to restate (a budget; not changed here). `bench_celestial` (WTHR-02),
`bench_fronts` (WTHR-04), `bench_wind_one` and `bench_wind_batch` (WTHR-05) and `bench_wetness`
(WTHR-07) are equally unwritten and may be folded in when those WPs are ruled. Off the P3b → P4
gate. Filed by the WTHR-03 done ruling (`reviews/done-sweep/batch4-ruling-b.md` B9).

**Tests.** The benches record through `euc_verify_harness::bench` and are `#[ignore]`d in ci, as
other benches are.

**Spec.** [time-weather.md](../../modules/world/time-weather.md) (budgets).

**Built (review).** `euc_weather/tests/bench.rs`, with `euc_verify_harness` as a
dev-dependency: `bench_regions` and, folded in since their WPs are done, `bench_celestial`,
`bench_fronts`, `bench_wind_one`, `bench_wind_batch` and `bench_wetness`, each under the name
its baseline row has. `bench_snapshot` is WTHR-06's, in
`euc_gameplay_net`'s `tests/weather.rs`. A plain test,
`the_bench_fixtures_do_their_work`, checks each fixture does what its bench claims to time
(every region decides, the fronts all move, the field follows the weather and the batch
equals one query at a time, the surface integrates). The fixture is a 16 × 16 grid of
default regions (the budget's 256 near regions) on the temperate climate, with 32 fronts of
every kind for the fronts, wind and wetness benches. Provisional on: nothing (WTHR-03 and the
folded-in WPs are done). Choices made here:
- **`bench_regions` times the worst tick, unsliced:** one `WeatherGrid::update` in which every
  one of the 256 regions takes its decision (the clock moved by the climate's longest dwell),
  on a fresh copy of the started grid each sample, scaled to 256 decisions. The event-driven
  grid takes a decision only when one is due, so a typical tick does none; the budget's
  "sliced across the 1 Hz bucket" wording is left for a person to restate (a budget; not
  changed here).
- **`bench_fronts` is one tick at the default time scale** (two game seconds a tick), the cost
  a game pays: the fronts move, and about one tick in thirty a region's decision falls in
  (printed).
- **`bench_celestial` is one tick of the clock and `celestial`**, and `bench_wind_one` one
  query, each timed over a thousand and divided, since one is too short to time.
- **`bench_wetness` times the coarse surface's integration** (every region one step, once a
  game second): the budget names the P5 clipmap, which is not built.

Measured on the cloud container (4 cores, release, one test thread, medians of 15):
celestial 0.84 µs, fronts 0.03 µs, regions 0.024 ms, wind one 163 ns, wind batch 0.16 ms,
wetness 0.11 ms. These are not the reference runner's numbers.

Still open:
- `bench_wind_one` (163 ns: over its 80 ns target, under its 200 ns hard limit) and
  `bench_wind_batch` (0.16 ms: over its 0.12 ms hard limit) for a field that follows the
  weather (an epoch draw, two while the wind turns, and the region factors blended per
  query). Not changed here: filed as WTHR-13.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-C.md P23. A run on the reference runner to fill `samples` in
  `verify/baselines/reference/euc_weather.json` (baselines are a protected area; not written).
- Person check (delegated, Decision Maker, 2026-11-28): decided and made, reviews/done-sweep/batch27-ruling-C.md P24: "Region update, 256 near regions, worst tick (every region deciding in one update)". Restate the `bench_regions` row's "sliced across the 1 Hz bucket" wording.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, with #594 retro-reviewed and clear (`reviews/done-sweep/retro-WTHR-12.md`) and all six benches in `ci-logs/done-sweep/extra-b27-benches-2.log`; P24 decided and made here; carry: the reference run to VER-20 (P23); record `reviews/done-sweep/WTHR-12.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### WTHR-13 Wind sampling within its budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-12 | done |

**Goal.** Bring `bench_wind_batch` under its 0.12 ms hard limit, and `bench_wind_one` closer to
its 80 ns target, for a `WindField` that follows the weather, with every result bit-identical
to today's. WTHR-12 measured about 163 ns a query and 0.16 ms for 1,024 on the cloud container,
against 80 ns (hard 200 ns) and 0.05 ms (hard 0.12 ms). If the hard limit cannot be met without
changing results, restate the budget with the measurements that show why; a bound is never
loosened only to pass.

**Read first.** [time-weather.md](../../modules/world/time-weather.md) (wind, budgets);
`euc_weather/src/lib.rs` (`WindField::sample`, `follow`, `WindWeather::draw`, `value_noise`);
`euc_weather/tests/bench.rs`; ENV-13's `WindField::frame` and `sample_in`, which must stay
bit for bit with `sample`.

**Change.** Find where a following sample's time goes, then:
- Draw the wind rose once per epoch, not once per query: `follow` caches the draws of the
  epochs around the grid's time (the one before, this one and the two after), and `sample`,
  `prevailing` and `frame` read the cache, drawing only for an epoch outside it. A cached draw
  is the same `draw(epoch)` call made earlier, so its bits are the same.
- Hoist the lattice hash's per-axis products out of `value_noise`'s eight corners: each corner
  shares six of them, and `key ^ x·Kx ^ z·Kz ^ t·Kt` then one SplitMix finaliser is the same
  hash as before.

**API.** No public change. `WindWeather` (private) gains the cached draws and the epoch they
start at.

**Steps.** Profile the batch bench (callgrind), write a test that pins today's sample bits
before changing anything, cache the draws, hoist the hash products, measure before and after.

**Tests.**
- `wind_samples_keep_their_bits` (`tests/wind.rs`): a digest of a following field's samples
  from two epochs back to three ahead (turns and epochs outside the cache included), of the
  plain field, of `sample_batch` and of `prevailing`, pinned to the value the code before this
  WP computes.
- `noise_corners_are_the_lattice_hash` (unit): `value_noise`'s corner hashes equal the old
  per-corner `hash`.
- ENV-13's `a_frame_evaluates_to_the_same_bits_as_sample` still passes with `frame` on the
  cache.

**Settings.** None (there are no wind settings).

**Done when.** The digest test passes unchanged; the batch and one-query benches are measured before and after on the cloud container with the same method and the improvement is recorded here. The 0.12 ms hard limit is a console-baseline row: the reference runner judges it (VER-20), not the container (batch44-ruling-b.md, Addendum).

**Review.** That results are bit-identical, including for times far from the grid's (the
cache falls back to drawing); the measurements on the reference runner.

**Spec.** [time-weather.md](../../modules/world/time-weather.md) (budgets).

**Built.** In `euc_weather/src/lib.rs`, as under **Change**, plus the two tests.
Provisional on: nothing (WTHR-12's benches are in review; this changes no bench). Choices made
here:
- **Where the time went.** Callgrind on the batch bench before the change: most of a following
  query was the wind rose draw (`HashRng`, soft `sin` and `cos`) made afresh for every query,
  and the eight corner hashes of each of the two noise lookups. After it: `value_noise` 44 % of
  instructions, libm `floor` 16 %, `sample` 15 %, `flow` 14 %.
- **A cache filled by `follow`, not shared inside `sample_batch`.** `follow` already runs once
  a tick with the grid's time, so the draws are made there and every reader (one query,
  a batch, `prevailing`, ENV-13's `frame`) gets them; sampling stays pure, with no hidden
  state that changes as it is read. Four epochs cover the batch's query times and a turn into
  the next epoch; any other epoch is drawn as before.
- **Bits kept, not traded.** A cheaper noise (fewer corners or a cheaper hash) would reach the
  0.05 ms target but changes every wind sample and ENV-13's GPU evaluation with it, so it is
  not done here.
- **An inline `floor` was tried and dropped.** Libm's `floor` is a call at x86-64's baseline
  (no SSE4.1); an exact inline replacement showed no gain the container's noise could
  separate.
- **The budget is not restated.** The hard limit is met; the target is not.

Measured on the cloud container (4 cores, release, one test thread, medians of 15, three runs
each, before → after): wind one 159–163 ns → 108 ns; wind batch 0.162–0.166 ms → 0.109–0.112
ms. One run during other build activity measured 0.137 ms. These are not the reference runner's
numbers.

Quiet re-run in the done sweep (ci-logs/sweep2/wthr13-quiet-b9a77f0b.log, three serial runs, load 0.29): batch 0.1229, 0.1875 and 0.1188 ms (median of medians 0.1229 ms); the same 1,024 calls through `sample` measured 0.1816, 0.1286 and 0.1225 ms in the same runs, so the spread is the host's.

Still open:
- `bench_wind_batch` is over its 0.05 ms target and at its 0.12 ms hard limit on the container; `bench_wind_one` is over its 80 ns target. If the reference run misses the hard limit, the next step is a bit-identical batched evaluator in `sample_batch`; a cheaper noise (which changes results) only if that cannot reach it.
- Carried to VER-20 (batch44-ruling-b.md, Addendum): the reference run decides the 0.12 ms row and fills `samples` in `verify/baselines/reference/euc_weather.json`.
- Decided (delegated, Decision Maker, 2026-12-08), batch44-ruling-b.md B6: keep the 0.05 ms and 80 ns targets; no cheaper-noise WP.
- Decided (delegated, Decision Maker, 2026-12-08), batch44-ruling-b.md B6 D2: environment.md's 160 ns quote corrected.
- Filed: WTHR-14 (instruction counts and a longer sample for the wind benches).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-b.md` B6 and Addendum; record `reviews/done-sweep/WTHR-13.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; `wind_samples_keep_their_bits` at L15756), the benches in `ci-logs/sweep2/extra-b44.log` and `ci-logs/sweep2/wthr13-quiet-b9a77f0b.log`; the 0.12 ms row carried to VER-20. Every dependency is `done`.

### WTHR-14 Wind benches: instruction counts and a longer sample

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | WTHR-13 | done |

**Goal.** Filed by the WTHR-13 done ruling (`reviews/done-sweep/batch44-ruling-b.md`, Addendum).
Wind bench figures that a shared VM cannot move, and samples long enough to average over a steal
burst.

**Change.**
- `bench_wind_one` and `bench_wind_batch` also report instructions per query through
  `euc_verify_harness::bench::counted`, `count_from_here`, `stop_counting` and `record_counted`
  (VER-16). `cargo run -p xtask -- instr` then gives a container regression figure.
- Each timed sample runs 32 batches and records the time divided by 32, so one sample spans
  about 4 ms and a run about 60 ms. The unit and the meaning of the recorded figure are
  unchanged.
- Record the before and after medians, and the host header with steal (VER-15).
- No change to `euc_weather`'s library, to the budget rows, or to `verify/baselines`.

**Tests.** The bench fixtures test still checks that the work is done. The instruction count is
stable to within 1 % across two runs.

**Done when.** Both benches record instruction counts. The three-run spread of
`bench_wind_batch`'s medians on the container is recorded next to the old one (0.1188 to
0.1875 ms).

**Spec.** [time-weather.md](../../modules/world/time-weather.md) (Performance budgets).

**Built.** Only `euc_weather/tests/bench.rs` changed.
- `wind_samples` times `SAMPLE_BATCHES` (32) batches of 1,024 queries a sample after one warm-up
  and returns milliseconds a batch. `bench_wind_one` still records nanoseconds a query and
  `bench_wind_batch` milliseconds a batch. The old extra `euc_weather::wind_one_x1024` record
  is gone (no baseline named it).
- Each timed batch is one `bench::counted` unit, opened with `count_from_here` after the warm-up
  and recorded with `record_counted(…, "batch")`. A unit is a batch, not a query, so that the
  counting marker's call sits outside the 90 ns query. The report's figure divided by 1,024 is
  one query's.
- Each bench prints `bench::host_header()` before the run and a `StealMeter` report after it.
- `the_bench_fixtures_do_their_work` is unchanged and passes.
- Instructions (`cargo run -p xtask -- instr --repeat 2 --bench euc_weather:bench:bench_wind_one
  --bench euc_weather:bench:bench_wind_batch`, valgrind 3.22.0): `bench_wind_one` 1,203,798 a
  batch (about 1,176 a query), `bench_wind_batch` 1,205,856 a batch (about 1,178 a query), 480
  batches each. The spread over 2 runs is 0.000 %.
- Medians, three release runs each on the 4-core cloud container (Xeon @ 2.30 GHz, family 6
  model 173 stepping 1):

  | Bench | Before (1,024 queries a sample) | After (32 batches a sample) |
  |---|---|---|
  | `bench_wind_batch` | 0.0929, 0.0935, 0.0927 ms | 0.0943, 0.0940, 0.0936 ms |
  | `bench_wind_one` | 89.8, 90.2, 90.4 ns | 91.6, 91.6, 91.9 ns |

  `bench_wind_batch`'s three-run spread is 0.0936 to 0.0943 ms after, against WTHR-13's
  0.1188 to 0.1875 ms. Steal over the after runs was 0.0 % to 4.8 %. This container was quieter
  and faster than WTHR-13's; both medians now sit under the 0.12 ms hard limit and over the
  0.05 ms and 80 ns targets.
- Logs: `ci-logs/wthr14/` (`before-*.log`, `after-*.log` with the host headers and steal,
  `instr.log`).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-e-ruling.md` row 7: MARK; built in #957 (`a29c65710`); `ci-logs/wthr14/`; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### WTHR-15 Seasons and data-layer signals

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WTHR-08, WPART-10 | done |

**Ruling.** Filed by `reviews/wthr09-ruling.md` (Decision Maker, 2026-12-18), which split it
from the old WTHR-09. Its sections 3, 4 and 5 are the design and its "must not" list binds it.

**Goal.** Seasons blend into each other instead of stepping, and the weather tells world
partition's data layers when it is night and which season it is.

**Design.**
- **Seasons, a pure function of the clock.** `SeasonCalendar` gains `blend_days: u16` (serde
  default 14; 0 is a step; refused if longer than the shortest season). `state_at(&WorldClock)
  -> SeasonState { season, next, progress, blend }`; `blend` ramps 0 to 1 over the season's last
  `blend_days`, on the fractional day. The plugin keeps a `SeasonState` resource beside
  `CelestialState`. It drives the grid's temperature (`ClimateProfile::seasonal_temperature_c`
  lerps the two offsets) and the layer season id, **not** the Markov weights, so WTHR-03 to
  WTHR-05 results keep their bits. Foliage and snow cover read `SeasonState` later. No stored
  state: all of it derives from `game_seconds`, which the snapshot carries.
- **Night and season ids to the data layers: conditions, not `set_layer_state`** (weather cannot
  reach the partition, and a set overrides). `tick_weather` writes a `LayerContext` resource
  (inserted if absent): `hour`, `season = signals.season.index() as u8`, and the flag
  `NIGHT_FLAG = "env.night"`. It owns the `env.` flag prefix only. `NightHours { on_hour,
  off_hour }` wraps midnight; equal means no night.
- **Hysteresis.** `LayerSignals { night, season }` latches: it computes the pure values at `t`
  and `t − LAYER_DEADBAND_S` (const, 120 game s) and moves only when they agree. A forward clock
  switches two game minutes after the edge; a smaller backward correction cannot flicker; a set
  or jump switches at once; the first tick takes the pure value.
- **World-partition side.** `impl Resource for LayerContext`; `WorldPartitionPlugin` calls
  `evaluate_layers(tick, ctx)` from the world's context before `update`, without a clone, and
  does nothing without one. Weather runs at −50 and streaming at −40, so a switch lands that
  tick.
- **Authoring.** Night is `Flag("env.night")`, winter `Seasons(in_season: [false, false, false,
  true])`, combined with `All`; `replicated` in multiplayer so the server decides. Update the
  spec's "Season calendar" bullet: ids live in the layer table, not the calendar.
- **Settings.** `env.night_on_hour` and `env.night_off_hour` go live (9 of 15 live becomes 11):
  `NightHours::from_settings` and `WeatherPlugin::from_settings` read them, `install_weather`
  inserts defaults, a bad value is `BadSetting`. `blend_days` is calendar data and the deadband
  a const. No new keys.

**Change.** `euc_weather`: `clock.rs`, `climate.rs`, `grid.rs` (`dress` uses the blend), new
`layers.rs`, `plugin.rs`. `euc_world`: `impl Resource for LayerContext` and the plugin's
evaluation. The settings above; the peer edge `("euc_weather", "euc_world")` is in
`layers.ron` already (WTHR-09); both specs' Implementation status, the "Season calendar" bullet,
`progress.md`.

**API.**

```rust
pub struct SeasonState { pub season: Season, pub next: Season, pub progress: f32, pub blend: f32 } // Resource
impl SeasonCalendar { pub fn state_at(&self, clock: &WorldClock) -> SeasonState; } // + pub blend_days: u16
impl ClimateProfile { pub fn seasonal_temperature_c(&self, s: &SeasonState, hour: f32) -> f32; }
pub const NIGHT_FLAG: &str = "env.night"; pub const LAYER_DEADBAND_S: f64 = 120.0;
pub struct NightHours { pub on_hour: f32, pub off_hour: f32 } // Resource; from_settings, is_night(hour)
pub struct LayerSignals { pub night: bool, pub season: Season } // Resource; the latch
impl LayerSignals { pub fn update(&mut self, c: &WorldClock, cal: &SeasonCalendar, h: &NightHours) -> bool; }
```

**Tests.** `tests/seasons.rs`: `the_season_blend_ramps_over_the_last_days_and_is_continuous`;
`a_calendar_refuses_a_blend_longer_than_a_season`; `the_season_state_is_a_pure_function_of_the_clock`;
`the_grid_has_no_temperature_jump_at_a_season_start`. `tests/layers.rs`:
`night_switches_after_the_set_hours`; `a_clock_stepping_back_inside_the_deadband_does_not_flicker`;
`a_clock_set_switches_at_once`; `the_season_id_follows_the_calendar_in_both_hemispheres`;
`weather_writes_hour_season_and_night_and_keeps_other_flags`;
`night_hours_read_from_settings_and_refuse_bad_values`; and the **gate**
`a_layer_table_switches_night_and_season_layers_from_the_weather`: night, winter and
winter-night layers over a game year at scale 1440 switch exactly twice a day (the first tick at
or after 19:02 and 06:32) and four times a year on the start days.
`euc_world/tests/layers.rs`: `the_plugin_evaluates_layers_from_the_worlds_context` (and with no
context, no change).

**Done when.** `cargo test -p euc_weather`, `cargo test -p euc_world`, and `xtask check-server`,
`check-settings` and `ci` pass.

**Must not.** Blend Markov weights, change the snapshot layout, or change WTHR-03 to WTHR-05
result bits; change `LayerCondition` or `LayerContext`'s fields, call `set_layer_state` from
weather, or touch flags outside `env.`; add settings keys or budget rows.

**Spec.** [time-weather.md](../../modules/world/time-weather.md) (Clock, "Season calendar",
data layers); task slicing step 9.

**Built.** `euc_weather`: `SeasonCalendar::blend_days` (serde default 14, refused past the
shortest season; `SeasonCalendar::new` takes 14 or the shortest season, whichever is less) and
`state_at`, a pure function of the clock; `SeasonState` is a resource `tick_weather` and
`install_weather` keep beside `CelestialState`. `ClimateProfile::seasonal_temperature_c` lerps
the two offsets and returns `base_temperature_c` to the bit at blend 0; `WeatherGrid::dress`
uses it, while `start` and `decide` still read the stepped season. New `layers.rs`:
`NIGHT_FLAG`, `LAYER_DEADBAND_S`, `NightHours` (resource; `from_settings`, `is_night`),
`LayerSignals` (resource; `new` gives the pure value the first tick takes, `update` is the
latch), and `tick_weather` writing the world's `LayerContext` (hour, season id, `env.night`
only; inserted if absent; the flag set is touched only on a change, so a steady tick does not
allocate). `install_weather` inserts `NightHours::default()`, and `WeatherPlugin::from_settings`
reads both hours (a value that is not a number in `0..=24` is `BadSetting`).
`env.night_on_hour` and `env.night_off_hour` are live (11 of 15). `euc_world`: `impl Resource
for LayerContext`, and `WorldPartitionPlugin`'s callback calls `evaluate_layers` with the
world's context in place before `update`, doing nothing without one. Tests: the four in
`tests/seasons.rs`, the seven in `tests/layers.rs` including the gate (a game year at scale
1440 and 60 Hz, 1,314,000 ticks, about 3 s in a debug build: the night layer switches twice on
every one of the 365 days at the first tick at or after 06:32 and 19:02, the season id four
times on the start days at the first tick at or after 00:02, winter on day 355 and off on day
80, winter nights exactly the nights of winter, and a server queues a message for each
change), and `the_plugin_evaluates_layers_from_the_worlds_context` in `euc_world`. Every
existing `euc_weather` and `euc_world` test passes unchanged. Readings and deviations:
- Night and the latch compare in seconds of the day (`on_hour × 3600`), not in `f32` hours, so
  an edge lands on its game second and "the first tick at or after 19:02" is exact; `is_night`
  takes an hour as the API says and uses the same rule.
- RON writes `[bool; 4]` as a tuple: the authored winter condition is `Seasons(in_season:
  (false, false, false, true))`, not the brackets in the design above. The spec's "Season
  calendar" bullet uses the RON form.
- A grid that has not had its first `update` keeps spring at blend 0 as before, so its
  pre-update values keep their bits.
- Extra public names: `NIGHT_ON_HOUR_SETTING` and `NIGHT_OFF_HOUR_SETTING`, as the other
  settings keys are exported, and `LayerSignals::new`.

Checks run in the container: `cargo test -p euc_weather` (with and without `tools`) and
`cargo test -p euc_world`, clippy `--all-targets --all-features -D warnings` on both,
`cargo fmt --all --check`, and `xtask check-plan`, `check-settings`, `check-server`,
`check-deps`. The full `xtask ci` is the merge's to run.

Still open:
- Outside scope, noted: world partition's spec table of dependents (the time-weather row) and
  time-weather's "Interfaces" row and items 12 and 13 still say weather requests layer switches
  through `set_layer_state`; the ruling replaced that with conditions.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1126. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### WTHR-16 Shelter from data layers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | WTHR-09 | review |

**Goal.** Filed by `reviews/wthr09-ruling.md`. A data layer's `SHLT` (a destruction state: the
roof is gone) replaces the cell's mask while the layer is active, in world partition's override
order, and the mask it replaced comes back when the layer goes off.

**Read first.** `reviews/wthr09-ruling.md` (section 2 and Follow-ups); WTHR-09's `Built`;
[time-weather.md](../../modules/world/time-weather.md) ("Surface wetness, puddles and snow");
`euc_weather/src/shelter.rs`; `euc_world`'s `CellPayloadKind` layer hooks, `stream/layers.rs` and
`DataLayerTable::override_order`; `euc_nav_world`'s `NavTileKind` (the same rule for nav tiles).

**Change.** `euc_weather`: `src/shelter.rs`, `tests/shelter.rs`. Docs: Implementation status, the
Exposure bullet, `progress.md`.

**API.**

```rust
impl ShelterKind {
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16); // as the manifest gives it
    // removed: ignored_layer_payloads(), nothing is ignored any more
}
```

**Steps.**
1. The kind keeps every decoded mask of a loaded or active cell, the base one and one a layer,
   and which are active. The map shares the resident one, so nothing is copied.
2. On every activation and deactivation of a cell or a layer, the active mask with the greatest
   (layer over base, priority, layer id) becomes the cell's resident mask, whole. The map
   changes, and its revision moves, only when the winner does.
3. A layer's mask is decoded and checked like the base one; a bad one fails the layer on that
   cell, not the cell.

**Tests.** `tests/shelter.rs`: `a_layers_mask_replaces_the_base_while_it_is_active` (activation and
deactivation, one map change each, nothing left when the cell goes; in place of
`a_layer_shelter_payload_is_counted_not_applied`); `a_layer_shelters_a_cell_without_a_base_mask`;
`layers_over_one_cell_follow_the_override_order` (priority, then id, below 0 still over the base);
`the_resident_mask_depends_only_on_the_active_layers` (seeded switches against the rule, and the
same twice); `destruction_layers_stream_in_and_out_over_a_live_cell` (through `CellStreamer` with
the manifest's priorities, a bad layer mask, a cell that returns with its layer on, the same
twice); `a_lost_roof_lets_the_rain_in` (the sample and the clipmap's texel).

**Settings.** None. `env.server_precise_wetness` decides for a layer's mask as for the base one.

**Done when.** `cargo test -p euc_weather`; `cargo run -p xtask -- ci`.

**Review.** The map's revision does not move when the resident mask does not change. WTHR-09's
other tests are unchanged.

**Built (review).** As the text. Provisional on: WTHR-09 (review). Choices made here:

- **Whole masks.** A layer's mask replaces the cell's, both planes, not texel by texel: `SHLT` has
  no "no change" value, and the ruling says it replaces the base. Two layers that each break
  one building of a cell therefore do not combine; the higher one wins the whole cell, and its
  cook must hold the whole cell's mask as it is in that state (TERR-39). Combining them is WTHR-17.
- **Priorities.** The caller gives the kind the manifest's priorities before registering it, as it
  does for `NavTileKind` and the population kinds; a layer never set has priority 0.
- **Memory.** A covered mask stays decoded while its cell is active (32 KB a 128 m leaf at 1 m), so
  switching a layer off needs no read. `ShelterMap::heap_bytes` counts resident masks only.
- `ShelterKind::staged` counts masks that wait for their cell or layer, not cells.

**Still open.**
- `SHLT` is cooked by TERR-39 (review), base and layer.
- `xtask ci` was not run for this WP.

**Spec.** [time-weather.md](../../modules/world/time-weather.md) ("Surface wetness, puddles and
snow"); world partition's data layers.

### WTHR-17 Shelter layers that combine

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | WTHR-16, TERR-39 | review |

**Scope.** Filed by `reviews/p5/batch2-ruling.md` (point 2). Two layers that each break one building of a cell
should both show. Per texel, the highest active layer that differs from the base wins, else the base.
No format change. Test two broken roofs in one cell.

**Read first.** `reviews/p5/batch2-ruling.md` (point 2); WTHR-16 above; TERR-39 (a layer's mask is the whole
cell in that state); `euc_weather/src/shelter.rs` (`ShelterKind::apply`, `ShelterMap::insert_shared`).

**Change.** `euc_weather`: `src/shelter.rs`, `tests/shelter.rs`. `euc_terrain_cook`:
`tests/shelter.rs` only. Docs: Implementation status, the Exposure bullet, `progress.md`. No public
name, setting or byte of `SHLT` changes.

**Steps.**
1. With no layer active on a cell its base mask is resident, and with one that layer's is, whole,
   as in WTHR-16: the rule gives the same texels, and the mask stays shared, not copied.
2. With several, make one mask. A texel is both its bytes, exposure and capacity. Each is that of the
   highest layer (priority, then id) whose texel differs from the base's, or else the base's.
3. A cell without a base mask counts as open sky, 255 in both planes, which reads as no mask does.
4. Masks of several resolutions combine at the finest, each read at the texel under the fine one's middle.
5. The map changes, and its revision moves, only when the resident mask's bytes do.

**Tests.** `euc_weather/tests/shelter.rs`: `two_broken_roofs_in_one_cell_both_show`;
`each_texel_is_the_highest_layers_that_differs_from_the_base`;
`layers_combine_over_open_sky_without_a_base`; `masks_of_several_resolutions_combine_at_the_finest`;
`combined_masks_depend_only_on_the_active_layers` (seeded switches of overlapping layers against the
rule, texel by texel, and the revision). `euc_terrain_cook/tests/shelter.rs`:
`two_layers_that_each_break_a_roof_show_as_both_broken` (cooked masks through the kind, equal to the
cook with both gone). WTHR-16's tests are unchanged.

**Settings.** None.

**Done when.** `cargo test -p euc_weather`; `cargo test -p euc_terrain_cook --test shelter`;
`cargo run -p xtask -- ci`.

**Review.** The resident mask depends only on which layers are active, not on the order they were
switched.

**Built (review).** As the text. Provisional on: WTHR-16 and TERR-39 (review). Choices made here:

- **A texel is won whole.** The exposure and the capacity of a place come from one layer, so rubble that
  only sheds water still hides what a lower layer says of the sky there.
- **A layer that changes nothing no longer moves the revision.** WTHR-16 compared which mask it was;
  this compares bytes, so the clipmap refills nothing for it.

**Measured** (release, on the cloud container, a layer switched on over others): 0.10 to 0.19 ms for a
128² mask with 2 to 4 layers, 0.4 to 0.7 ms at 256², 6 to 12 ms at the largest side, 1,024². It is
paid on a switch, or when a cell comes with several layers on, never on a read. The combined mask is
one more mask in memory for its cell (32 KB at 1 m), counted by `ShelterMap::heap_bytes`.

**Still open.**
- Where two roofs overlap and each layer breaks one, the ground under both still reads dry with both
  gone: each layer's mask has the other roof over it, so neither differs from the base there. Only a
  layer cooked for both states says otherwise.
- `xtask ci` was not run for this WP.

**Spec.** [time-weather.md](../../modules/world/time-weather.md) ("Surface wetness, puddles and snow");
WTHR-16.

## Module rules for implementers

1. Weather state is a pure function of seed, clock and overrides; servers own it.
2. Wind sampling stays pure (no hidden state), so every reader agrees.
