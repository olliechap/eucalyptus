# Time and weather (`euc_weather`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Drafted by | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | 2026-10-17 |
| Reviewed by | Claude Code, for Ollie (snapshot layout) |
| Status | Draft |

| Field | Value |
|---|---|
| Group | world |
| Layer | L3 World and systems |
| Crate(s) | `euc_weather` |
| Depends on | [core/*](../core/ecs.md), [assets/*](../assets/asset-pipeline.md) (`AssetId`, `#[derive(Asset)]` profiles and presets), [world-partition](world-partition.md) |
| Used by | Direct crate edges: [environment](../rendering/environment.md), [population](../game-ai/population.md), [gameplay-framework](../gameplay/gameplay-framework.md), [narrative-cinematics](../gameplay/narrative-cinematics.md), [terrain-foliage](terrain-foliage.md)'s cook (`ShelterMask`), world-editor (studio). Via data, not crate edges (see Integration points): [vfx](../rendering/vfx.md) (via environment: `wind_volume`, `WetnessParams`), [lighting-gi](../rendering/lighting-gi.md), [terrain-foliage](terrain-foliage.md), [physics](../simulation/physics.md), [vehicles](../simulation/vehicles.md), [audio-engine](../audio/audio-engine.md), [behavior](../game-ai/behavior.md), [replication](../networking/replication.md) |
| Phase first needed | P2 (stub: S wind field), P4 (v1), v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `WindField` in `euc_weather`: a base direction and speed, a height profile that rises with height (a 1/7 power law by default), and deterministic gusts and turbulence that move with the wind. `sample` and `sample_batch` are pure functions of position, altitude and game time. `WindProfile` loads from versioned RON. `set_gust_boost` adds a gust everywhere at once on top of the field's own, so a game or script can run a gust schedule that every reader of the field feels.

`WorldClock` (WTHR-01, done): `game_seconds` since midnight of day 1 of year 0, a time scale clamped to `env.time_scale`'s range, and pause; hour, day of year (365-day years), year and season are derived. `SeasonCalendar` is a resource holding each season's start day, with northern (the default) and southern constructors; `WorldClock::season` takes it as an argument. `WeatherPlugin` installs both and advances the clock once a fixed tick, before netcode and gameplay, by the nominal tick length (`1 / tick_rate`), so a client whose kernel clock is nudged for clock sync agrees with its server about the game time of a tick. `env.time_scale` is live through `WeatherPlugin::from_settings`.

The celestial model (WTHR-02, done): `celestial(clock, settings)` gives the sun's and moon's directions (world space, Y up, north −Z), azimuth and elevation, the moon's phase and lit share, the celestial pole and the sidereal angle, for a `CelestialSettings` resource (latitude, longitude, axial tilt, clock offset from UT). The sun follows the NOAA equations and the moon a low-order series with the observer's parallax removed, all through `euc_math::det::soft`, so results are bit-identical across platforms; against the checked-in golden table the sun is within 0.005° and the moon within 0.19°. A game year is one whole orbit, so every year is the same and the solstices keep their days; `celestial_at_julian_day` is the same model on real dates. The plugin keeps a `CelestialState` resource in step with the clock. `env.latitude_deg`, `env.longitude_deg` and `env.axial_tilt_deg` are live.

Weather regions (WTHR-03, done): `WeatherGrid` is a rectangle of regions (2,048 m by default, at most 10,240) over a `ClimateProfile`. Each region runs a Markov chain over the eight `WeatherKind`s: the next kind is drawn from the climate's weights for the season and three-hour bucket over the kinds the current one leads to, it holds for a dwell in the climate's range, and a change ramps in over `env.transition_min_s` to `env.transition_max_s`. Decisions are scheduled at game times and every draw is counter-based, so the weather is the same whatever the update cadence and does not depend on where players are; this replaces the near and far update rates in "State and update flow", and `env.far_region_hz` is not read. Temperature and humidity follow the climate's curves plus the weather's offsets. `sample` blends the four nearest regions; `set_region` sets one. `ClimateProfile` is versioned RON with a built-in temperate fixture. Durations are game seconds. `env.cell_m` and the two transition settings are live.

Fronts and overrides (WTHR-04, done): the grid holds up to 32 `WeatherFront`s (a `FrontId` each, not ECS entities). A front moves by its velocity in game time, builds over ten game minutes, blends the regions under it toward its profile with a smooth falloff from centre to rim, and is dropped when its lifetime ends, when it has crossed the grid and left, or when it is off the grid and not closing in. `push_override` and `pop_override` keep a stack of `WeatherOverride`s: the highest rank covering a region replaces its state whole (sim 0, match 10, mission 20, cinematic 30; the later push of equals), and `hold` stops the region's chain underneath until the override is popped.

Wind from the weather (WTHR-05, done): a `WindField` that follows a `WeatherGrid` (the plugin does this each tick unless the field opts out) takes its prevailing wind from the climate's `WindRose`, one seeded draw per six game hours, and scales its mean speed and gusts by each region's weather, fronts and overrides included, blended between region centres. Each epoch is a steady flow with its own gust pattern and the last quarter of an epoch cross-fades to the next, so `sample(pos, altitude_m, t)` is still a pure closed form: two fields built from the same seed and clock history agree bit for bit. Gusts are the stub's travelling noise, scaled per region, not the per-region Ornstein–Uhlenbeck process in "Wind field" below, which would be hidden state. A field that follows nothing is the P2 wind unchanged. `WindField::frame(t)` gives what `sample` reads at a game time as plain data (`WindFrame`: the two flows, the turn, the keys, the boost, the regions' factors), and `sample_in(&frame, pos, altitude)` evaluates it bit for bit as `sample`; environment's GPU wind pass reads the frame (ENV-13, done).

Coarse surface wetness (WTHR-07, done): `SurfaceWetness` keeps one `SurfaceSample` (wetness, puddle, snow depth, mud, exposure) per weather region. `WetnessModel::step` is the model, pure and in millimetres of water: rain soaks the ground to saturation and then fills puddles, precipitation at or below 0.5 °C lies as snow and melts by degrees above it, and evaporation driven by dry air, sun under the cloud cover, wind and warmth takes puddles first and then the ground; mud follows slowly. The plugin integrates it each tick in game time from the grid's weather, the sun's elevation and the prevailing wind, in bounded steps. `sample_coarse` blends between region centres, and `sample` is the same. The coarse values are open sky (exposure 1); shelter is read through the exposure classes below. The model's numbers are a `WetnessModel` value a game can replace. Coarse wetness is integrated history, so unlike wind it cannot be rebuilt from a snapshot: the server sends the values (WTHR-06).

The agent surface (WTHR-08, done): `EnvSurface`, behind the crate's `tools` feature and registered by `euc_engine_mcp`, gives eleven `env_*` tools over a host's headless sessions. `env_setup` puts a clock, sky, weather grid, wind and wetness in a session's world with a `weather.tick` system, so the session's own stepping moves them; `env_time_get` and `env_time_set`, `env_weather_at` and `env_weather_set`, `env_front_spawn`, `env_override_push` and `env_override_pop`, `env_wind_sample` and `env_wetness_sample` read and change them; `env_fast_forward` steps the session until its clock reaches a game time and lands on the same state, to the bit, as stepping the same ticks by hand. The table under "Agent surface" below is the design; `env.preset` and `env.snapshot` are not built, and tool names use underscores.

Benches (WTHR-12, done): `tests/bench.rs` records `bench_celestial`, `bench_fronts`, `bench_regions`, `bench_wind_one`, `bench_wind_batch` and `bench_wetness` through `euc_verify_harness::bench` on a 16 × 16 grid with 32 fronts; they are ignored in `cargo test` and run by the perf gate. `bench_regions` times the worst tick (all 256 regions deciding at once) and `bench_wetness` the coarse surface's integration (since WTHR-09 it times the P5 tick with the clipmap; see below). `bench_snapshot` is in `euc_gameplay_net` (WTHR-06). Wind sampling (WTHR-13, done): `follow` caches the wind rose draws of the epochs around the grid's time and `value_noise` shares its per-axis hash products, with every sample bit-identical; on the cloud container a following query takes about 108 to 125 ns and a batch of 1,024 about 0.11 to 0.12 ms quiet, over the targets below; the hard limits are judged on the reference runner (VER-20). **Done (WTHR-14).** `bench_wind_one` and `bench_wind_batch` time 32 batches a sample (about 3 ms; the recorded figure is still one query's or one batch's), print the host header and the steal over the run, and count each timed batch for `cargo run -p xtask -- instr` (`--bench euc_weather:bench:bench_wind_one`, `--bench euc_weather:bench:bench_wind_batch`): about 1.2 million instructions a batch of 1,024 queries, about 1,175 a query, the same in two runs.

Shelter mask and wetness clipmap (WTHR-09, done; reviews/wthr09-ruling.md): each weather region also keeps its surface at exposure 0, 0.25, 0.5 and 0.75 (`EXPOSURE_CLASSES`; the coarse value is exposure 1), stepped round-robin a slice of regions a tick at `env.wetness_hz` under the coarse rules, the same on server and client. `ShelterMap`, a resource the `"shelter"` cell payload kind (`ShelterKind`) fills as leaf cells activate and empties as they go, holds each cell's cooked `ShelterMask` (`SHLT` v1: exposure and puddle capacity planes) with 4 m and 16 m means; `exposure_at` and `capacity_at` read it. `SurfaceWetness::sample_sheltered` interpolates the classes around a spot's exposure, blends the regions as `sample_coarse` does and scales the puddle by the capacity: with no mask resident it is `sample_coarse`, and so it is to the bit under open sky. A roof (exposure 0) gets no rain or snow and dries as in shade. `sample` is still the coarse value. `WetnessClipmap` is a client render cache: three toroidal levels of 256² texels at 1, 4 and 16 m (about 786 KB, four bytes a texel), moved by whole texels once the centre is more than 1/8 of a level away, filled from `sample_sheltered`, the exposed bands at once and then 26 rows a tick at 2 Hz, with a revision per level for upload; servers never make one and gameplay never reads it. A dedicated server loads masks only with `env.server_precise_wetness`. A mask in a data layer (a destruction state) replaces the cell's whole mask while the layer is active and gives it back when the layer goes off. While several layers are active they combine: each texel is that of the highest layer (the greater priority, then the greater id) that differs from the base mask there, or else the base's, so two layers that each break one building of a cell both show, whatever order they were switched in (WTHR-16 and WTHR-17, review; the caller gives `ShelterKind` the manifest's priorities with `set_layer_priority`). `env.wetness_hz` and `env.server_precise_wetness` are live. The terrain cook writes the masks (TERR-39, review: `euc_terrain_cook::TerrainCooker::with_shelter`); the world cook command does not call it yet, so a game's own cook does. `bench_wetness` now times the P5 tick (coarse step, one class slice, 26 rows, masks resident): about 0.2 ms on the cloud container, over the 0.15 ms target and under the 0.30 ms hard limit. `active_shelter` is that rule as a function; terrain's cook checks by it that layers' masks add up (TERR-43, review).

Seasons and data-layer signals (WTHR-15, done; reviews/wthr09-ruling.md sections 3 to 5): `SeasonCalendar` has `blend_days` (serde default 14; 0 steps; a calendar whose blend is longer than its shortest season is refused), and `SeasonCalendar::state_at(&WorldClock)` gives a `SeasonState` (season, next, progress and blend, on the fractional day), a pure function of `game_seconds`, so the snapshot's clock rebuilds it. The blend ramps from 0 to 1 over a season's last `blend_days` and is 0 again at the next season's start. The plugin keeps a `SeasonState` resource beside `CelestialState`. It drives the grid's temperature (`ClimateProfile::seasonal_temperature_c` lerps the two seasons' offsets, so there is no step at a season's start; at blend 0 it is `base_temperature_c` to the bit) and the data layers' season id; the Markov weights still read the stepped season, so WTHR-03 to WTHR-05 results keep their bits. Weather does not switch layers: `tick_weather` writes the world's `euc_world::LayerContext` (inserted if absent) with the hour, the season id (0 spring to 3 winter) and the flag `NIGHT_FLAG` (`"env.night"`), touching no other flag, and world partition's plugin evaluates the layers' conditions against it before streaming in the same tick. The night flag and the season id go through a latch, `LayerSignals`, which moves only when the pure values at the clock's time and `LAYER_DEADBAND_S` (120 game seconds) earlier agree: a running clock switches two game minutes after an edge, a backward correction smaller than that cannot flicker, a set or a jump switches at once, and the first tick takes the pure value. `NightHours` (19:00 to 06:30 by default, wrapping midnight; equal hours are no night) comes from `env.night_on_hour` and `env.night_off_hour`, which are live (11 of 15 settings). Foliage and snow cover do not read `SeasonState` yet.

**Built (script API, SCRIPT-22, done).** `register_script_api` adds weather's script API to a `TypeRegistry`: `euc_weather::wind::velocity`, `speed` and `gust` (the wind at a position and altitude, read from the world's `WindField` at its `WorldClock` time, calm without a field, the same bits as the `world.wind` graph node) and `euc_weather::time::seconds` (`Stable` since 0.1), `hour`, `day_of_year` and `year`, all pure, with the world as host context; `WorldClock` (resource) and `Season` are script types. A function that needs a missing resource fails with `EnvError::MissingResource`.

**Built (the server's weather on every client, WTHR-06, review).** `WeatherGrid` gives and takes a region's `RegionChain`, its `FrontState`s and its override stack, says what something other than time changed (`take_touched`, `authored_revision`), and can be led by another grid (`set_led`): it then draws no first weather and drops no front by itself. `NetWeatherPlugin` in `euc_gameplay_net` carries it: see "Networking and determinism". A late joiner's regions equal the server's bit for bit in kind, count and next decision, and stay so without further messages; its ground is within 0.02 of the server's. `env.snapshot_hz` is live. The agent tool `env.snapshot` stays unbuilt. Ruling: [next2-ruling.md](../../../../reviews/next2-ruling.md).

**Still to do.** Foliage and snow cover from `SeasonState`, lightning strikes, the competitive lock, presets as assets, and the other settings. There are no wind settings yet.

## Purpose and scope

Time and weather is the simulation of the world's environment state: what time and date it is,
where the sun, moon and stars are, what the weather is doing in each region, how the wind blows
at any point, and how wet, snowy or muddy surfaces have become. It is pure simulation and data;
it draws nothing. Rendering, audio, physics, AI, population and gameplay read its outputs, and
the server sends a little of it so every client in a 150-participant session sees the same
storm at the same moment.

**In scope**

- World clock: time of day, date, time scale, pausing, skipping, scripted overrides; mapping between simulation ticks and in-game time.
- Celestial model: sun and moon direction, moon phase, star field rotation for a configurable latitude/longitude.
- Weather: per-region weather state machine (clear, cloudy, overcast, rain, storm, fog, snow, sandstorm...), regional weather fronts moving across the world, transitions with durations.
- Wind field: global prevailing wind plus local gusts, terrain channelling and turbulence, sampled by position and time. This module owns wind from P2, where a stub `WindField` gives the P2 course wind that picks up with height.
- Surface state fields: wetness, puddle level, snow depth, mud, dust; accumulation and drying over time and by sun/wind exposure, with sheltered areas staying dry.
- Seasons: season progression driving data layers (foliage colour, snow cover) and weather probabilities.
- Networked environment state: authoritative on server, compact snapshots, deterministic client evolution between snapshots.
- Authoring: climate profiles per region and weather presets for missions and match phases.

**Out of scope (owned elsewhere)**

- Sky, atmosphere, clouds, fog, rain/snow particles, water and wet-surface shading: [environment](../rendering/environment.md) (consumes our state).
- Sun and moon lights, GI response to time of day: [lighting-gi](../rendering/lighting-gi.md) (via environment's sky settings).
- Weather audio (rain beds, thunder, wind howl): [audio-engine](../audio/audio-engine.md).
- Foliage wind animation on the GPU: [terrain-foliage](terrain-foliage.md) shaders reading the wind texture environment rendering uploads.
- Physical friction models: [physics](../simulation/physics.md) and [vehicles](../simulation/vehicles.md); we provide wetness and snow values only.
- Data-layer streaming: [world-partition](world-partition.md); we request time-of-day and seasonal layer switches.

## What to build

1. **`WorldClock` resource**: in-game time as `f64` seconds since an epoch plus a calendar (day of year, year); time scale (default 1 real second = 2 game minutes in single-player, 1:1 or frozen in competitive); pause, set, skip, and scripted holds.
2. **Tick mapping**: clock advances only in the fixed `Tick` schedule by `tick_dt × time_scale`, so time is deterministic and replayable; never reads wall-clock time.
3. **Celestial model**: solar position from a simplified NOAA solar position algorithm (≤ 0.1° error), lunar position and phase from a low-order series, sidereal rotation for stars; configurable latitude, longitude and axial tilt per world.
4. **Climate profiles**: `ClimateProfile` assets per region (Mediterranean coast, desert, alpine...) with seasonal weather-type probabilities, temperature and humidity curves, typical front frequencies and wind roses.
5. **Weather regions**: a coarse grid of weather cells (default 2 km) over the world, each with a `WeatherState` (type, intensity 0–1, cloud cover, precipitation rate, fog density, temperature, humidity, lightning rate).
6. **Weather fronts**: `WeatherFront` entities (warm, cold, storm cell, fog bank, sandstorm) with position, velocity, radius and profile; they move with the prevailing wind and overwrite region states inside their footprint with smooth falloff.
7. **Weather state machine**: per region, a Markov chain over weather types driven by the climate profile and season, with minimum durations and transition times (default 3–10 min), plus forced transitions from scripts, missions or match phases.
8. **Wind field**: prevailing wind (direction and speed from climate + fronts) plus a gust model (Ornstein–Uhlenbeck noise per region), terrain channelling from a cooked coarse terrain-flow field, and a curl-noise turbulence term; `WindField::sample(pos, altitude_m, t)` and batched sampling. Ground callers pass `0.0`.
9. **Local wind sources**: helicopter downwash, explosions, vehicle wakes as short-lived analytic sources added to samples within their radius.
10. **Surface wetness fields**: `SurfaceWetness` 2D fields (wetness, puddle level, snow depth, mud) on a camera-centred clipmap (3 levels: 1 m over 256 m, 4 m over 1 km, 16 m over 4 km) plus coarse global values per weather region; accumulation from precipitation, drying from sun, wind and temperature.
11. **Shelter mask**: a cooked per-cell "sky exposure" (height map of overhead occluders, 1 m) so areas under bridges, roofs and trees stay dry and snow-free.
12. **Seasons**: season progress from the calendar; drives seasonal data layer requests and modifies climate probabilities and foliage parameters exposed to rendering.
13. **Time-of-day data layers**: requests world-partition `DataLayer` switches (night lights, street lamp states, shop shutters) at configured clock times with hysteresis.
14. **The server's weather on every client**: the clock, each region's chain, the fronts, the overrides and the ground's wetness, sent when something other than time changed them and in turn at 1 Hz; clients go on from them by themselves (see "Networking and determinism").
15. **Presets and overrides**: `WeatherPreset` assets for missions and match phases (e.g. a dust storm in one mission); a priority stack of overrides (cinematic > mission > match rules > climate simulation).
16. **Derived gameplay values**: visibility distance (fog/rain), audibility modifier, temperature, lightning strikes (as events), for AI perception and gameplay rules.
17. **Diagnostics and debug views**: weather region map, fronts, wind vectors, wetness clipmap visualisation, clock timeline.
18. **Agent surface**: get/set time, scale, weather per region, spawn fronts, sample wind and wetness, fast-forward simulation in headless runs.

## How it works

### State and update flow

```mermaid
flowchart LR
    CP[ClimateProfile + season] --> MC[Region Markov chains]
    FR[WeatherFront entities<br/>move with prevailing wind] --> RS[Region WeatherState grid<br/>2 km cells]
    MC --> RS
    OV[Override stack<br/>cinematic > mission > match > sim] --> RS
    CL[WorldClock<br/>fixed tick] --> CE[Celestial model]
    CL --> MC
    RS --> WF[WindField<br/>prevailing + gusts + channelling]
    RS --> SW[SurfaceWetness clipmap<br/>accumulate / dry]
    SH[Shelter mask payload] --> SW
    CL --> SNAP[NetWeatherPlugin<br/>on change + in turn at 1 Hz]
    RS --> SNAP
    WF --> OUT[Consumers: env rendering (vfx via env), audio,<br/>physics, AI, gameplay]
    SW --> OUT
    CE --> OUT
```

Update rates (all in fixed `Tick`, amortised with round-robin slices):

| Part | Rate | Cost driver |
|---|---|---|
| `WorldClock`, celestial | every tick | trivial |
| Fronts movement | every tick | ≤ 32 fronts |
| Region states and Markov transitions | 1 Hz (sliced over ticks) | regions near players at full rate; far regions 0.1 Hz |
| Wind globals and gust noise | every tick | per region O-U update |
| Wetness clipmap | 2 Hz, one clipmap level per tick slice | ~200k texels total |
| Snapshot (server) | 1 Hz + immediately on override or front spawn | — |

### Clock

`WorldClock` holds `game_seconds: f64` (since the world epoch) and `time_scale`. Each tick:
`game_seconds += tick_dt × time_scale` where `tick_dt` is the nominal tick length, `1 / TickClock::tick_rate()` (not `TickClock::tick_dt()`, which carries the clock-sync nudge). Calendar
values (hour, day of year) are derived, never stored, so there is one source of truth. In
deterministic and networked modes the server is authoritative; clients run the same integration
from the last `NetWeatherClock`, and are brought in where they are off ("Networking and determinism").

### Celestial model

Sun direction uses a simplified NOAA solar position algorithm (declination, equation of time,
hour angle from longitude) giving azimuth and elevation within 0.1° of the reference; the moon
uses a truncated series (≈ 0.5° accuracy, enough for visuals) and a phase angle. Results are
published as directions in world space (Y-up) plus illuminance hints (sun elevation-driven
extinction is the environment renderer's job). Latitude/longitude and axial tilt are world
settings so a fictional world can have a desired day length and sun path.

### Weather regions, chains and fronts

The world is covered by a weather grid of 2,048 m cells (aligned with world-partition L4 cells).
Each region runs a Markov chain over weather types: transition probabilities come from its
`ClimateProfile` for the current season and hour, with minimum dwell times so weather does not
flicker. Transitions are not instant: intensity, cloud cover and precipitation ramp over a
transition time (3–10 min).

**Fronts** are what make weather feel continuous across a large map: a storm cell is an entity
with position, velocity (prevailing wind at 700 hPa-equivalent, i.e. the global wind × 1.5),
radius (2–15 km) and a radial profile. Inside its footprint, region states blend toward the
front's profile by distance; leading edges carry gust spikes and temperature drops. Fronts spawn
from climate statistics or scripts and despawn when they leave the world or decay.

The effective `WeatherState` at any point is a bilinear blend of the four nearest region states
after fronts and overrides are applied, so there are no seams at region borders.

### Wind field

`WindField::sample(pos, altitude_m, t)` returns a velocity vector (m/s). Ground callers pass `altitude_m = 0.0`. The sample is composed of:

1. **Prevailing**: per-region mean direction and speed (from climate profile and fronts), blended bilinearly.
2. **Gusts**: an Ornstein–Uhlenbeck process per region (mean reversion 5–20 s, variance by
   weather type), plus a travelling gust pattern (2D noise advected with the prevailing wind) so
   gusts visibly sweep across fields.
3. **Channelling**: a cooked coarse terrain-flow field (64 m) that bends and accelerates wind along
   valleys and around ridges (potential-flow approximation precomputed at cook).
4. **Turbulence**: curl noise at 10–50 m scale with amplitude by height above ground and weather.
5. **Local sources**: analytic downwash, blast and wake sources registered for a few seconds.

The sample is a pure function of `(pos, altitude_m, t, region state, seeds, local sources)`, so clients and
server compute identical wind without sending it, and rendering can evaluate the same function on
the GPU (environment rendering uploads a 3D wind texture around the camera; we provide the
parameters and a reference CPU implementation for golden tests).

### Surface wetness, puddles and snow

`SurfaceWetness` is a set of 2D fields on a camera-centred clipmap plus coarse per-region values:

- **Accumulation**: `wetness += precip_rate × exposure × dt / saturation_mm`; puddle level grows
  once wetness saturates, gated by a cooked puddle-capacity map from terrain curvature and road
  camber (terrain provides it in the shelter payload).
- **Drying**: rate by sun elevation, wind speed, temperature and humidity (simplified Penman-style
  evaporation), slower in shade.
- **Snow**: accumulates when temperature < 0.5 °C, melts above, with a depth cap per layer
  (`accepts_snow` from terrain layers).
- **Exposure**: the shelter mask (top-down occluder height per 1 m cell) gives `exposure = 0` under
  roofs, bridges and dense tree canopies; partial for sparse canopies. A data layer's mask (a
  destruction state) replaces the cell's while the layer is active. Several active layers combine:
  per texel, the highest in world partition's override order that differs from the base wins.
  Where two layers each take away one of two roofs over the same spot, each layer's mask still has
  the other roof, so with both active the spot reads as roofed. A layer cooked for the state with
  both gone is the way to have that spot open.

Fields are recentred when the camera moves more than 1/8 of a level's extent (texel-aligned shifts,
no resampling), and `OriginShift` is irrelevant because the clipmap is anchored in `WorldPos`.
Servers keep only the coarse per-region values (enough for gameplay grip and AI), unless a mode
needs precise puddles.

### Networking and determinism

- The server owns the clock, the regions' chains, the fronts and the overrides
  (`NetWeatherPlugin` in `euc_gameplay_net`, WTHR-06; the wire form was changed by
  [the ruling of 2026-12-28](../../../../reviews/next2-ruling.md)). A region goes as its chain, from
  which a client's grid takes the same decisions as the server's, so nothing about it has to be sent
  until something other than time changes it. Then it is sent at once.
- `env.snapshot_hz` times a second the server also sends the clock and the next eight regions (more
  where the world is large and its clock fast). That carries wetness and mends any difference. A
  quiet second is about 190 bytes for 256 regions.
- A client's clock is set when it joins and when it is over 5 real seconds off. Up to a quarter of a
  second is left alone, and what is between is brought in over 2 s, never backwards. When the server's
  time slows, a client that was a moment off is suddenly far off in the new scale, and its clock may
  be set back a little. Regions are not blended: the chains agree. They and the ground stay as they
  are when a clock is set by less than `REWIND_TOLERANCE_S`.
- The end of a hold touches every region that it covered. The regions and the authored part carry
  the authored part's revision, so that a client can take them in either order.
- A client takes at most 1,024 regions a tick. A bigger grid is `Waiting` for some ticks after a join
  or a set clock.
- A client's grid is clear until the server's weather is there, and where the server has none.
- Both ends need the same grid. A fingerprint of its layout, seed, climate and calendar goes along, and a
  client whose grid differs follows the clock only (`WeatherSync::OtherGrid`).
- Wind is not sent: it is a deterministic function of the clock and the grid. Wetness is sent, since
  it is the weather's history.
- Lightning strikes will be events of their own, so thunder and flashes align (not built).
- Competitive modes can lock weather to a preset per match phase and cap visibility effects so
  no client setting gives an advantage (fog density is gameplay state, not a quality setting).

### Threading and memory

- All updates are small `Normal`-priority systems in `Tick`; the wetness clipmap update is a parallel-for
  over rows via kernel `Scope`.
- Memory: region grid (≈ 10k regions × 64 B), clipmap (≈ 1 MB), fronts; total ≤ 8 MB under an `environment` child tag of `MemTag::World` (`MemTag::register`), so it is measured apart from world-partition.

## Public API sketch

Signatures only. Names here are the ones other crates import. `WorldPos` and `Vec3` come from [math](../core/math.md). `CellId` comes from [world-partition](world-partition.md). `AssetId` comes from [asset-database](../assets/asset-database.md).

```rust
// ---------- Clock ----------
/// In-game time. `game_seconds` is the only stored clock; calendar fields are derived.
/// Advances in `Tick` by `tick_dt * time_scale`. Never reads wall time.
#[derive(Resource, Clone, Copy, Debug, Reflect)]
pub struct WorldClock {
    pub game_seconds: f64,
    pub time_scale: f64,
    pub paused: bool,
}

impl WorldClock {
    pub fn advance(&mut self, tick_dt: f64);
    pub fn hour(&self) -> f32;             // [0, 24)
    pub fn day_of_year(&self) -> u16;      // 1..=365, no leap handling in v1
    pub fn season(&self) -> Season;        // from day_of_year and the world's season calendar
    /// Authoritative set. Networked modes accept this only on the server.
    pub fn set_seconds(&mut self, game_seconds: f64);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum Season { Spring, Summer, Autumn, Winter }

// ---------- Weather ----------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub struct RegionId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
pub struct WeatherState {
    pub kind: WeatherKind,
    pub intensity: f32,             // 0..=1
    pub cloud_cover: f32,           // 0..=1
    pub precip_mm_per_h: f32,
    pub fog_density: f32,           // gameplay visibility; not a graphics quality setting
    pub temperature_c: f32,
    pub humidity: f32,              // 0..=1
    pub lightning_per_min: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum WeatherKind { Clear, Cloudy, Overcast, Rain, Storm, Fog, Snow, Sandstorm }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum FrontKind { Warm, Cold, StormCell, FogBank, Sandstorm }

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct OverrideId(pub u32);

#[derive(Component, Clone, Debug, Reflect)]
pub struct WeatherFront {
    pub kind: FrontKind,            // Warm, Cold, StormCell, FogBank, Sandstorm
    pub centre: WorldPos,
    pub velocity_m_s: Vec3,
    pub radius_m: f32,              // 2_000..=15_000
    pub profile: WeatherState,
    pub age_s: f32,
}

#[derive(Resource)]
pub struct WeatherGrid { /* 2 km regions, override stack, Markov state */ }

impl WeatherGrid {
    pub fn region_at(&self, pos: WorldPos) -> RegionId;
    /// Bilinear blend of the four nearest regions after fronts and overrides.
    pub fn sample(&self, pos: WorldPos) -> WeatherState;
    pub fn set_region(&mut self, id: RegionId, state: WeatherState); // server or editor
    pub fn push_override(&mut self, over: WeatherOverride) -> OverrideId;
    pub fn pop_override(&mut self, id: OverrideId);
}

/// Higher `rank` wins. Built-in ranks: Sim = 0, Match = 10, Mission = 20, Cinematic = 30.
#[derive(Clone, Debug, Reflect)]
pub struct WeatherOverride {
    pub rank: i16,
    pub region: Option<RegionId>,   // None = whole world
    pub state: WeatherState,
    pub hold: bool,                 // if true, Markov does not run underneath
}

// ---------- Wind ----------
#[derive(Clone, Copy, Debug, Reflect)]
pub struct WindSample {
    pub velocity_m_s: Vec3,
    pub gust: f32,
    pub turbulence: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct WindQuery { pub pos: WorldPos, pub altitude_m: f32, pub t_game_s: f64 }

#[derive(Resource)]
pub struct WindField { /* region means, O-U state, channelling texture id, local sources */ }

impl WindField {
    /// `altitude_m` is metres above the terrain surface. Ground callers pass `0.0`.
    /// Clouds pass cloud-base altitude. `t_game_s` is `WorldClock::game_seconds`.
    /// Pure: same inputs and seeds produce the same vector on client and server.
    pub fn sample(&self, pos: WorldPos, altitude_m: f32, t_game_s: f64) -> WindSample;
    pub fn sample_batch(&self, queries: &[WindQuery], out: &mut [WindSample]);
    /// Helicopter downwash, blasts, wakes. Ignored outside `radius_m`. Lives `duration_s`.
    pub fn add_source(&mut self, source: LocalWindSource) -> SourceId;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct SourceId(pub u32);

#[derive(Clone, Copy, Debug, Reflect)]
pub struct LocalWindSource {
    pub pos: WorldPos,
    pub radius_m: f32,
    pub velocity_m_s: Vec3,
    pub duration_s: f32,
}

// ---------- Surfaces ----------
#[derive(Clone, Copy, Debug, Default, Reflect)]
pub struct SurfaceSample {
    pub wetness: f32,       // 0..=1
    pub puddle: f32,        // 0..=1 of local capacity
    pub snow_m: f32,
    pub mud: f32,
    pub exposure: f32,      // 0 under a roof, 1 open sky
}

#[derive(Resource)]
pub struct SurfaceWetness { /* clipmap + coarse region values */ }

impl SurfaceWetness {
    pub fn sample(&self, pos: WorldPos) -> SurfaceSample;
    /// Server and gameplay. No clipmap required.
    pub fn sample_coarse(&self, pos: WorldPos) -> SurfaceSample;
}

/// Cooked per cell. Registered through world-partition `CellPayloadKind`.
#[derive(Reflect)]
pub struct ShelterMask {
    pub cell: CellId,
    pub resolution_m: f32,          // 1.0
    pub side: u16,                  // texels per edge
    pub exposure: Vec<u8>,          // 0..=255
    pub puddle_capacity: Vec<u8>,
}

// ---------- One grid led by another, and events ----------
/// All that another grid needs to go on with a region as this one will (WTHR-06). The components
/// that carry it are `euc_gameplay_net`'s: `NetWeatherClock`, `NetWeatherAuthored`,
/// `NetWeatherRegions`.
pub struct RegionChain {
    pub from: WeatherLook, pub to: WeatherLook,
    pub ramp_start_s: f64, pub ramp_len_s: f32,
    pub next_decision_s: f64, pub decisions: u64,
}

pub struct FrontState { pub id: FrontId, pub front: WeatherFront, pub entered: bool }

#[derive(Event, Clone, Copy, Debug, Reflect)]
pub struct LightningStrike { pub pos: WorldPos, pub tick: u64, pub energy: f32 }

// ---------- Assets and plugin ----------
/// 24 samples, index = hour of `WorldClock`. Population profiles use the same type.
#[derive(Clone, Debug, Reflect)]
pub struct Curve24h { pub samples: [f32; 24] }

#[derive(Clone, Debug, Reflect)]
pub struct WindRose { pub speed_m_s: [f32; 8], pub weight: [f32; 8] }

/// Weights per season, then per 3-hour bucket, then per `WeatherKind` (8).
#[derive(Clone, Debug, Reflect)]
pub struct SeasonTable { pub weights: [f32; 4 * 8 * 8] }

#[derive(Asset, Reflect)]
pub struct ClimateProfile {
    pub name: String,
    pub latitude_deg: f32,
    pub longitude_deg: f32,
    pub probabilities: SeasonTable,     // weather kind weights per season and hour bucket
    pub temperature_c: Curve24h,
    pub wind_rose: WindRose,
}

#[derive(Asset, Reflect)]
pub struct WeatherPreset { pub name: String, pub state: WeatherState, pub lock_visibility: bool }

pub struct WeatherPlugin;
impl EnginePlugin for WeatherPlugin { /* resources, Tick systems, cvars, agent surface */ }

#[derive(thiserror::Error, Debug)]
pub enum EnvError {
    #[error("snapshot version {0} is not supported")]
    BadVersion(u16),
    #[error("climate asset {0} failed: {1}")]
    Asset(AssetId, String),
}
```

`Curve24h` and `WindRose` are plain reflected tables (24 hourly samples, 8 compass bins). They are not a second curve library; gameplay curves that need splines use [math](../core/math.md) `Spline`.

## Data formats and schemas

- **Climate profile** (`.mclimate`, RON): the `ClimateProfile` asset. One per authored region set. Schema comes from `euc_reflect`.
- **Weather preset** (`.mwx`, RON): `WeatherPreset`. Missions and match phases reference it by `AssetId`.
- **Season calendar** (world settings, RON): the four seasons' start days and `blend_days` (default 14), the days at the end of a season that blend into the next. Data-layer ids are not in the calendar: they live in world partition's layer table, whose conditions read the `LayerContext` the weather writes (night is `Flag("env.night")`, winter `Seasons(in_season: (false, false, false, true))`, a winter night both under `All`; `replicated` in multiplayer so the server decides). The night hours are the settings `env.night_on_hour` and `env.night_off_hour`, default 19:00 on and 06:30 off; the flag follows two game minutes after each (WTHR-15).
- **`ShelterMask` cooked blob**: per leaf cell, little-endian: magic `SHLT`, `u16` version (1), `f32 resolution_m`, `u64` cell (`CellId` bits), `u16 side`, then two `u8` planes of `side²`, z-major: exposure (0 roof, 255 sky) and puddle capacity (255 the model's capacity, 0 sheds water), at 1 m. The cell and side let a blob check itself; level-0 cells only, `side × resolution_m` is the leaf's edge and `side` is at most 1,024. A byte-literal test locks it (WTHR-09). Authored by the terrain cook (TERR-39); loaded as the `"shelter"` cell payload. See the interface request.
- **Channelling field**: cooked `u8` flow direction and speed at 64 m, magic `WCHN`, one per world. Sampled bilinearly inside `WindField`.
- **The wire form** (`euc_gameplay_net`'s `weather.rs`; replication's schema hash is its version). Numbers that a chain depends on go as their raw 64 or 32 bits. `NetWeatherClock` (`snapshot` stream): game seconds, scale, pause. `NetWeatherAuthored` (`event`): the grid's fingerprint, the game time, up to 32 fronts (about 33 B each; a front's profile goes only when it is not its kind's own) and up to 16 overrides, the lowest ranks staying behind. `NetWeatherRegions` (`event`): the first region's id and up to eight chains, each with its ground (four bytes of shares and a `u16` of millimetres of snow) and the game time the ground was so. A look that is exactly what its kind and intensity give goes as those two, and a chain whose ramp is over goes without it. Both carry the authored part's revision. A message with 32 fronts is about 1.1 KB. The most there can be is 2.6 KB: 32 fronts that each have a profile of their own, with 16 overrides, sent only when one of them comes or goes.
- **`LightningStrike`**: an unreliable replicated event, not part of the components above, so the flash and the thunder post land on the same tick.
- **No client-authored weather.** A client cvar cannot change `fog_density`. Competitive sessions set `env.competitive_lock`.

**CVars** (prefix `env.`)

| CVar | Default | Notes |
|---|---|---|
| `env.time_scale` | 120 in single-player (1 real second = 2 game minutes); 0 or 1 in competitive | 0 freezes the clock; 1 runs it 1:1 |
| `env.cell_m` | 2048 | Weather region edge (one world-partition L4 cell) |
| `env.snapshot_hz` | 1 | Server. What is changed by hand goes at once |
| `env.wetness_hz` | 2 | Clipmap. Coarse region wetness always runs at the region rate |
| `env.far_region_hz` | 0.1 | Regions with no player inside 4 km |
| `env.competitive_lock` | true in competitive sessions | Ignores client weather cheats and graphics "extra fog" |
| `env.latitude_deg` / `env.longitude_deg` | from the climate profile | World override for a fictional sun path |
| `env.debug_draw` | false | Region borders, fronts, wind arrows, wetness. Dev only |

## Integration points

| Module | Time-weather consumes | Time-weather provides |
|---|---|---|
| [ecs](../core/ecs.md) | `World`, `Resource`, `Events`, `Commands` | `WorldClock`, `WeatherGrid`, `WindField`, `SurfaceWetness`, `WeatherFront`, `LightningStrike` |
| [runtime-kernel](../core/runtime-kernel.md) | `TickClock` (`tick_rate` only), `JobSystem` / `Scope` for clipmap rows | — |
| [math](../core/math.md) | `WorldPos`, `Vec3`, `Rng` (seeded), noise | — |
| [reflection](../core/reflection.md) | `Reflect`, `CVar`, `SchemaExport` | Schemas for climate and preset |
| [memory](../core/memory.md) | `MemTag::register` for a child tag of `MemTag::World` | — |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `BudgetMonitor`, `DebugDraw` | `euc.env.*` spans and the debug channels |
| [world-partition](world-partition.md) | `CellId`, `set_layer_state`, `CellPayloadKind`, `OriginShift` (no field rebuild; clipmap is in `WorldPos`) | Requests for `TimeOfDay` and `Seasonal` layers |
| [replication](../networking/replication.md) | Components of a global class, in `euc_gameplay_net` (no crate edge) | The clock, chains, fronts, overrides and wetness; later `LightningStrike`. Always relevant |
| [environment](../rendering/environment.md) | — | `WorldClock`, `WeatherState`, `WeatherFront`, `WindField::sample` with altitude, `SurfaceWetness`, `ShelterMask` puddle-capacity plane (`SHLT` payload) |
| [population](../game-ai/population.md) | — | `WorldClock`, `WeatherState`, `Curve24h` (the hourly table their profiles already name) |
| [gameplay-framework](../gameplay/gameplay-framework.md) | — | `WindField::sample` for ballistics |
| [vfx](../rendering/vfx.md) | — (no crate edge: vfx reads weather via environment) | Wind and rain/snow rates for weather particles, as data via environment (`wind_volume`, `WetnessParams`) |
| [audio-engine](../audio/audio-engine.md) | — | `WeatherState`, `WindField` for beds and gusts |
| [terrain-foliage](terrain-foliage.md) | Shelter and puddle bytes, via the payload; `euc_terrain_cook` depends on us for the type (TERR-39), never the reverse | Wind parameters the environment renderer uploads; we do not talk to foliage shaders |
| world-editor (studio) | — | Preview `set_seconds` / `push_override` (editor rank = Cinematic) |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `env.*` commands |

Physics, vehicles, lighting, behaviour and vfx do not get a crate edge (vfx reads weather via environment). They read values someone else sampled (a wind vector, a wetness float, a visibility distance on `WeatherState.fog_density`). That keeps L2 physics off this L3 crate, which [physics](../simulation/physics.md) already requires.

**Interface requests**

- **From [environment](../rendering/environment.md)**: accepted. `WorldClock::game_seconds` is `f64`. `WindField::sample` takes `altitude_m`. Ground samples pass `0.0`.
- **To [terrain-foliage](terrain-foliage.md)**: cook `ShelterMask` (1 m exposure and puddle capacity) into the cell. The type is owned here. Terrain takes no runtime dependency: the cook alone has a crate edge, `euc_terrain_cook` to `euc_weather`, and writes the blob through `ShelterMask::encode` (TERR-39, review; reviews/p5/batch2-ruling.md point 8). `euc_terrain` and `euc_weather` have none to each other.
- **To [world-partition](world-partition.md)**: `set_layer_state` is already in their API and their table says we call it. No change. We register one `CellPayloadKind` for `ShelterMask`.
- **To [replication](../networking/replication.md)**: the weather is three components of one global class (WTHR-06); strikes will be events.

## Performance budgets

Console-baseline reference (README §2.1). This system sits inside the simulation critical path (≤ 5 ms at 60 fps, ≤ 3 ms competitive). It must stay a rounding error next to physics and AI. Server rows sit inside the P6/P7 tick ceilings (≤ 12 ms at 150 participants / 60 Hz, ≤ 6 ms at 128 Hz).

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Clock + celestial, one tick | ≤ 2 µs | 5 µs | `bench_celestial` |
| Sun direction vs the NOAA reference table | ≤ 0.05° | 0.1° | `test_solar_table` |
| Moon direction vs the truncated series | ≤ 0.5° | 1.0° | `test_lunar_table` |
| 32 fronts, movement | ≤ 10 µs | 30 µs | `bench_fronts` |
| Region update, 256 near regions, worst tick (every region deciding in one update) | ≤ 0.05 ms / tick | 0.15 ms | `bench_regions` |
| `WindField::sample` one query | ≤ 80 ns | 200 ns | `bench_wind_one` |
| `sample_batch`, 1,024 queries | ≤ 0.05 ms | 0.12 ms | `bench_wind_batch` |
| Wetness, work done in one tick (P5 clipmap) | ≤ 0.15 ms | 0.30 ms | `bench_wetness` |
| Snapshot encode, 64 dirty regions + 8 fronts | ≤ 0.05 ms | 0.10 ms | `bench_snapshot` |
| Size, a quiet second with 256 regions / a message with 32 fronts | ≤ 200 B / ≤ 1.1 KB | 2 KB, or 2.6 KB if every front has its own profile | `a_quiet_second_is_small` |
| Server CPU for this crate, 150 participants, one 60 Hz tick | ≤ 0.3 ms | 0.5 ms | Tracy `euc.env.*` in the P6 soak |
| Memory (our child tag of `MemTag::World`) | ≤ 8 MB | 12 MB | budget report; the 10,240-region cap in Risks is the hard count |

P4 (v1) does not ship the clipmap. Its wetness row is the coarse path and the hard limit is 0.05 ms. The clipmap row starts gating at P5. Far regions at 0.1 Hz are what keeps a 10k-region grid off the 150-participant tick.

## Open-source starting points

Nothing in the crate ecosystem is a weather model we should wrap. A city-scale state machine with a replicated snapshot and a pure wind function is smaller than the adapter would be, and it has to be deterministic.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| NOAA solar calculator equations (Meeus; public algorithm, not a crate) | The NOAA spreadsheet form, not the full NREL SPA | In-house | Sun azimuth and elevation | Full SPA is more accurate than we need and harder to keep bit-stable | Implement the simplified form ourselves (≤ 200 lines, no trig tables from the host libc). Why: 0.1° and identical results on every platform |
| [math](../core/math.md) `Rng` and noise | This repo | 0 | Gust seeds, curl-noise turbulence, Markov draws | Noise is not a wind model by itself | Keep. Do not add `noise` or FastNoiseLite beside it |
| `thiserror` | 1.x or 2.x | 0 | `EnvError` at the asset boundary | — | Keep |

No GPL. No runtime dependency on a numerics crate. If a later agent proposes `sun-position` or similar, reject it unless it matches the golden table bit-for-bit on three OSes; the table is the contract, not the crate.

## Everything needed to be fully operational

- **Content**: one `ClimateProfile` for the world frame, shared by P4 to P7. A desert profile and a coastal profile are the minimum fixtures before P4 is called done.
- **Season and night `DataLayer`s** authored in those worlds, with the hysteresis hours in the world settings.
- **Channelling bake** for any world that has terrain. Flat test maps ship a zero field.
- **`ShelterMask` bake** once terrain accepts the interface request. P4 plays without it (exposure = 1). P5 city does not.
- **Presets**: "clear noon", "storm", "fog lock" (competitive), "mission rain".
- **Replication registration** of the weather's components (`NetWeatherPlugin`, built) and of the strike event.
- **Debug draw** channels in the dev overlay (region id, wind arrow, wetness). The renderer does not own these; [diagnostics](../core/diagnostics.md) `DebugDraw` does.
- **Editor scrubber** stays in world-editor (studio). We only have to honour `set_seconds` and a cinematic override.
- **Docs**: rustdoc on `sample` stating the altitude and the purity rule; `AGENT.md` with the invariants below.

### Definition of done (v1, P4)

S (P2): `WindField::sample` is pure and its speed rises with height; environment's jib wind and the scripting `Wind` node read it. Nothing else in this list is needed at P2.

- [ ] Clock advances only from `tick_dt`. A test that changes wall time does not move `game_seconds`.
- [ ] Sun error against the NOAA table ≤ 0.1°.
- [ ] Regions, Markov dwell, fronts, and the override stack (cinematic beats match beats sim) covered by unit tests.
- [ ] `WindField::sample` is pure: two processes, one seed, bit-identical `Vec3` for 10k queries.
- [ ] The server sends its weather when it changes and in turn at `env.snapshot_hz`, each message under 2.6 KB. A client that joined late has every region's kind, count and next decision bit for bit.
- [ ] Coarse wetness accumulates and dries. Clipmap is not required for this checkbox.
- [ ] The P4 world runs a day/night cycle, a night race and a storm front with no weather code outside this crate.

P5 (↑) adds the clipmap, shelter masks, seasons, and data-layer switches, and meets the wetness budget. P6 adds strike events and the competitive fog lock in sessions: `env.competitive_lock` ignores a client-side `set_region`. v3 (P7) is the 10k-region grid, altitude wind used by clouds, and local sources (rotor, blast) inside the 0.5 ms server cap.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Time scale, pause, derived hour, season boundaries, override ranks, front falloff, drying under exposure 0 | 100% of the cases in Definition of done |
| Golden | Sun and moon directions for 24 hours at three latitudes, versus a checked-in NOAA table | Max error in the budget table |
| Property | Random `time_scale` sequences: `game_seconds` equals the sum of `tick_dt * scale` within 1e-6 relative | 10k cases |
| Determinism | Two runs, 10k ticks, same seed and snapshot, worker counts 1 and 8 | Bit-identical region states and wind samples |
| Network | A late joiner, changes by hand under loss, damaged messages (`euc_gameplay_net`, `tests/weather.rs`) | Equal regions; an error, not a panic; size cap |
| Competitive | Client `set_region` while `env.competitive_lock` | State unchanged; server copy wins at the region's next turn |
| Perf | Budget table. P4 CI runs every row except clipmap; P5 adds `bench_wetness` | Hard limits block merge |
| Soak | 1 hour, time scale 120, one storm crossing the P4 map | Memory flat (±1 MB); no NaN in wind samples |
| Fuzz | The weather components' decoders | 1 CPU-hour per night, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **Clock and plugin skeleton**. Gate: wall-time test, `advance` unit test.
2. **Celestial model and the NOAA golden table**. Gate: 0.1° / 0.5°.
3. **`WeatherGrid` and Markov**, one climate fixture. Gate: dwell time and bilinear sample.
4. **Fronts and the override stack**. Gate: rank test, front leaves the map and despawns.
5. **`WindField::sample` and `sample_batch`**, including altitude. Gate: purity test. No clipmap yet.
6. **Snapshot encode/decode** and a fake replication hook (the real registry is a replication task). Gate: size cap, round-trip.
7. **Coarse wetness**. Gate: accumulation and drying unit tests.
8. **Agent surface**. Gate: `env.fast_forward` matches a live run's `game_seconds`.
9. **Clipmap, shelter, seasons, data layers** (P5, separate tasks). Gate: wetness budget, layer mock receives night and season ids.
10. **Strikes and competitive lock** (P6). Gate: the client-set test.

### Context to give agents

This doc, the world-partition `set_layer_state` signature, and the environment request for `game_seconds` and altitude (already baked into the API sketch). For task 2, the golden table, not a random sun crate. Do not give them the atmosphere shader spec; this crate returns directions and a `WeatherState`.

### Invariants to put in every prompt

1. The clock advances only by `tick_dt * time_scale` inside `Tick`.
2. `WindField::sample` is a pure function of position, altitude, `game_seconds`, seeds, and replicated state. Do not send wind over the network.
3. Client code cannot change fog or precip while `env.competitive_lock` is set.
4. Override rank order is cinematic > mission > match > sim.
5. No render, audio, or physics types in this crate.
6. No `as_value` on the tick. Snapshots use the packed form.
7. `ShelterMask` is read from a cell payload. Do not add a dependency on `euc_terrain`.

### Known traps for agents

- Calling `SystemTime` or `Instant` when the scale test is inconvenient.
- Replicating the wetness clipmap. It will not fit in 2 KB and it is a derived field.
- Snapping a client's clock for a small difference: it is brought in over 2 s. Sending what the sky looks like: a client goes on from the chains, so nothing needs blending.
- Putting lightning inside the 1 Hz snapshot, which makes thunder late.
- Hashing wind with a `HashMap` iteration. Seeds and region ids only.
- Adding a crate dependency on the environment renderer to "see clouds".

### Human review required

The snapshot bit layout (the versioned layout with a dirty-region id list and quantised fronts was reviewed and accepted on 2026-10-17; any later change needs review again; it was replaced by the components under "The wire form", by [the ruling of 2026-12-28](../../../../reviews/next2-ruling.md)), the competitive-lock rules, any new dependency, and any relaxation of the server CPU cap. The NOAA constants are a human check against the golden table once, then the table gates them.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `env.`. Reads need `world.read`. Sets, fronts, presets, and fast-forward need `world.write` and are audited; `env.fast_forward` also needs `session.manage`. In a competitive session, writes that touch weather return `rejected: competitive_lock` unless the caller has `admin`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `env.time_get` | — | `{game_seconds, hour, day_of_year, season, time_scale, paused}` | None |
| `env.time_set` | `{game_seconds?, time_scale?, paused?}` | `{game_seconds}` | Server clock |
| `env.weather_at` | `{pos}` | `WeatherState` | None |
| `env.weather_set` | `{region, state}` | `{ok}` or lock rejection | `set_region` |
| `env.front_spawn` | `WeatherFront` fields | `{entity}` | Spawns a front |
| `env.preset` | `{asset}` | `{override_id}` | Pushes a preset override |
| `env.wind_sample` | `{pos, altitude_m, t_game_s?}` | `WindSample` | None. Default `t` is now |
| `env.wetness_sample` | `{pos, coarse?}` | `SurfaceSample` | None |
| `env.fast_forward` | `{game_seconds}` | `{ticks}` | Headless only; runs `Tick` until the clock reaches it |
| `env.snapshot` (not built) | — | The weather as sent, JSON | None |

Invariants exposed as `surface.invariants {namespace: "env"}`: the seven items above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| S | P2 | Stub `WindField::sample`: prevailing wind and gusts that rise with height, for environment's jib wind, the scripting `Wind` node and audio wind by height. No regions, fronts or snapshot | P4 needs a world clock, regions and fronts |
| v1 | P4 | Clock, celestial, regions, fronts, overrides, pure wind, coarse wetness, 1 Hz snapshot, one climate | The city needs roofs that stay dry, and seasons |
| ↑ | P5 | Clipmap, `ShelterMask`, seasons, data-layer switches, local wind still off | A 150-participant session needs locked weather and synced strikes |
| ↑ | P6 | `LightningStrike`, `env.competitive_lock` in competitive sessions, snapshot cost inside the 12 ms tick | Clouds need altitude wind, and the map grows past a few dozen regions |
| v3 | P7 | 10,240-region cap, altitude term used by clouds, local sources, channelling on the full state | — (10-year target) |

Roadmap §4: S wind field at P2, v1 at P4, P5 and P6 stay at that level, v3 at P7.

## Risks and open questions

- **Weather that feels like a coin flip.** Mitigation: minimum dwell, fronts that travel, and presets for missions. The Markov chain is the background, not the whole show.
- **Client drift.** Mitigation: derived wind, chains that decide alike on every machine, whatever is changed by hand sent at once, and every region again in turn.
- **Competitive fog as a settings cheat.** Mitigation: `fog_density` is replicated state; the lock cvar rejects client writes; a test covers it.
- **Shelter without a terrain dependency.** Mitigation: the `SHLT` layout is the contract, and terrain's cook writes it (TERR-39, review). Where a game's cook leaves it out, P5 roofs stay wet and the city will look wrong; that is called out rather than a quiet fallback.
- **10k regions versus a 200 km² playable area.** The grid can cover a larger coordinate domain than the playable set. Far regions tick at 0.1 Hz. If the domain grows further, the cap is 10,240 and extra cells are not simulated.
- **Open question**: local wind sources (rotor, blast) are analytic and short-lived. v3 adds them. They are not replicated; both sides apply the same gameplay event. If a cosmetic-only blast must differ per client, it is a VFX force, not a `LocalWindSource`.
- **Proposed**: no new module. `Curve24h` stays a type here because population already uses the name and already depends on this crate.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| ENV-D1 | This crate simulates and does not draw | Rendering, audio, and physics stay swappable | A sky system that also owns the clock |
| ENV-D2 | Clock advances only in `Tick` | Replays and netcode need a single time base | Wall-clock time of day |
| ENV-D3 | 2 km regions, bilinear blend, fronts on top | Continuous weather across a large map without a fluid solve | Per-vertex weather; one global state |
| ENV-D4 | Wind and wetness are pure functions of replicated state. Changed by [the ruling of 2026-12-28](../../../../reviews/next2-ruling.md): wind is; wetness is the weather's history, so each region's is sent | Keeps a quiet second around 200 B | Replicating fields |
| ENV-D5 | Server snapshot at 1 Hz, immediate on authored changes. Changed by [the ruling of 2026-12-28](../../../../reviews/next2-ruling.md): the clock and the next regions go in turn at `env.snapshot_hz`, not the whole weather | Drift stays correctable; thunder cannot wait a second | Every-tick replication |
| ENV-D6 | `sample(pos, altitude_m, t)` | [environment](../rendering/environment.md) needs cloud-base wind. Altitude `0` is the ground sample described above | A second wind API in the renderer |
| ENV-D7 | Competitive fog is gameplay state | A graphics setting must not reveal players | Client-side fog density |
| ENV-D8 | No dependency on `euc_terrain` or `euc_env_render` | Peer edges stay to world-partition only | Importing heightfields to compute shelter at runtime |
| ENV-D9 | In-house simplified NOAA sun | 0.1° and bit-stability matter more than a crate | Wrapping an unpinned solar crate |
| ENV-D10 | Override stack with fixed ranks | Missions and cinematics must beat the simulation, in one order agents can test | Ad-hoc bools (`force_rain`, `script_weather`) |

