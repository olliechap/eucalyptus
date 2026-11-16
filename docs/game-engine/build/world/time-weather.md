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
- **Missing:** sun and moon, weather states and fronts, wetness, snow, replication, the agent
  surface. Settings: 15 keys, `env.time_scale` live (there are no wind settings).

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
| P4 | M | WTHR-01 | todo |

**Scope.** Celestial positions from date, time and latitude against a NOAA golden table (0.1° sun,
0.5° moon), feeding environment's sky and lighting.

**Spec.** Task slicing step 2.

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
