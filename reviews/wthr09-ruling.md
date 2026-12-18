# WTHR-09 clipmap, shelter, seasons and data layers: ruling (Decision Maker, 2026-12-18)

Delegated ruling while the owner is away. Check it in as `reviews/wthr09-ruling.md`; the two WPs
below cite that path.

## What I checked

- WTHR-08 and WPART-10 are `done`. WTHR-07's wetness is per 2 km region with exposure fixed at 1;
  `step` already scales rain and sun by exposure. Nothing reads wetness: ENV-09 (todo) owns the
  shaders, VFX-23 uses ENV-09's GPU occlusion map, and no WP cooks `SHLT` (TERR-23's Built).
- Seasons exist (WTHR-01, WTHR-03), with a stepped temperature offset: 10 °C overnight on day 355.
- WPART-10 built layer conditions over a caller-filled `LayerContext { hour, season: u8, flags }`;
  only tests call `evaluate_layers`. `euc_weather` has no `euc_world` edge yet; both specs name one
  (ENV-D8) and no `LEAN` row bans it.

## Ruling: split, both CPU-only

WTHR-09 becomes "Shelter mask and wetness clipmap" (P5, L). New WTHR-15, "Seasons and data-layer
signals" (P5, M). The spec's step 9 says "separate tasks" and the parts share no code. No GPU is
needed. Whichever lands first adds the peer edge `("euc_weather", "euc_world")` to `layers.ron`.

### 1. Wetness clipmap: CPU, exposure classes, no per-texel state

- **Classes.** Integrating 196,608 texels does not fit 0.15 ms, and a texel scrolling into view
  would start dry. Within a region the weather is uniform, so spots differ only by exposure. Each
  region keeps four more `SurfaceSample`s at exposure 0, 0.25, 0.5 and 0.75 (1 is the coarse
  cell), under the coarse step, catch-up and reset rules. Sliced round-robin by `RegionId`,
  `regions × env.wetness_hz × nominal_tick_dt` a tick by accumulator; camera-independent, the
  same on server and client. `set_region` also resets that region's classes.
- **`sample_sheltered(pos, &ShelterMap)`.** Exposure `e` and capacity from the nearest 1 m texel;
  lerp the two classes around `e` in the four nearest regions; blend with `sample_coarse`'s
  weights; `puddle *= capacity / 255`. No mask resident: exactly `sample_coarse`. At 255/255: equal
  to it bit for bit. `sample` keeps WTHR-07's meaning (record the deviation from the sketch).
- **`WetnessClipmap`**, a client render cache; servers never make one. 3 levels of 256² at 1, 4
  and 16 m; 4 bytes a texel (wetness, puddle already gated, snow / cap, mud), about 786 KB;
  toroidal by world texel. A move past 1/8 of a level shifts it by whole texels; `refresh` fills
  exposed bands first, uncapped, then `max_rows` round-robin; the plugin passes `768 ×
  wetness_hz × nominal_tick_dt` (26 rows a tick at 60 Hz, 2 Hz). Levels 1–2 read the mask's 4 m
  and 16 m means. A `revision` per level.
- **Consumers later.** ENV-09 inserts, centres and uploads it, and must not multiply puddles by
  `SHLT` again (add that to ENV-09's Scope). Gameplay never reads the clipmap; server gameplay
  reads `sample_coarse` unless precise wetness is on.

### 2. `ShelterMask`: cooked per leaf cell, a cell payload

- A cooked top-down mask, never geometry at run time (ENV-D8, invariant 7). TERR-39 cooks it;
  tests build masks in code.
- **Layout (LE).** `b"SHLT"`, `u16` version 1, `f32 resolution_m`, `u64` cell, `u16 side`, then two
  `u8` planes of `side²`, z-major: exposure (0 roof, 255 sky), puddle capacity (255 = the model's
  capacity, 0 sheds water). Cell and side are additions so a blob checks itself; update the spec
  bullet. A byte-literal test locks it. Level-0 cells only; `side × resolution_m = leaf_size_m`;
  `side` ≤ 1024. Heap `BTreeMap<CellId, _>`, 4 m and 16 m means made at insert.
- **`ShelterKind`** (`"shelter"`, `TerrainTileKind`'s pattern): decodes in `on_loaded` (a bad blob
  fails the cell), inserts into a `ShelterMap` on activate, removes on deactivate.
  `server_relevant` = `env.server_precise_wetness`. A `SHLT` in a data layer is counted in
  `ignored_layer_payloads`, not applied (WTHR-16).
- Exposure gates rain, snow and sun through `step`; `exposure_at` is public for audio and AI.
  The map changes only on cell activation, and the clipmap marks those texels stale.

### 3. Seasons (WTHR-15): a pure function of the clock

- `SeasonCalendar` gains `blend_days: u16` (serde default 14; 0 is a step; refused if longer than
  the shortest season). `state_at(&WorldClock) -> SeasonState { season, next, progress, blend }`;
  `blend` ramps 0 to 1 over the season's last `blend_days`, on the fractional day. The plugin
  keeps a `SeasonState` resource beside `CelestialState`.
- **Drives now:** the grid's temperature (`ClimateProfile::seasonal_temperature_c` lerps the two
  offsets) and the layer season id. **Not** the Markov weights, so WTHR-03 to WTHR-05 results keep
  their bits. Foliage and snow cover read `SeasonState` later.
- No stored state: all of it derives from `game_seconds`, which the snapshot carries.

### 4. Night and season ids to the data layers (WTHR-15)

- **Conditions, not `set_layer_state`** (weather cannot reach the partition, and a set overrides).
- **Weather side.** `tick_weather` writes a `LayerContext` resource (inserted if absent): `hour`,
  `season = signals.season.index() as u8`, and the flag `NIGHT_FLAG = "env.night"`. It owns the
  `env.` flag prefix only. `NightHours { on_hour, off_hour }` wraps midnight; equal means no night.
- **Hysteresis.** `LayerSignals { night, season }` latches: it computes the pure values at `t` and
  `t − LAYER_DEADBAND_S` (const, 120 game s) and moves only when they agree. A forward clock
  switches two game minutes after the edge; a smaller backward correction cannot flicker; a set
  or jump switches at once; the first tick takes the pure value.
- **World-partition side.** `impl Resource for LayerContext`; `WorldPartitionPlugin` calls
  `evaluate_layers(tick, ctx)` from the world's context before `update`, without a clone, and does
  nothing without one. Weather runs at −50 and streaming at −40, so a switch lands that tick.
- **Authoring.** Night is `Flag("env.night")`, winter `Seasons(in_season: [false, false, false,
  true])`, combined with `All`; `replicated` in multiplayer so the server decides. Update the
  spec's "Season calendar" bullet: ids live in the layer table, not the calendar.

### 5. Settings (no new keys; 7 of 15 live becomes 11)

`env.wetness_hz` (class and clipmap rates; fix its help text) and `env.server_precise_wetness` go
live in WTHR-09; `env.night_on_hour` and `env.night_off_hour` in WTHR-15. `WetnessSettings::
from_settings`, `NightHours::from_settings` and `WeatherPlugin::from_settings` read them;
`install_weather` inserts defaults; a bad value is `BadSetting`. `blend_days` is calendar data and
the deadband a const.

## WTHR-09 Shelter mask and wetness clipmap (P5, L, WTHR-08 and WPART-06, todo)

**Change.** `euc_weather`: new `shelter.rs`, `clipmap.rs`; edits to `wetness.rs`, `plugin.rs`,
`agent_surface.rs` (`env_wetness_sample` reads the shelter when the world has one; fix `coarse`'s
description, regenerate the client catalogue), `lib.rs`; `EnvError::BadShelter`; the `euc_world`
edge. Docs: Implementation status, the `SHLT` bullet, `progress.md`, ENV-09's Scope sentence.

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

**Tests.** `tests/shelter.rs`: `a_shelter_mask_round_trips_and_its_layout_is_locked`;
`a_bad_shelter_blob_is_an_error_not_a_panic` (plus 10k seeded blobs);
`the_shelter_kind_follows_cells_in_and_out`; `a_layer_shelter_payload_is_counted_not_applied`;
`servers_load_shelter_only_with_precise_wetness`; **`roofs_stay_dry_in_the_rain`** (gate: after two
game hours of storm, exposure 0 has zero wetness, puddle and snow, open ground is soaked, 0.5 lies
between); `sheltered_ground_dries_in_the_shade`; `open_sky_with_a_mask_equals_the_coarse_value`
(bits); `without_a_mask_the_sample_is_the_coarse_one`; `puddles_follow_the_capacity_plane`;
`class_tables_agree_whatever_the_slice_rate` (1e-3); `the_sheltered_sample_does_not_depend_on_the_camera`.
`tests/clipmap.rs`: `three_levels_of_256_texels_at_1_4_and_16_m`; `texels_match_the_sheltered_sample`
(1/255); `recentring_shifts_whole_texels_and_fills_the_exposed_band`; `a_teleport_refills_every_level`;
`every_texel_refreshes_at_the_wetness_rate`; `wetness_settings_read_and_refuse_bad_values`. Agent
surface: `wetness_sample_reads_the_shelter_when_there_is_one`. `fast_forward_matches_a_live_run` and
`wind_samples_keep_their_bits` pass unchanged.

**Budget.** `bench_wetness` times the P5 tick its row names (coarse step, one class slice, 26 rows,
256 regions, masks resident): 0.15 ms target, 0.30 ms hard. Recentre and teleport costs are printed,
not recorded. No row changes; `verify/baselines` untouched; the reference run is VER-20's.

**Done when.** `cargo test -p euc_weather` with and without `tools`, `cargo test -p euc_engine_mcp
--test env --test contract`, `cargo test -p euc_engine_mcp_client`, and `xtask check-server`,
`check-settings` and `ci` pass; the container's `bench_wetness` median is recorded.

**Review.** No tick allocation after warm-up; a server without precise wetness loads no mask.

## WTHR-15 Seasons and data-layer signals (P5, M, WTHR-08 and WPART-10, todo)

**Change.** `euc_weather`: `clock.rs`, `climate.rs`, `grid.rs` (`dress` uses the blend), new
`layers.rs`, `plugin.rs`. `euc_world`: `impl Resource for LayerContext` and the plugin's
evaluation. The settings above; the peer edge if still missing; both specs' Implementation
status, the "Season calendar" bullet, `progress.md`.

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
`a_layer_table_switches_night_and_season_layers_from_the_weather`: night, winter and winter-night
layers over a game year at scale 1440 switch exactly twice a day (the first tick at or after 19:02
and 06:32) and four times a year on the start days. `euc_world/tests/layers.rs`:
`the_plugin_evaluates_layers_from_the_worlds_context` (and with no context, no change).

**Done when.** `cargo test -p euc_weather`, `cargo test -p euc_world`, and `xtask check-server`,
`check-settings` and `ci` pass.

## Follow-ups (highest in use: WTHR-14, TERR-38)

- **WTHR-16** (P5, S; WTHR-09): shelter from data layers. A layer's `SHLT` (a destruction state)
  replaces the base while active, in WPART's override order.
- **TERR-39** (P5, M; WTHR-09): cook `SHLT` per leaf cell in `euc_terrain_cook` from terrain,
  canopy and static meshes, with capacity from curvature and camber. Until then P5 roofs stay wet.

## The implementer must not

- Mark an Open section Decided, set a status past `review`, or touch `verify/baselines`.
- Use the GPU, render types or `euc_terrain`, or derive shelter from geometry at run time.
- Replicate the clipmap or class tables (WTHR-06 decides late-joiner wetness).
- Let gameplay or `sample_sheltered` read the clipmap.
- Blend Markov weights, change the snapshot layout, or change WTHR-03 to WTHR-05 result bits.
- Change `LayerCondition` or `LayerContext`'s fields, call `set_layer_state` from weather, or touch
  flags outside `env.`.
- Add settings keys or budget rows, or mark live a setting nothing reads.
