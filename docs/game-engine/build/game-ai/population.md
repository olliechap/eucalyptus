# Population build spec (`euc_population`)

| | |
|---|---|
| Module spec | [game-ai/population.md](../../modules/game-ai/population.md) |
| Crates | `euc_population` (L3) |
| Level now | profiles, districts and density (POP-01, review); cars and signals on the lane graph (POP-02, review), as vehicles (POP-13, review), made to the districts' density (POP-11, review), giving way at junctions (POP-16, POP-22, review), changing lanes (POP-15, review), solid near the player (POP-28, review), out of the traffic after a crash (POP-29, review) and driving to a place (POP-23, review); long routes of virtual trips in parts (POP-30, review); parked cars (POP-17, review) that drive off (POP-31, review); virtual store (POP-03, done); tiers (POP-04, done); agent surface (POP-05, done) |
| Next level | v1 traffic (P4), v2 pedestrians (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

`euc_population` holds the data model (POP-01, review): profiles, district rules and tables, the district map over world
partition's leaf cells, spawn-tile capacity and the density field. Cooked district and capacity payloads stream with
world partition's cells (POP-10, done): `"district"` and `"spawn_capacity"` payload kinds fill the `DistrictMap` and
`CapacityMap`. The virtual store and its coarse simulation are POP-03 (review): records for every member without an
entity, stepped at 1 Hz near a source and 0.1 Hz beyond, routed on the lane graph. Tiers are POP-04 (done): virtual
agents come alive near a source out of view and go back when it leaves, with a 20 % band and a 2 s dwell, through
`PopulationPlugin`. Cars made to meet the density field are POP-11 (review). View cones and `pop_spawn` are on `det`
(POP-12, done). The `pop_*` agent surface is POP-05 (done): a generated city in a headless session, density per tile and
heatmaps. Cars that follow the lanes and stop at signals are POP-02 (review), a model with no entities; POP-13 (review)
makes them vehicles, and POP-16 and POP-22 (review) let them give way to each other at junctions. POP-15 (review) lets
them change lanes. Parked cars in the parking lanes are POP-17 (review). POP-27 (review) lets traffic see whatever else
is in the road, and POP-28 (review) gives the cars near a source a body. The other WPs are outlines. Settings: 18 keys,
11 live.

## Work packages

### POP-01 Profiles, districts and density

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-01 | done |

**Goal.** The crate exists. A game describes who lives where as data: population profiles
(archetype mixes, densities over the day, weekday and weather modifiers), district rules (which
profile, a density scale, driver parameters, police presence, a response ETA floor), and a
district map over world partition's leaf cells (a 16 m raster per cell plus polygon overrides).
A density field turns those, the world clock and the weather into a target count of pedestrians
and vehicles for every 32 m spawn tile within range of a set of sources, in a fixed order and
without allocating once warm. Nothing spawns: spawning is POP-04, traffic POP-02 and POP-13.

**Read first.** Module spec: What to build items 1 to 3, "Density and spawning" (first bullet),
the API sketch (Profiles and districts), Data formats (profile asset, district map, spawn
capacity), invariants 4 and 5, POP-D1 and POP-D7. `CellId` and `GridDesc` in
`euc_world/src/grid.rs`; `WorldClock` in `euc_weather/src/clock.rs`, `WeatherKind` and
`WeatherState` in `euc_weather/src/state.rs`, `Curve24h` in `euc_weather/src/climate.rs` (the
time-weather spec keeps it there for population); `engine/layers.ron`; `euc_weather/Cargo.toml`
for a shared crate's manifest.

**Change.**
- New crate `crates/game-ai/euc_population` (`side = "shared"`, `ships = true`,
  `unsafe_code = "forbid"`, the shared-crate clippy bans; dependencies `euc_math`, `euc_ecs`,
  `euc_reflect`, `euc_world`, `euc_weather`, `serde`, `thiserror`): `src/lib.rs`, `src/ids.rs`,
  `src/profile.rs`, `src/district.rs`, `src/map.rs`, `src/capacity.rs`, `src/density.rs`,
  `tests/density.rs`, `tests/density_alloc.rs` (no harness), `AGENT.md`.
- Workspace member and `[workspace.dependencies]` entry; `layers.ron`: the crate at L3 and the
  peer edges `("euc_population", "euc_world")` and `("euc_population", "euc_weather")`, which
  both specs name (world partition: Used by and Integration points; time-weather: Used by,
  "direct crate edges").
- `verify/baselines/reference/euc_population.json` from `budgets-sync --write`.
- Module spec Implementation status, this WP, `progress.md` row 31 and section 31.

**API.**

```rust
// ids
pub struct ArchetypeId(pub u32);          // an entry of a game's archetype tables
pub struct DistrictId(pub u16);
pub enum AgentKind { Pedestrian, Vehicle, Wildlife, ServiceUnit }
pub enum ArchetypeRole { Pedestrian, Driver, Vehicle, Wildlife }   // the profile's four tables
pub enum DensityKind { Pedestrians, Vehicles }                     // the field's two channels

// profile
pub const POPULATION_PROFILE_VERSION: u16 = 1;
pub const MAX_CURVE_SCALE: f32 = 4.0;     // hourly, weekday and weather multipliers: 0..=4
pub struct WeightedArchetype { pub archetype: ArchetypeId, pub role: ArchetypeRole, pub weight: f32 }
pub struct WeatherModifier { pub kind: WeatherKind, pub scale: f32 }
pub struct DensityCurve { pub base: f32, pub hourly: Curve24h } // base per unit, hourly multiplier
pub struct PopulationProfile {
    pub version: u16, pub name: String,
    pub archetypes: Vec<WeightedArchetype>,
    pub pedestrians: DensityCurve,         // per 1,000 m² of sidewalk
    pub vehicles: DensityCurve,            // per km of lane
    pub weather: Vec<WeatherModifier>,     // a kind not listed scales by 1
    pub weekday: [f32; 7],
}
impl PopulationProfile {
    pub fn from_ron(text: &str) -> Result<Self, PopulationError>;
    pub fn to_ron(&self) -> Result<String, PopulationError>;
    pub fn validate(&self) -> Result<(), PopulationError>;
    pub fn weather_scale(&self, kind: WeatherKind) -> f32;
    pub fn weekday_scale(&self, weekday: u8) -> f32;
    /// Agents per unit (1,000 m² of sidewalk or km of lane) at these inputs, before scales.
    pub fn density(&self, kind: DensityKind, inputs: &DensityInputs) -> f32;
    /// The archetype of `role` a uniform draw `unit` in [0, 1) picks, by weight.
    pub fn pick(&self, role: ArchetypeRole, unit: f32) -> Option<ArchetypeId>;
}

// district
pub struct DriverParams { /* IDM: desired_speed_factor, time_headway_s, min_gap_m,
    max_accel_m_s2, comfort_decel_m_s2; MOBIL: politeness, change_threshold_m_s2;
    aggression, honk_per_min */ }
pub struct DistrictRules {
    pub id: DistrictId, pub name: String, pub profile: String, // a profile's name
    pub density_scale: f32, pub driver: DriverParams,
    pub police_presence: f32, pub response_eta_floor_s: f32,
}
pub struct DistrictTable { pub version: u16, pub districts: Vec<DistrictRules> } // RON
pub struct PopulationTables { /* profiles by name, districts by id, each district's profile */ }
impl PopulationTables {
    pub fn new(profiles: Vec<PopulationProfile>, districts: Vec<DistrictRules>)
        -> Result<Self, PopulationError>;
    pub fn rules(&self, id: DistrictId) -> Option<&DistrictRules>;
    pub fn profile_of(&self, id: DistrictId) -> Option<&PopulationProfile>;
    pub fn profile(&self, name: &str) -> Option<&PopulationProfile>;
    pub fn districts(&self) -> &[DistrictRules];   // ascending id
}

// map
pub const DISTRICT_RASTER_SIDE: usize = 8;  // texels per leaf cell side: 16 m on the default grid
pub struct DistrictRaster { pub texels: [DistrictId; 64] }  // row-major, rows along +Z
pub struct DistrictPolygon { pub district: DistrictId, pub priority: i32, pub points: Vec<[f64; 2]> } // (x, z)
pub struct PolygonId(pub u32);
pub struct DistrictMap { /* grid, fallback, rasters by leaf cell, polygons bucketed by cell */ }
impl DistrictMap {
    pub fn new(grid: GridDesc, fallback: DistrictId) -> Self;
    pub fn set_raster(&mut self, cell: CellId, raster: DistrictRaster) -> Result<(), PopulationError>;
    pub fn remove_raster(&mut self, cell: CellId) -> Option<DistrictRaster>;
    pub fn add_polygon(&mut self, polygon: DistrictPolygon) -> Result<PolygonId, PopulationError>;
    pub fn remove_polygon(&mut self, id: PolygonId) -> bool;
    pub fn district_at(&self, pos: WorldPos) -> DistrictId;
}

// capacity
pub const SPAWN_TILES_PER_CELL_SIDE: u32 = 4;   // 32 m on the default grid
pub struct SpawnTile { pub z: u32, pub x: u32 }  // ordered by row, then column
impl SpawnTile {
    pub fn from_world(pos: WorldPos, grid: &GridDesc) -> SpawnTile;
    pub fn cell(self) -> CellId;                  // its leaf cell
    pub fn index_in_cell(self) -> usize;          // 0..16
    pub fn center(self, grid: &GridDesc) -> WorldPos;
    pub fn size_m(grid: &GridDesc) -> f64;
}
pub struct TileCapacity { pub sidewalk_m2: f32, pub lane_m: f32 }
pub struct CellCapacity { pub tiles: [TileCapacity; 16] }
pub struct CapacityMap { /* grid, default, cells */ }
impl CapacityMap {
    pub fn new(grid: GridDesc, default: TileCapacity) -> Result<Self, PopulationError>;
    pub fn set_cell(&mut self, cell: CellId, capacity: CellCapacity) -> Result<(), PopulationError>;
    pub fn remove_cell(&mut self, cell: CellId) -> Option<CellCapacity>;
    pub fn tile(&self, tile: SpawnTile) -> TileCapacity;
}

// density
pub struct DensityInputs { pub hour: f32, pub weekday: u8, pub weather: WeatherKind, pub scale: f32 }
impl DensityInputs { pub fn from_clock(clock: &WorldClock, weather: &WeatherState, scale: f32) -> Self; }
pub struct DensitySource { pub pos: WorldPos, pub radius_m: f64 }
pub struct TileTarget { pub tile: SpawnTile, pub pedestrians: f32, pub vehicles: f32 }
pub struct DensityStats { pub tiles: u32, pub samples: u32, pub unknown_district_samples: u32,
    pub pedestrians: f32, pub vehicles: f32 }
pub struct DensityField { /* targets sorted by tile, scratch */ }
impl DensityField {
    pub fn new() -> Self;
    pub fn update(&mut self, sources: &[DensitySource], inputs: &DensityInputs,
        tables: &PopulationTables, map: &DistrictMap, capacity: &CapacityMap);
    pub fn targets(&self) -> &[TileTarget];
    pub fn target(&self, tile: SpawnTile) -> Option<&TileTarget>;
    pub fn stats(&self) -> DensityStats;
}
pub fn tile_target(tile: SpawnTile, inputs: &DensityInputs, tables: &PopulationTables,
    map: &DistrictMap, capacity: &CapacityMap) -> TileTarget;

pub enum PopulationError { Parse(String), Invalid(String), UnknownProfile { district: DistrictId,
    profile: String }, DuplicateDistrict(DistrictId), DuplicateProfile(String), NotALeafCell(CellId) }
```

`DistrictMap`, `CapacityMap`, `PopulationTables` and `DensityField` are ECS resources, for the
plugin POP-04 adds. The plain-data types derive `Reflect`, and the RON ones serde.

**Steps.**
1. Crate, ids and errors; layer entry and peer edges.
2. Profiles: RON round trip and validation (version; a name; weights finite and not negative,
   with weight for the role a non-zero density needs; no duplicate archetype in a role; bases
   finite and not negative; hourly, weekday and weather multipliers in `0..=4`; no weather kind
   twice), and the weighted pick.
3. District rules and `PopulationTables`: districts sorted by id, profiles by name, every
   district's profile resolved at build time, so lookups are binary searches and nothing hashes.
4. `DistrictMap`: rasters by leaf cell (`set_raster` refuses a cell that is not a leaf of the
   grid); a position with no raster reads the fallback. Polygons go in a bucket for each cell
   their bounds touch at the lowest level whose cells are at least as wide as the bounds (at most
   four cells), so a city-wide polygon costs four entries; `district_at` looks in the position's
   cell at each level that holds a polygon. The highest priority that contains the point wins,
   then the later polygon. Even-odd point in polygon, in `f64`.
5. Spawn tiles and capacity: a tile is a quarter of a leaf cell's side; capacity per leaf cell,
   with a default for cells without data (zero unless a game sets one, until the cooked
   capacity of POP-10 arrives).
6. Density: per tile, the mean over its four 16 m sub-samples of
   `profile.density(kind) × district.density_scale`, times the tile's capacity (sidewalk m² /
   1,000 or lane m / 1,000), times `inputs.scale`. `inputs.scale` carries `pop.density_scale`,
   the budget's dynamic scale and, until POP-07 and POP-08 add their per-tile terms, wanted and
   event scales. Per update the field computes each district's two densities once. A sample in a
   district the tables do not know adds 0 and is counted.
7. `DensityField::update`: the tiles whose centres lie within `radius_m` (ground-plane distance,
   clamped to 4,096 m) of any source, sorted and deduplicated, each with its target. A source
   with a non-finite position or radius adds nothing. Scratch vectors are kept, so a warm update
   with no more tiles than before does not allocate.

**Tests.** In `src/profile.rs`: `profile_round_trips_through_ron`,
`validate_refuses_profiles_out_of_range` (one case per rule),
`density_follows_hour_weekday_and_weather`, `pick_follows_the_weights`. In `src/district.rs`:
`tables_resolve_each_district_profile`, `tables_refuse_unknown_and_duplicate_entries`,
`district_table_round_trips_through_ron`. In `src/map.rs`: `raster_texels_cover_their_16_m_squares`,
`cells_without_a_raster_read_the_fallback`, `set_raster_refuses_cells_that_are_not_leaves`,
`polygons_override_the_raster_by_priority_then_order`, `removing_a_polygon_restores_what_was_under_it`,
`polygon_validation_refuses_degenerate_shapes`. In `src/capacity.rs`:
`spawn_tiles_split_a_leaf_cell_in_four_by_four`, `capacity_reads_the_cell_or_the_default`,
`capacity_refuses_values_a_tile_cannot_hold`. In `src/density.rs`:
`inputs_read_hour_and_weekday_from_the_clock`. In `tests/density.rs`:
`target_is_density_times_capacity_times_scale` (exact numbers),
`a_tile_across_districts_averages_its_four_samples`,
`unknown_districts_and_empty_tiles_give_zero`,
`field_covers_every_tile_within_range_once` (against a brute-force scan, three overlapping
sources), `field_order_does_not_depend_on_source_order`, `field_matches_tile_target`,
`polygon_lookup_matches_a_brute_force_scan` (10,000 seeded points, polygons across cells and
levels), `density_is_finite_and_never_negative` (1,000 seeded clocks, weathers and scales,
NaN and infinity included). `tests/density_alloc.rs`: a warm update allocates nothing.

**Settings.** None become live. `pop.density_scale` reaches the field through
`DensityInputs::scale` once the plugin reads it (POP-04), and the field's radius is
`pop.tier_distances_m.minimal` there.

**Done when.** `cargo test -p euc_population`, `cargo run -p xtask -- check-deps`,
`check-server` and `check-settings`, and `cargo run -p xtask -- ci` pass.

**Review.** No `HashMap` or `HashSet`; no wall clock or unseeded RNG. `district_at` and
`SpawnTile::from_world` cannot panic on any `f64`. The polygon property test fails if lookup
skips a level or a neighbouring cell. The alloc test fails if an update allocates.

**Built (review).** As above, with every listed test, on branch `claude/p4-population`.
Provisional on: none (WPART-01 is done; it reads only its grid and cell types).

Choices the module spec leaves open, made here for a person to confirm:
- Densities are `base × hourly multiplier` (`DensityCurve`), not an absolute `Curve24h` per
  unit as the API sketch writes it, so the spec's own validation rule ("curves within [0, 4] ×
  base") has a base to apply to. Hourly, weekday and weather multipliers all share `0..=4`.
- A weather modifier applies in full whenever its kind is the weather, whatever the intensity:
  `WeatherState::Clear` has intensity 0, so scaling by intensity would make clear-sky modifiers
  do nothing. Weather kind only; a game wanting intensity can lift it through `inputs.scale`.
- The weekday is `WorldClock::day() % 7`: day 0 of the epoch is weekday 0 and a game names the
  days. Time-weather has no weekday of its own.
- Archetype tables are one list with an `ArchetypeRole` (pedestrian, driver, vehicle, wildlife),
  the spec's four tables; `ArchetypeId` is an opaque `u32` into a game's tables. A role whose
  density can be non-zero must have weight; drivers are not required (Minimal-tier traffic has
  none).
- `DistrictMap` (where) and `PopulationTables` (what) are separate, where the sketch put
  `rules()` on the map: rasters stream with cells, rules load once. A district names its profile
  by name, resolved at build; `AssetRef` replaces it when profiles cook as assets.
- The raster is 8 × 8 texels per leaf cell, so 16 m on the default 128 m leaf and proportionally
  otherwise; spawn tiles are a quarter of a leaf (32 m). Polygon overrides win over the raster,
  highest priority then latest; they are bucketed at the lowest grid level whose cells are as wide
  as the polygon (at most four cells), so a city-wide polygon costs four entries and a lookup
  visits one cell per occupied level.
- A tile's target is the mean of four district samples (its 16 m sub-squares) times its
  capacity, so district borders blend at tile resolution. A district without rules adds 0 and
  is counted in `DensityStats`, not an error, since rasters stream in after the tables load.
- `DensityInputs::scale` is the one global multiplier for `pop.density_scale`, the budget's
  dynamic scale and, for now, wanted and event scales; per-tile terms (overrides, wanted area)
  come with POP-07 and POP-08.
- `DriverParams` carries IDM and MOBIL textbook defaults (T 1.5 s, s0 2 m, a 1.5 m/s², b 2 m/s²,
  politeness 0.3, threshold 0.1 m/s²) with range checks; POP-02 is the first reader.
- Ambient events on `DistrictRules`, `SpawnBudget` and the plugin are left to the packages that
  read them. The cooked `.mdist` and `.mpopcap` payloads are split out as POP-10.

Still open:
- `budgets-sync --write` writes no baseline for `euc_population`: the spec's budgets table has
  "P5 target" and "P7 target" columns and the sync reads only a "Target" column, and no row has a
  bench yet. POP-02, which adds `bench_signals` and `bench_minimal_traffic`, needs the table in a
  form the sync reads (or the sync taught two target columns).
- The `eucalyptus` MCP board was not reachable from the build container, so no board task was
  updated. cargo-deny and Miri are not installed there; the gate ran with
  `--allow-missing deny`.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch27-ruling-B.md A2. The architect's approval for the `engine/layers.ron` rows (the crate at L3 and
  the peer edges to `euc_world` and `euc_weather`), a protected area.
- Person check (delegated, Decision Maker, 2026-11-28): accepted, reviews/done-sweep/batch27-ruling-B.md P-POP-01b. The choices above, chiefly densities as base × multiplier and weather by kind
  only.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #586 retro-reviewed and clear (`reviews/done-sweep/retro-POP-01.md`), its `engine/layers.ron` rows approved (A2) and its choices accepted (P-POP-01b); carry: the budget table to POP-02; record `reviews/done-sweep/POP-01.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### POP-02 Cars and signals on the lane graph

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-01, NAV-06, NAV-19 | review |

**Goal.** 150 cars drive the lane graph: each at its driver's speed, behind the car in front, round junctions, and
stopping at signals that change. No two cars overlap, no junction jams, and the same seed gives the same traffic. This
is the model only. POP-13 makes the cars vehicles.

**Read first.** `reviews/next3-ruling.md`. Population spec: "Traffic", the API sketch (Traffic), invariants 4 to 6,
POP-D4. `euc_nav`'s `src/lane.rs`; its `src/lane_follow.rs` for how a speed is kept for a bend. `DriverParams` in
`euc_population/src/district.rs`, `src/store.rs` for `state_hash`, `tests/virtual_alloc.rs`. `block()` in
`euc_nav_build/tests/lanes.rs`, for how roads are cooked in a test. NAV-19 in the navigation build spec.

**Change.**

| File | Change |
|---|---|
| `euc_nav` `src/lane.rs` | `revision`, `signal_slots`, `connector_at`; a signal write is one lookup. |
| `euc_nav_build` `tests/lanes.rs` | Tests of those four. |
| `euc_population` `src/signals.rs` (new) | `SignalPlan`, `TrafficController`. |
| `euc_population` `src/traffic.rs` (new) | `TrafficFlow`, `Traffic`: the cars and the step. |
| `euc_population` `src/lib.rs`, `AGENT.md` | Exports; two `PopulationError` variants; the crate's rules. |
| `euc_population` `tests/support/roads.rs` (new) | Streets for tests: a grid, a merge, a long road, a dead end. |
| `euc_population` `tests/traffic.rs`, `tests/traffic_alloc.rs`, `tests/bench.rs` (new), `Cargo.toml` | Below. |
| `verify/baselines/reference/euc_population.json` (new, protected) | Written by `budgets-sync --write`. |
| Population spec, navigation spec, this file, `progress.md` | Below, under Changes elsewhere. |

**API.**

```rust
// euc_nav, on LaneGraph

/// Goes up each time a chunk comes or goes. Lane ids and connectors kept from before may be stale.
pub fn revision(&self) -> u64;
/// The signal slots of the loaded junctions, ascending.
pub fn signal_slots(&self) -> impl Iterator<Item = SignalSlotId> + '_;
/// The place `offset_m` along a connector's curve and the way it goes there. None for a continuation or a stale one.
pub fn connector_at(&self, connector: &LaneConnector, offset_m: f32) -> Option<(WorldPos, Vec3)>;

// euc_population, signals.rs

/// One arm's turn. POP-16 lets a phase hold more than one arm.
pub struct SignalPhase { pub arm: u8, pub green_s: f32 }
/// The arms of a junction in the order they get green.
pub struct SignalPlan { pub phases: Vec<SignalPhase> }

/// The signals of every loaded junction.
pub struct TrafficController { /* a plan, a phase and the tick it ends, by junction */ }
impl TrafficController {
    pub fn new(tick_hz: u32) -> Result<Self, PopulationError>;
    /// The junction's plan: the game's, or the one it was given when it loaded.
    pub fn plan(&self, junction: JunctionId) -> Option<&SignalPlan>;
    /// Kept while the junction is not loaded. Starts when the arm that has green is done.
    pub fn set_plan(&mut self, junction: JunctionId, plan: SignalPlan) -> Result<(), PopulationError>;
    /// One tick. Writes the slots that changed.
    pub fn update(&mut self, lanes: &mut LaneGraph, flow: &TrafficFlow);
}

// euc_population, traffic.rs

/// A car to put on a lane. `s_m` is how far along the lane its front is.
pub struct TrafficCar {
    pub id: AgentId, pub seed: u64, pub lane: LaneId, pub s_m: f32,
    pub speed_mps: f32, pub length_m: f32, pub driver: DriverParams,
}
/// Where a car's front is.
pub struct TrafficPose { pub pos: WorldPos, pub forward: Vec3, pub speed_mps: f32 }
/// What the last step found.
pub struct TrafficStats { pub cars: u32, pub standing: u32, pub held_by_signal: u32, pub held_by_room: u32 }

/// The cars. Ascending by id, whatever order they came in.
pub struct TrafficFlow { /* cars, and the scratch the step reuses */ }
impl TrafficFlow {
    pub fn new(tick_hz: u32) -> Result<Self, PopulationError>;
    pub fn insert(&mut self, lanes: &LaneGraph, car: TrafficCar) -> Result<(), PopulationError>;
    pub fn remove(&mut self, id: AgentId) -> bool;
    pub fn pose(&self, lanes: &LaneGraph, id: AgentId) -> Option<TrafficPose>;
    pub fn ids(&self) -> impl Iterator<Item = AgentId> + '_;
    /// Whether any part of a car is in the junction.
    pub fn occupies(&self, junction: JunctionId) -> bool;
    /// Cars that stand at the end of the road: a dead end, or the edge of what is loaded. Theirs to remove.
    pub fn at_end(&self) -> &[AgentId];
    /// Cars taken out in the last step because the lane under them went.
    pub fn lost(&self) -> &[AgentId];
    pub fn stats(&self) -> TrafficStats;
    pub fn state_hash(&self) -> u64;
    pub fn step(&mut self, lanes: &LaneGraph);
}

/// Both, in the order they must run. A resource.
pub struct Traffic { pub signals: TrafficController, pub flow: TrafficFlow }
impl Traffic {
    pub fn new(tick_hz: u32) -> Result<Self, PopulationError>;
    /// One fixed tick: signals, then cars.
    pub fn step(&mut self, lanes: &mut LaneGraph);
}

// PopulationError gains
UnknownLane(LaneId), NoRoom(AgentId)
```

`DuplicateAgent` is the error for an id that is there already. `Invalid` is the error for a number out of range.

**Steps.**

1. **Navigation.** `insert_chunk` puts an `Off` entry in the graph's map of signals for every signal arm, and `unload`
   takes them out, as it does today. `set_signal_state` then changes an entry that is there and drops any other. The
   revision goes up in `refresh`. A write still changes nothing for a junction that is not loaded.
2. **Signals.**
   - When the revision changed, match the controller's junctions to `signal_slots()`. A junction that stayed keeps its
     phase and its time. A new one gets the game's plan or the default: each arm in turn, 12 s of green. It starts at
     the phase `junction id % phases`, so a town does not change all at once.
   - A phase is green for its time, then amber, then red for all for 1 s, then red until `flow.occupies` is false. Then
     the next arm gets green.
   - Amber lasts a quarter of a second for each m/s of the fastest lane on that arm, and 3 s at least. Red waits only
     for cars that could not stop (D6), so this is long enough for a driver at 1.5 times the limit.
   - A junction with one signal arm stays green.
   - `set_plan` refuses no phases, an arm twice, and a green that is not 1 to 120 s. When its junction loads, a plan
     that leaves out an arm or names one that is not there gives way to the default, and `plan` then shows the default.
3. **A car's way.** Its lane or connector, how far its front is along it, and the connectors it has drawn ahead, eight
   at most, in a fixed array. It also keeps those behind it that its body still covers. A draw takes one of the lane's
   `successors` that lead to a car lane, evenly, from `Rng::stream(seed, StreamId(turns made))`. When the revision
   changed, every connector ahead is looked up again by the lane it leads to. One that is gone is drawn again,
   and so is the way of a car that has waited 2 s for room. A car whose own lane is gone, or a lane its body covers, is taken out and listed in `lost`.
4. **Who is where.** One sorted list of (piece of road, distance along it, id). A car is entered for every piece of
   road its body touches: on the one before, at that one's length plus what the front has gone past it. All connectors
   out of one lane count as one piece here, by distance from that lane's end, because they lie on each other where they
   begin. So a car waits behind one that turns off until all of that one has left the junction.
5. **Who may enter a junction.** First, by its signal: green or `Off` lets a car go; at amber and red it is held unless
   stopping needs more than 3 m/s² (`v² / 2d`). Then by room, for each lane led to, nearest car first, ties by id. The
   room is where the last car there will have stopped at 3 m/s², less its length; it is the whole lane when it is
   empty. Cars on a connector to it take their length and `min_gap_m` first. A car that does not fit is held, unless it
   cannot stop. The first car for an empty lane always fits, or a lane shorter than a car would block for ever.
6. **Who is in front.** Every one of these counts, and the hardest braking wins: the first car on the way ahead; where
   it is held; the end of the way drawn; each slower piece and bend ahead (step 7); and the next car for the same lane
   from beside it. A car in front hides none of the others. The last is measured by distance to the join: of two cars let into
   one lane, the one further off follows the nearer one. Braking for that is no harder than `comfort_decel_m_s2` while
   the join is further off than the car needs to stop at 3 m/s².
7. **How fast.** The Intelligent Driver Model with the car's `DriverParams`. The desired speed is the limit times
   `desired_speed_factor`, and on a connector no more than `sqrt(lateral_accel_mps2 × min_radius_m)`. A slower piece
   ahead is slowed for in time, as `LaneFollower::target` does it. Braking is never harder than 8 m/s². Speed never
   goes below 0. Multiply for powers; `sqrt` is the only function used.
8. **All at once.** Every car's acceleration comes from where all of them were when the tick began. Then all move.
   There is no clamp that keeps cars apart. If two overlap the model is wrong, and a test must say so.
9. **Putting a car on.** `insert` refuses: a lane that is not loaded or not a car lane; `s_m` shorter than the car or
   past the lane's end; a length not 1 to 25 m; a speed at which it cannot stop at 3 m/s² by the lane's end; a driver
   out of range; and a place without room. There is room when the car ahead is `min_gap_m` off and neither has to brake
   harder than 3 m/s², looking back over the ways of the cars behind.
10. Benches, budget table, docs.

**Tests.** In `tests/traffic.rs` unless it says otherwise. The controls marked *by hand* are done once by breaking the
code, and noted in **Built**.

| Test | Shows | Control |
|---|---|---|
| `a_write_reaches_only_a_loaded_junctions_slots` (`euc_nav_build`) | Slots are listed when a chunk comes, gone when it goes; a write elsewhere is dropped | The same write with the chunk loaded is read back |
| `the_revision_moves_with_the_chunks` (`euc_nav_build`) | Up on insert, replace and remove | Same after a signal or congestion write, a refused chunk, a remove of none |
| `a_connector_is_read_along_its_curve` (`euc_nav_build`) | Starts at the end of one lane, ends at the start of the next | A continuation gives none |
| `a_car_keeps_the_models_distance` | Behind a car at a steady 10 m/s, limit 13.9: a gap of 19.9 m within 2% | With `time_headway_s` 1.0 it is 14.0 m |
| `a_car_stops_at_red_and_goes_at_green` | Stands within 5 m before the line, never past it; moves within 1 s of green | All slots `Off`: it does not stop |
| `one_arm_at_a_time_has_green` | Over ten cycles never two arms green or amber; each arm gets its green | A game's plan with two arms swapped changes the order |
| `green_waits_for_an_empty_junction` | A car that stands in the junction holds every arm at red | Without it green comes after the pause |
| `a_full_street_does_not_block_the_one_that_crosses_it` | Cars at a dead end fill a street; none stands in the junction; the other street flows | By hand: without the room rule cars stand in it |
| `two_lanes_join_without_touching` | 40 cars from two lanes into one: no overlap, all get through | By hand: without the distance to the join they overlap |
| `ten_minutes_without_a_touch` | 150 cars on a closed grid of 16 junctions, 36,000 ticks: no overlap at any tick; no car stands longer than 150 s; every car turns 5 times | Signals never updated (`Off`): the same check finds overlaps |
| `a_car_that_turns_off_is_not_clipped` | One car turns, the next goes straight on: no overlap | By hand: a key for each connector and they overlap |
| `a_slow_bend_is_slowed_for` | At a connector's start no car is faster than its bend allows, by 0.5 m/s | A straight connector is taken at the limit |
| `a_street_that_unloads_takes_its_cars` | They are in `lost` once; the rest go on; with the street back, new cars drive it | Unloading a street with no cars loses none |
| `the_same_seed_gives_the_same_traffic` | Equal `state_hash` at each 600th tick, cars put on in the opposite order too | Another seed differs |
| `insert_refuses_what_cannot_be` | One case for each rule of step 9 | Beside each, the nearest case that is taken |
| `tests/traffic_alloc.rs` (no harness) | After a warm minute, 600 ticks of `Traffic::step` allocate nothing | An `insert` of a car more than before is counted |

The overlap check draws each car as a rectangle 1.8 m wide from its front back along its way. It looks at every pair
within 30 m. Cars in lanes beside each other must not count: check that first, with two that stand abreast.

**Bench.** In `tests/bench.rs`, ignored, with `euc_verify_harness::bench`, as in `euc_weather/tests/bench.rs`.

| Bench | Measures | Target | Hard limit |
|---|---|---|---|
| `bench_minimal_traffic` | One `TrafficFlow::step`, 150 cars, warm, on the grid of 16 junctions | 0.15 ms | 0.3 ms |
| `bench_signals` | One `TrafficController::update`, 2,025 junctions of four arms, warm, with the changes that fall due | 0.05 ms | 0.1 ms |

Average each over at least 1,000 ticks in a row, or a tick when nothing changes would be all it measures. The tick
after a revision change costs more; print it, and put it in the spec if it is over 0.5 ms. No entities are involved,
so no registered types are needed. If a hard limit is missed, stop and say so. Do not raise it.

**Settings.** None. How long a green lasts is a junction's plan, which is data. `pop.signal_actuation` and
`pop.signal_actuation_queue` stay not live until POP-19.

**Goldens.** None.

**Done when.** The tests above pass; the suites of `euc_nav`, `euc_nav_build`, `euc_nav_world` and `euc_population` pass
with `lane_block.txt` unchanged; both benches are inside their hard limits; `xtask check-deps`, `check-server`,
`check-settings`, `check-det-math`, `check-code-pins`, `check-feature-tests` and `budgets-sync` pass; and
`cargo run -p xtask -- ci --affected --test-jobs 4` is green.

**Review.** That `ten_minutes_without_a_touch` fails with the signals off. That nothing keeps cars apart but the model.
That a held car stays held. That no `HashMap`, closure or trait object is kept.

**Not in it.** Entities, the plugin, `KinematicPath` and the streamed graph (POP-13). Cars with bodies (POP-28), and cars that
see the player (POP-27). Lane changes (POP-15), and routes to a place (POP-23). Two arms at once and giving way without signals
(POP-16), longer greens, green waves and `force_phase` (POP-19), congestion (POP-20). Parking (POP-17). Making cars to meet the density
field (POP-11). Buses, bikes and trams. Slowing for a bend inside a lane: only connectors carry a radius.

**Limits to write down.** With no controller running, slots are `Off` and cars from two arms can meet. On a closed ring
of streets that is full to the last metre nothing can move, as in life; POP-11 must not fill it that far.

**Spec.** Task slicing step 2; "Traffic".

**Built (review).** As specified. The rulings are `reviews/next3-ruling.md`; the review is `reviews/pop02-review.md`.

Measured on the 4-core container this was built in: `bench_minimal_traffic` 0.022 ms (worst tick
0.14 ms), `bench_signals` 0.0016 ms (worst 0.15 ms, when all 2,025 junctions change in one tick). The
tick after a chunk came or went: 0.05 ms for the 150 cars, 2.1 ms for signals over 2,025 junctions,
which is in the module spec.

The review found one fault, which is fixed: a car looked for its line only when no car was in front of
it, so hurried drivers followed each other through a red light, or into a junction they could not leave,
and saw a bend too late. Step 6 now says that all of these count.

What was added to the text above, or read more closely:

- **A car that waits in vain draws again.** One that has stood 2 s at a green light for want of room
  draws another way (`PATIENCE_S`). Cars keep the way they drew, so four streets round a block that are
  each full of cars for the next one wait on each other for ever, though the town is half empty. That
  happened: 100 cars of mixed drivers on the test grid all stood still after 16 minutes, with no car in
  a junction. With the second draw they drive on (`cars_that_wait_for_each_other_find_another_way`).
- **A held car brakes as much as the stop needs.** The model with a driver's own numbers can brake too
  late for a line: its braking grows to `comfort_decel_m_s2`, which may be 9, and past 3 m/s² the car
  would count as one that cannot stop, and run the red light. For a line a driver plans for 2 m/s² at
  most, and brakes `v² / 2d` once that is more. For a car ahead a driver plans for 6 m/s² at most, as
  braking is never harder than 8.
- **Room is for the car, its `min_gap_m` and 1 m.** The model creeps up to its last standing distance,
  so without the metre a tail stays in the junction by a few centimetres and holds every arm at red.
  A street's room runs on through its continuations, or a cell edge just behind a junction would shut it.
- **A car decides about the junctions within four times the distance its driver wants to a standing
  car**, which is always further than it needs to stop, and not about the ones past that.
- **A dead end can be made by the roads.** Where a street of two lanes each way only turns a corner into
  one of one lane, the road cook gives one of its lanes no way out. Cars stand there, in `at_end`, until
  POP-15 lets them change lanes. The test grid has no such corner.
- **A new junction starts at red** and gives green in the same update if it is empty, so a chunk swapped
  for one with other arms does not give green over cars that are in the junction.
- `set_plan` on a junction that is loaded checks the plan against its arms at once, by the rule for one
  that loads.
- A car's body may cover twelve pieces of road behind its front; what lies past them is forgotten.

Tests beyond the table: `drivers_of_every_kind_do_not_touch` (100 cars of 3 to 15 m with drivers from
the whole of every range, five minutes), `the_check_sees_a_touch_and_not_two_abreast`,
`a_plan_is_kept_and_checked`, `a_lone_arm_stays_green`, `a_line_of_cars_stops_at_red`,
`a_line_of_cars_stops_for_a_full_street`, and the one named above. The two about a line of cars, and
`a_slow_bend_is_slowed_for` with a car in front, fail on the code before the review.

Controls done by hand, each by breaking the code once: without the room rule a car stands in the
junction (tick 3,217); without the distance to the join two cars touch where the lanes meet; with a
key for each connector the car behind drives into one that turns off; without the second draw none of
44 cars leaves the full block.

Person check: none of its own. A person first sees these cars with POP-13.

### POP-03 Virtual store and coarse simulation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-01, NAV-06 | done |

**Goal.** Off-screen population exists as data. A `VirtualAgentStore` holds every member of the
city that has no entity: its stable `AgentId`, kind, archetype, seed, tier, flags, position,
current activity and motion, indexed by id and by leaf cell. A `VirtualSim` advances the
records on the fixed tick: agents within `pop.tier_distances_m.virtual_near` of a source are
stepped at `pop.virtual_hz_near` (1 Hz) and move along coarse routes; the rest are stepped at
`pop.virtual_hz_far` (0.1 Hz) and only check whether their activity or trip has ended, jumping
to the destination when the modelled ETA has passed. Each agent is stepped on its own slot of a
timing wheel, so the work per tick is spread evenly. What an agent does next comes from a
`VirtualPlanner` (a game's or schedules' — POP-08); routes come from a `CoarseRouter`, with
a `LaneRouter` over navigation's `LaneGraph` for vehicles and pedestrians where lanes are
loaded, cached per (kind, origin tile, destination tile) and shared. The result is the same for
the same seed and inputs at any worker count. Nothing spawns (POP-04) and no traffic model runs
(POP-02); both sit on this store.

**Read first.** Module spec: What to build items 6 to 8, "Fidelity tiers", "Data flow per tick"
(the `Virtual` set), "Virtual simulation", the API sketch (Identity and tiers, Virtual agents),
Memory, invariants 1 and 6, POP-D1, POP-D3 and POP-D5. This build spec's POP-01. `Rng`,
`HashRng` and `mix64` in `euc_math/src/lib.rs`; `JobSystem::parallel_chunks_mut` in
`euc_kernel/src/scope.rs`; `LaneGraph::route`, `nearest_lane` and `LaneCost` in
`euc_nav/src/lane.rs`, `LaneRoute` in `euc_nav/src/lane_follow.rs`; navigation spec's
Integration points (population) and NAV-D7.

**Change.**
- `euc_population`: `src/agent.rs` (ids, tiers, flags, the logical `VirtualAgent`), `src/route.rs`
  (`CoarsePoint`, `CoarseRouter`, `RouteCache`), `src/lane_router.rs` (`LaneRouter`),
  `src/store.rs` (`VirtualAgentStore`), `src/virtual_sim.rs` (`VirtualSim`, `VirtualPlanner`),
  `src/lib.rs`, `tests/virtual_sim.rs`, `tests/virtual_alloc.rs` (no harness), `AGENT.md`.
- Dependencies `euc_kernel` (L0, the job system) and `euc_nav` (a peer at L3);
  dev-dependency `euc_nav_build` (the lane router test cooks a road).
- `layers.ron`: the peer edge `("euc_population", "euc_nav")`, which both specs name (population:
  Depends on, Integration points; navigation: Used by, Integration points, NAV-D7). Traffic
  (POP-02) needs the same edge for signals.
- Module spec Implementation status, this WP, `progress.md` row and section 31.

**API.**

```rust
// agent
pub struct AgentId(pub u64);                 // stable across tiers, saves and network
pub enum PopTier { Active, Reduced, Minimal, Virtual }
pub struct ActivityRef(pub u32);             // opaque: a game's or POP-08's activity
impl ActivityRef { pub const NONE: ActivityRef; }
pub struct VirtualFlags(pub u8);             // NOTABLE, ON_DUTY, IN_INCIDENT, PARKED
pub struct RouteId(pub u32);                 // a shared route in the store's RouteCache
pub enum VirtualMotion {
    Dwell { until_tick: u64 },               // at its activity
    Travel { from: WorldPos, to: WorldPos, depart_tick: u64, arrive_tick: u64,
             dwell_ticks: u64, route: Option<RouteId> },
}
pub struct VirtualAgent { pub id: AgentId, pub kind: AgentKind, pub archetype: ArchetypeId,
    pub seed: u64, pub tier: PopTier, pub flags: VirtualFlags, pub pos: WorldPos,
    pub activity: ActivityRef, pub cursor: u32, pub motion: VirtualMotion }
impl VirtualAgent {
    /// A dwelling agent at `pos` with the seed `agent_seed(world_seed, id)`.
    pub fn new(id: AgentId, kind: AgentKind, archetype: ArchetypeId, world_seed: u64,
        pos: WorldPos, activity: ActivityRef, until_tick: u64) -> Self;
}
pub fn agent_seed(world_seed: u64, id: AgentId) -> u64;

// route
pub struct CoarsePoint { pub pos: WorldPos, pub t_s: f32 }   // time from the route's start
pub trait CoarseRouter {
    /// A route for `kind` from `from` to `to` into `out` (cleared first), at least two points
    /// with times rising from 0; false when there is none.
    fn route(&mut self, kind: AgentKind, from: WorldPos, to: WorldPos,
        out: &mut Vec<CoarsePoint>) -> bool;
}
pub struct NoRouter;                          // every trip is direct
pub struct RouteCache { /* routes by (kind, from tile, to tile), reference counted */ }
impl RouteCache {
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn points(&self, id: RouteId) -> Option<&[CoarsePoint]>;
    pub fn refs(&self, id: RouteId) -> u32;
    pub fn duration_s(&self, id: RouteId) -> f32;
}

// lane_router
pub struct LaneRouter<'a> { /* graph, vehicle and pedestrian costs, point spacing */ }
impl<'a> LaneRouter<'a> {
    pub fn new(graph: &'a LaneGraph) -> Self;   // cars on car and bus lanes, people on sidewalks
    pub fn with_costs(graph: &'a LaneGraph, vehicle: LaneCost, pedestrian: LaneCost) -> Self;
}
impl CoarseRouter for LaneRouter<'_> { /* nearest lanes, LaneGraph::route, thinned points */ }

// store
pub struct VirtualAgentStore { /* SoA columns by slot, id and cell indexes, RouteCache */ }
impl VirtualAgentStore {
    pub fn new(grid: GridDesc) -> Self;
    pub fn insert(&mut self, agent: VirtualAgent) -> Result<(), PopulationError>;
    pub fn remove(&mut self, id: AgentId) -> Option<VirtualAgent>;
    pub fn get(&self, id: AgentId) -> Option<VirtualAgent>;
    pub fn contains(&self, id: AgentId) -> bool;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn ids(&self) -> impl Iterator<Item = AgentId> + '_;              // ascending
    pub fn in_cell(&self, cell: CellId) -> impl Iterator<Item = AgentId> + '_; // ascending
    pub fn mark_notable(&mut self, id: AgentId) -> bool;
    pub fn set_tier(&mut self, id: AgentId, tier: PopTier) -> bool;
    /// Where the agent is at `tick`: along its route or trip, or where it dwells.
    pub fn position_at(&self, id: AgentId, tick: u64) -> Option<WorldPos>;
    /// The band of the agent's last virtual step.
    pub fn band(&self, id: AgentId) -> Option<VirtualBand>;
    pub fn routes(&self) -> &RouteCache;
    /// A hash of every record in id order (routes by their points), for determinism checks.
    pub fn state_hash(&self) -> u64;
}

// virtual_sim
pub struct Errand { pub activity: ActivityRef, pub destination: WorldPos, pub dwell_s: f32 }
pub trait VirtualPlanner: Sync {
    /// What an agent whose activity has ended does next. `rng` is the agent's own stream for
    /// its cursor, so the choice does not depend on which agents are stepped with it.
    fn next_errand(&self, agent: &VirtualAgent, rng: &mut Rng) -> Errand;
}
pub struct VirtualSimConfig { pub tick_hz: u32, pub near_hz: f32, pub far_hz: f32,
    pub near_radius_m: f64, pub routes_per_tick: u32, pub walk_speed_mps: f32,
    pub drive_speed_mps: f32, pub detour_factor: f32 }
pub enum VirtualBand { Near, Far }
pub struct VirtualStats { pub stepped_near: u32, pub stepped_far: u32, pub live: u32,
    pub errands: u32, pub arrivals: u32, pub routed: u32, pub routes_built: u32, pub direct: u32 }
pub struct VirtualSim { /* config, timing wheel, scratch */ }
impl VirtualSim {
    pub fn new(config: VirtualSimConfig) -> Result<Self, PopulationError>;
    pub fn config(&self) -> &VirtualSimConfig;
    /// Steps the agents due at `tick` (every tick since the last step, at most one wheel turn).
    pub fn step(&mut self, tick: u64, sources: &[WorldPos], store: &mut VirtualAgentStore,
        planner: &impl VirtualPlanner, router: &mut impl CoarseRouter, jobs: Option<&JobSystem>);
    pub fn periods(&self) -> (u64, u64);                // near and far, in ticks
    pub fn stats(&self) -> VirtualStats;                 // of the last step
}
```

`PopulationError` gains `DuplicateAgent(AgentId)`. `VirtualAgentStore` and `VirtualSim` are ECS
resources for the plugin POP-04 adds.

**Steps.**
1. **Ids and records.** `AgentId` is a `u64` the caller chooses (POP-04 hands them out; POP-08
   regenerates non-notable agents with the same ids from seeds, POP-D5). `agent_seed` mixes the
   world seed and the id, so an agent's appearance and schedule do not depend on when it was
   made. Times are fixed-tick numbers, so a trip's progress is exact.
2. **Store.** Columns by slot with a free list; `BTreeMap<AgentId, slot>` for lookups and id
   order; per leaf cell (slab 0) a list of slots in id order, updated when an agent's stored
   position crosses a cell edge (empty lists are kept, so a warm city does not allocate).
   Removing an agent releases its route. A slot carries a generation, so the sim's wheel drops
   entries for agents that went. Insert refuses an id already present and a non-finite position.
3. **Routes.** A trip in the near band asks the router once per (kind, origin spawn tile,
   destination spawn tile); agents with the same key share the cached points, counted by
   reference, and a route nobody uses is freed (its vector kept for the next). The agent snaps
   to the route's ends (at most a tile away, out of every player's sight, since virtual agents
   are beyond the minimal tier). At most `routes_per_tick` routes are built a tick; trips past
   that, trips in the far band and trips the router refuses go direct: a straight line at
   `walk_speed_mps` or `drive_speed_mps` stretched by `detour_factor`.
4. **`LaneRouter`.** Nearest lane of the kind's mask to each end (vehicles: car and bus;
   pedestrians: sidewalk), `LaneGraph::route`, and the path's points thinned to one every 20 m
   at least, timed at each point's speed limit. It works where lanes are loaded; elsewhere
   trips go direct. Population still does not pathfind (invariant 6).
5. **Timing wheel.** Periods in ticks: `round(tick_hz / near_hz)` and `round(tick_hz / far_hz)`
   (at least the near period); the wheel has one bucket per tick of the far period. A new agent
   is first due within one near period, at a phase from its id, so a city made in one tick
   spreads over the wheel. After each step an agent is due one period later by its band, which
   is set by its ground distance to the nearest source at that step. A step catches up over
   every tick since the last, at most one turn of the wheel.
6. **Step.** The due agents, sorted by id, are stepped in two passes. Parallel (job chunks, or
   inline without a job system): each agent's next state from its record, the tick, its band
   and the planner, with an `Rng` stream from its seed and cursor; a dwell that ended asks the
   planner for an errand, a trip whose arrival passed puts the agent at its destination and
   starts its dwell, at most eight such changes a step. Serial, in id order: route requests
   (budget, cache), writes into the store, cell moves and rescheduling. Agents in a live tier
   are only rescheduled: their entity owns them (POP-04).
7. **No allocation once warm** with direct trips: scratch vectors, wheel buckets and cell lists
   keep their capacity.

**Tests.** In `src/store.rs`: `insert_get_remove_round_trip`, `insert_refuses_duplicates_and_bad_positions`,
`cells_list_their_agents_in_id_order`, `position_follows_the_trip_and_its_route`,
`removing_an_agent_frees_its_route`. In `src/route.rs`: `routes_are_shared_by_key_and_freed_when_unused`.
In `src/lane_router.rs`: `lane_router_follows_the_road` (a cooked two-way road with sidewalks:
car route along the road, pedestrian route on the sidewalk, no route off the network, times
rising at the speed limit). In `src/virtual_sim.rs`: `config_refuses_bad_rates`,
`periods_follow_the_rates`. In `tests/virtual_sim.rs`: `near_agents_step_at_1_hz_and_far_agents_at_0_1_hz`
(exact step counts per agent over 60 s), `bands_follow_the_sources`,
`far_agents_jump_to_their_destination_when_the_eta_passes`,
`near_agents_move_along_their_routes`, `route_budget_sends_the_rest_direct`,
`live_tiers_are_left_alone`, `removed_and_reinserted_agents_are_stepped_once`,
`virtual_sim_is_deterministic_across_worker_counts` (the gate: 2,000 agents, 10,000 ticks, a
moving source, a grid router; inline, two and five workers and the shuffle mode give the same
`state_hash` at every 1,000th tick; another seed gives another). `tests/virtual_alloc.rs`: a warm
step allocates nothing.

**Settings.** None become live: `pop.virtual_hz_near`, `pop.virtual_hz_far` and
`pop.tier_distances_m.virtual_near` reach `VirtualSimConfig` once the plugin reads them (POP-04).

**Done when.** `cargo test -p euc_population`; `cargo run -p xtask -- check-deps`, `check-server`,
`check-settings`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.** No `HashMap` or `HashSet`; no wall clock; randomness only from per-agent seeded
streams. The determinism test fails if the result depends on the worker count or job order.
Virtual agents get no entity and no `Brain` (invariant 1). The step never pathfinds itself.


**Built (review).** As above, with every listed test, on branch `claude/p4-pop-tiers`.
Provisional on: POP-01 (review) and NAV-06 (review; `LaneRouter` reads `LaneGraph::route` and
`nearest_lane`), carrying their person checks. Choices made here, for a person to confirm:
- **The caller chooses `AgentId`s** (a `u64`); the store refuses duplicates. POP-04 hands ids
  out and POP-08 regenerates non-notable agents under the same ids, so the store does not mint
  them. `AgentId` is not `Reflect` (reflection has no `u64`); the logical `VirtualAgent` and
  `VirtualMotion` are plain data for now.
- **Times are fixed-tick numbers** and a trip's place follows from its depart and arrive ticks,
  so a far agent checked every 10 s is exactly where a 1 Hz agent would be, and arrivals and
  errands are timed from when the dwell or trip ended, not from when the step noticed.
  `MAX_CHANGES_PER_STEP` (8) bounds how many ends one step catches up on.
- **A timing wheel**, one bucket per tick of the far period, with entries stamped by slot
  generation: per-tick work is the due agents only, a removed agent's entry is dropped, and new
  agents are spread over their first near period by a hash of the id. The band (near within
  `near_radius_m` of any source, ground distance) is decided at each step, so an agent that a
  source approaches turns near within one far period (10 s): at 1.5 km that leaves 1.1 km before
  the minimal tier, enough for 110 m/s.
- **Planner and router are traits** the caller supplies: `VirtualPlanner` (errands, `Sync`, called
  in parallel with the agent's own `Rng` stream from seed and cursor) stands in for schedules and
  places (POP-08); `CoarseRouter` keeps pathfinding in navigation (invariant 6). `LaneRouter`
  routes vehicles on car and bus lanes and pedestrians on sidewalks where lanes are loaded, timed
  at the limits (pedestrians at 1.4 m/s at most) and thinned to points 20 m apart.
- **Routes are cached per (kind, origin spawn tile, destination spawn tile)** and shared by
  reference count, not stored per agent: a route's points cost one copy however many agents take
  it. The agent snaps to the route's ends (at most a tile away, never in sight: virtual agents are
  past the minimal tier). The module spec's per-(district, district) cache is coarser than a
  route can be; the tile key keeps routes true. At most `routes_per_tick` (4) are built a tick;
  far trips, trips past the budget and trips with no route go direct: straight distance × 1.3 at
  10 m/s driving or 1.4 m/s walking (`VirtualSimConfig` fields; not settings, since they model
  a city, not a player choice).
- **Two passes for determinism at any worker count:** per-agent outcomes in job chunks of 64
  (pure: record, tick, band, planner), then routes, writes, cell moves and rescheduling in id
  order. `euc_kernel`'s `JobSystem` is optional; without it the same code runs inline.
- **The store keeps live agents' records** (`set_tier`); the sim only reschedules them at the
  far rate, so a demoted agent resumes from its record. POP-04 writes the record back on demotion.
- **New dependencies:** `euc_kernel` (L0) and `euc_nav` (an L3 peer: the edge
  `("euc_population", "euc_nav")` in `layers.ron`, which traffic also needs);
  `euc_nav_build` as a dev-dependency only.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): met, the architect sign-off below, reviews/done-sweep/batch30-ruling.md Q7. The architect's approval for the `engine/layers.ron` peer edge
  `("euc_population", "euc_nav")`, a protected area.
- Person check (delegated, Decision Maker, 2026-11-28): decided as built, reviews/done-sweep/batch30-ruling.md P4. The choices above, chiefly routes cached by tile pair with agents snapping to
  their ends, far agents moving on a straight line between checks, and the direct-trip speeds.
- Not built: schedules, places and
  home/work (POP-08), notable-agent memory (POP-08), the 64-byte SoA record (POP-09; a record is
  about 180 bytes with its indexes now), re-routing a near trip that started direct, and a plugin that runs the
  sim and reads `pop.virtual_hz_near`, `pop.virtual_hz_far` and
  `pop.tier_distances_m.virtual_near` (POP-04).
- The eucalyptus MCP server did not connect in this container, so the board was not updated.
  cargo-deny and Miri are not installed there; the gate ran with `--allow-missing deny`.

**Spec.** Task slicing step 3.

Architect sign-off (delegated, Decision Maker, 2026-11-28, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `engine/layers.ron` `("euc_population", "euc_nav")` (dc8d1c43), approved, reviews/done-sweep/retro-b30-prs.md POP-03.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 5; the choices decided as built (P4); record `reviews/done-sweep/POP-03.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### POP-04 Spawning, tiers and hysteresis

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-03 | done |

**Goal.** A virtual agent that comes within `pop.tier_distances_m.minimal` of a source becomes
an entity, and a live agent that goes beyond it becomes a record again, keeping its `AgentId`,
seed, position, activity and trip. Between Active, Reduced and Minimal a live agent changes tier
on its `PopulationMember` component. Changes follow the module spec's rules: a 20 % distance
band and a 2 s dwell stop thrashing at a boundary; an agent in some source's view is held one
tier higher and is never despawned; promotion happens only out of every view and past
`pop.min_spawn_dist_m.on_foot`; at most `pop.spawns_per_tick` promotions (nearest first) and
`pop.despawns_per_tick` demotions (farthest first) a tick. A `PopulationPlugin` puts the store,
the virtual simulation and the tier manager on the fixed tick and reads their settings. What a
live agent is (a character, a car, a brain) is the game's: hooks add its components. Creating new
agents to meet the density field's targets is split out as POP-11.

**Read first.** Module spec: What to build items 5 and 6, "Fidelity tiers", "Data flow per
tick", "Density and spawning" (spawn and despawn rules), the API sketch (Identity and tiers,
`PopulationMember`), invariants 1 and 2, POP-D1 and POP-D6; Testing (hysteresis and the
promote/demote integration rows). This build spec's POP-03. `World`, `CommandBuffer` and
`Component` in `euc_ecs/src/lib.rs`; `EnginePlugin`, `FramePhase` and `PhaseContext` in
`euc_kernel/src/lib.rs`; `euc_weather/src/plugin.rs` (a tick plugin that reads settings);
`population.settings.ron`.

**Change.**
- `euc_population`: `src/tiers.rs` (new: the pure tier rules and planner), `src/member.rs` (new:
  components, hooks, the live set), `src/plugin.rs` (new: `population_tick`, the plugin),
  `src/store.rs` (tier ticks, promote and demote; a demoted agent is scheduled afresh, so it
  is stepped again within its near period), `src/lib.rs`, `tests/tiers.rs` (new), `AGENT.md`.
- `population.settings.ron`: `live: true` on the keys the plugin reads.
- Module spec Implementation status, this WP and POP-11, `progress.md` row and section 31.
- No new crate or layer edge.

**API.**

```rust
// tiers
pub struct TierDistances { pub active_m: f64, pub reduced_m: f64, pub minimal_m: f64 }
pub struct TierRules { pub distances: TierDistances, pub band: f64 /* 0.2 */,
    pub dwell_ticks: u64 /* 2 s */, pub min_spawn_m: f64, pub spawns_per_tick: u32,
    pub despawns_per_tick: u32 }
impl TierRules { pub fn validate(&self) -> Result<(), PopulationError>; }
pub struct ViewCone { pub forward: Vec3, pub half_angle_rad: f32, pub range_m: f64 }
impl ViewCone {
    /// A camera's cone: half its horizontal field of view plus the spec's 10° margin.
    pub fn from_fov(forward: Vec3, horizontal_fov_rad: f32, range_m: f64) -> Self;
    pub fn sees(&self, eye: WorldPos, pos: WorldPos) -> bool;
}
pub struct TierSource { pub pos: WorldPos, pub view: Option<ViewCone> }
/// The tier for `distance` from an agent now at `current`, with the band, and one tier higher
/// in view (so never virtual in view).
pub fn tier_for(distance: f64, current: PopTier, visible: bool, rules: &TierRules) -> PopTier;
pub struct LiveView { pub id: AgentId, pub pos: WorldPos, pub tier: PopTier, pub since_tick: u64 }
pub struct TierChange { pub id: AgentId, pub from: PopTier, pub to: PopTier,
    pub pos: WorldPos, pub distance_m: f64, pub visible: bool }
pub struct TierPlan { pub promote: Vec<TierChange>, pub retier: Vec<TierChange>,
    pub demote: Vec<TierChange>, pub held_in_view: u32, pub deferred: u32,
    pub seen: Vec<AgentId> }
pub struct TierPlanner { /* scratch */ }
impl TierPlanner {
    pub fn plan(&mut self, tick: u64, sources: &[TierSource], rules: &TierRules,
        store: &VirtualAgentStore, live: &[LiveView]) -> &TierPlan;
}

// store
impl VirtualAgentStore {
    pub fn set_tier(&mut self, id: AgentId, tier: PopTier, tick: u64) -> bool; // records the tick
    pub fn tier_since(&self, id: AgentId) -> Option<u64>;  // none: never changed (no dwell)
    /// Out of the virtual tier: the record keeps the agent's place at `tick` and its trip.
    pub fn promote(&mut self, id: AgentId, tier: PopTier, tick: u64) -> Option<VirtualAgent>;
    /// Back to the virtual tier at the live agent's position and activity; a trip under way
    /// carries on from there to its destination by its arrival tick, direct.
    pub fn demote(&mut self, id: AgentId, pos: WorldPos, activity: ActivityRef, tick: u64) -> bool;
}

// member
pub struct PopulationMember { pub id: AgentId, pub kind: AgentKind, pub tier: PopTier,
    pub archetype: ArchetypeId, pub notable: bool, pub appearance_seed: u64,
    pub activity: ActivityRef, pub last_seen_tick: u64 }      // Component
pub struct MemberPose { pub pos: WorldPos }   // Component: whatever moves the entity writes it
pub trait MemberHooks: Send + Sync {
    /// Adds the game's components to a member's new entity (its body, a brain, a vehicle).
    fn spawned(&self, world: &mut World, entity: Entity, member: &PopulationMember, pos: WorldPos) {}
    /// After the member's tier changed between live tiers (brain LOD, crowd impostor).
    fn tier_changed(&self, world: &mut World, entity: Entity, member: &PopulationMember) {}
    /// Before the member's entity is despawned on demotion.
    fn despawning(&self, world: &mut World, entity: Entity, member: &PopulationMember) {}
}
pub struct NoHooks;                           // adds nothing
pub struct LiveMembers { /* AgentId → Entity, ordered */ }  // Resource
impl LiveMembers {
    pub fn entity(&self, id: AgentId) -> Option<Entity>;
    pub fn len(&self) -> usize;
    pub fn iter(&self) -> impl Iterator<Item = (AgentId, Entity)> + '_;
}

// plugin
pub struct PopulationSources(pub Vec<TierSource>);           // Resource: a game writes it
pub struct PopulationConfig { pub tiers: TierRules, pub virtual_sim: VirtualSimConfig }
impl PopulationConfig {
    pub fn from_settings(values: &Resolved, tick_hz: u32) -> Result<Self, PopulationError>;
}
pub struct PopulationDriver { /* planner, hooks */ }          // Resource
pub struct PopulationTiers { pub rules: TierRules, /* planner */ } // Resource
impl PopulationDriver {
    pub fn new(planner: impl VirtualPlanner + Send + 'static, hooks: impl MemberHooks + 'static) -> Self;
}
pub struct PopulationStats { pub virtual_step: VirtualStats, pub promoted: u32, pub retiered: u32,
    pub demoted: u32, pub held_in_view: u32, pub deferred: u32, pub lost: u32 } // Resource
pub fn install_population(world: &mut World, grid: GridDesc, config: PopulationConfig,
    driver: PopulationDriver) -> Result<(), PopulationError>;
/// One fixed tick: the virtual step, then tier changes through a command buffer.
pub fn population_tick(world: &mut World, tick: u64, router: &mut impl CoarseRouter,
    jobs: Option<&JobSystem>);
pub struct PopulationPlugin { /* world, grid, config, driver */ }
impl EnginePlugin for PopulationPlugin { /* FramePhase::Tick at POPULATION_TICK_ORDER */ }
```

**Steps.**
1. **Tier rules.** `tier_for`: the tier the distance gives (Active below `active_m`, Reduced below
   `reduced_m`, Minimal below `minimal_m`, else Virtual); a move to a higher tier happens at the
   threshold, a move to a lower one only once the distance passes the threshold × (1 + band).
   In view the result is one tier higher, so an agent in view is never made virtual. Distances
   are on the ground plane to the nearest source.
2. **Plan.** Live agents: the tier `tier_for` gives, kept until `dwell_ticks` have passed since
   its last change; a change to Virtual is a demotion, others a retier. Virtual agents: those in
   the leaf cells within `minimal_m` plus one leaf of a source (from the store's cell lists), at
   their place at this tick, whose tier would be live, that no source sees, past `min_spawn_m`
   from every source, and whose dwell has passed. Promotions sorted by (distance, id) and capped,
   demotions by (distance descending, id) and capped; what the caps hold back is counted as
   deferred and comes next tick. All in id order otherwise, so the plan is deterministic.
3. **Store.** A tier tick per record. `promote` freezes the record at the agent's place at the
   tick (its trip stays, so a demotion soon after can carry on); `demote` writes the live pose
   and activity back, keeps a dwell's end, turns a trip under way into a direct trip from the
   pose to the same destination arriving at the same tick (at least one tick on), and releases
   its route. The store asks the simulation to step a demoted agent within one near period.
4. **ECS.** `population_tick` takes the store, simulation, planner and driver out of the world,
   steps the virtual simulation (sources' positions), reads each live member's `MemberPose`,
   plans, and applies through one `CommandBuffer`: a promotion spawns an entity with
   `PopulationMember` and `MemberPose` and calls `spawned`; a retier rewrites the component and
   calls `tier_changed`; a demotion calls `despawning` and despawns. A live member whose entity
   is gone (killed by gameplay) leaves the store, unless it is notable: then it goes back to
   virtual at its last pose (consistency rule). `last_seen_tick` is set while any source sees it.
5. **Plugin.** `PopulationConfig::from_settings` reads `pop.tier_distances_m.{active, reduced,
   minimal, virtual_near}`, `pop.virtual_hz_near`, `pop.virtual_hz_far`, `pop.spawns_per_tick`,
   `pop.despawns_per_tick` and `pop.min_spawn_dist_m.on_foot`, refusing values out of range;
   those keys become live. The plugin installs the resources and calls `population_tick` once a
   fixed tick in `FramePhase::Tick`, after weather, with no router (trips direct): a game that
   routes on lanes calls `population_tick` itself with a `LaneRouter`.

**Tests.** In `src/tiers.rs`: `tier_follows_distance_with_a_band`, `in_view_is_one_tier_higher`,
`rules_refuse_bad_values`, `view_cones_see_inside_their_angle_and_range`. In `src/store.rs`:
`promote_and_demote_keep_the_record`. In `src/plugin.rs`: `config_reads_the_settings`.
In `tests/tiers.rs` (on a `World`, no app): `promote_then_demote_keeps_id_position_and_activity`
(the gate: exact), `a_trip_continues_across_promotion_and_demotion`,
`hysteresis_holds_inside_the_band_and_for_the_dwell` (zero flips while the distance moves inside
the band for 10 s), `spawns_happen_out_of_view_and_past_the_minimum_distance`,
`agents_in_view_are_never_despawned`, `caps_take_the_nearest_promotions_and_farthest_demotions`,
`a_killed_member_leaves_unless_notable`, `the_plugin_runs_population_on_the_tick`.

**Settings.** Live: the nine keys of step 5. `pop.min_spawn_dist_m.vehicle` (ahead of fast
vehicles) waits for POP-11's look-ahead, and `pop.density_scale` for POP-11's spawning.

**Done when.** `cargo test -p euc_population`; `cargo run -p xtask -- check-deps`, `check-server`,
`check-settings`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.** No promotion inside any view cone or within `min_spawn_m`; no despawn of an agent in
view. A member keeps its `AgentId` and seed across every change. Virtual agents get no entity
(invariant 1). No hash-ordered container; the plan does not depend on query or insertion order.


**Built (review).** As above, with every listed test, on branch `claude/p4-pop-tiers`.
Provisional on: POP-03 (done), carrying its person checks (the `euc_nav` peer edge; route
caching). Choices made here, for a person to confirm:
- **Split.** POP-04 moves existing agents between tiers; making new agents to meet the density
  field's targets (spawn points, deficits per tile, `pop.density_scale`, the vehicle look-ahead)
  is POP-11, an outline, since it needs traffic's lane slots (POP-02) and is a second reviewable
  piece of the same size.
- **Hysteresis** is asymmetric: up a tier at the threshold, down only past threshold × 1.2, and
  2 s between any two changes of one agent. A record that has never changed tier has no dwell to
  wait out, so a city made at load comes alive on the first tick.
- **Views are cones** (`ViewCone`: a direction, half the horizontal field of view plus the
  spec's 10°, and a range) on `TierSource`, not render frusta: population stays free of
  rendering and runs on a server, where a source has no view. Occlusion (cell PVS) is left to
  POP-11. In view an agent is held one tier higher, so it is never despawned; an agent in view is
  never promoted either (spawns out of view only, POP-D6), which leaves a virtual agent walking
  into view at 400 m unseen until it leaves the view: the price of zero pop-in.
- **What a live agent is belongs to the game**: population spawns an entity with
  `PopulationMember` and `MemberPose` and calls `MemberHooks::spawned` (body, brain, vehicle);
  `tier_changed` and `despawning` likewise. `MemberPose` is population's own position component,
  since no engine-wide transform component sits at or below L3; whatever moves the entity keeps it
  current, and demotion writes it back. `PopulationMember` is not `Reflect` (`AgentId` is a
  `u64`).
- **Promotion freezes the record but keeps its trip**; demotion turns a trip under way into a
  direct trip from the live pose to the same destination arriving at the same tick, so intent
  and timing survive a round trip through the live tiers. The record's activity follows the
  member's, so a brain that changes it changes what the virtual agent carries on with.
- **A live member whose entity is gone** (gameplay killed it) leaves the store, unless notable:
  then it goes back to virtual at its record (consistency rule).
- **One command buffer** carries the tick's spawns, tier changes and despawns, applied after
  population's resources are back in the world; population takes its resources out of the world
  for the tick rather than adding systems to the ECS schedule (ECS is changing elsewhere).
- **The plugin** runs at `POPULATION_TICK_ORDER` (-40: after weather, before netcode) with no
  router; a game that wants lane routes calls `population_tick` itself with a `LaneRouter`, since
  the streamed lane graph lives in `euc_nav_world`, which population does not link. The dwell is
  two seconds of the app's tick rate.
- **Live settings:** the nine keys of step 5.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): decided as built, reviews/done-sweep/batch30-ruling.md P4. The choices above, chiefly cones instead of frusta, "never promoted in view",
  `MemberPose` as population's position component, and the plugin running without lane routes.
- Not built: density-driven spawning and despawning (POP-11), occlusion, the vehicle look-ahead
  (`pop.min_spawn_dist_m.vehicle`), `SpawnBudget` presets (`pop.budget_preset`), staggering the
  candidate scan for very dense cities (it visits the agents in the cells within the minimal
  distance plus a leaf of each source every tick), and replication of `PopulationMember`.
- The eucalyptus MCP server did not connect in this container, so the board was not updated.
  cargo-deny and Miri are not installed there; the gate ran with `--allow-missing deny`.

**Spec.** Task slicing step 4.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 6; the choices decided as built (P4); filing: POP-12, view cones through `det::cos` (F2); record `reviews/done-sweep/POP-04.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### POP-05 Agent surface and heatmaps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-04 | done |

**Goal.** An agent can put population in a headless session, drive it and read it, with no
renderer and no game: a generated city of districts and virtual agents, sources that bring
agents alive and send them back, and the density field's targets against what is actually
there, per spawn tile and as a heatmap (a grid of values per tile, a PNG on request). The
tools follow the `env_*` (WTHR-08) and `world_*` (WPART-21) surfaces: a module-owned surface
over a host's sessions behind a `tools` feature, registered by `euc_engine_mcp`.

**Read first.** Module spec: "Agent surface", What to build items 3 and 22, "Density and
spawning", "Fidelity tiers", Invariants. This build spec's POP-01, POP-03, POP-04 and POP-10
(what exists). `euc_weather/src/agent_surface.rs` and its tests (the pattern for a surface
over sessions), `euc_world_cook/src/agent_surface.rs` (a generated world in a session),
`euc_agent_surface` (`AgentSurface`, `ToolDesc`, `session`, `Image`, `check_contract`),
`euc_population`'s `plugin.rs`, `density.rs`, `store.rs` and `tiers.rs`, and the catalogue
command in `euc_engine_mcp_client`.

**Change.**
- `euc_population`: `src/agent_surface.rs` (new, feature `tools`), `src/lib.rs`, `Cargo.toml`
  (the `tools` feature with optional `euc_agent_surface` and `serde_json`; both as dev
  dependencies; the `agent_surface` test needs the feature), `tests/agent_surface.rs` (new),
  `AGENT.md`.
- `euc_engine_mcp`: `Cargo.toml`, the registration in `src/lib.rs`, `tests/pop.rs` (new).
  `euc_engine_mcp_client`: `catalogue.json`. `docs/agents.md`: the `pop` rows.
- Module spec Implementation status, this WP, `progress.md` row and section 31.
- No new crate, no new layer edge (`euc_agent_surface` is L0), no setting.

**API.**

```rust
// euc_population, feature `tools`
pub struct PopSurface { /* a host's sessions */ }
impl PopSurface { pub fn new(sessions: Arc<dyn SessionAccess>) -> Self; }
pub const POP_INVARIANTS: [&str; 6];
pub const MAX_CITY_CELLS: u64;     // 64 leaf cells a side
pub const MAX_SETUP_AGENTS: u64;   // 100,000
pub const MAX_HEATMAP_TILES: u64;  // 16,384 (128 × 128)
```

Tools, all taking `session`:

| Tool | Input | Output | Permission |
|---|---|---|---|
| `pop_setup` | `cells_per_side?`, `agents?`, `vehicle_share?`, `seed?`, `profiles?` + `districts?` (RON) | Bounds, tile size, districts with ring and capacity, agents made by kind, rules | `world.write` |
| `pop_stats` | — | Agents by tier and kind, spawned, notable, travelling, live entities, the last tick's numbers, rules, sources, density targets around them | `world.read` |
| `pop_density` | `pos` | `{tile, cell, centre, district, capacity, inputs, target, actual, error}` | `world.read` |
| `pop_heatmap` | `layer`, `centre?`, `radius_m?`, `png?` | `{layer, tile_m, origin, first_tile, width, height, values, min, max, sum, nonzero, inputs}`, and a PNG | `world.read` |
| `pop_agent` | `id`, `at_tick?` | Kind, archetype, seed, tier and since, flags, place, record place, activity, errands, motion, band, entity, district | `world.read` |
| `pop_agents` | `centre?`, `radius_m?`, `tier?`, `kind?`, `limit?` | `{agents: [{id, kind, tier, pos}], total, truncated}` | `world.read` |
| `pop_set_sources` | `sources: [{pos, forward?, fov_deg?, range_m?}]` | The sources | `world.write` |
| `pop_spawn` | `pos`, `count?`, `radius_m?`, `kind?`, `archetype?`, `notable?`, `dwell_s?` | `{first_id, last_id, count, agents}` | `world.write` |
| `pop_set_clock` | `hour?`, `weekday?`, `weather?`, `scale?`, `clear?` | The density inputs now and what is pinned | `world.write` |

Heatmap layers: `target_pedestrians`, `target_vehicles`, `pedestrians`, `vehicles`,
`agents`, `live`, `error_pedestrians`, `error_vehicles` (actual minus target), `district`,
`sidewalk_m2`, `lane_m`.

**Steps.**
1. `pop_setup`: the tables (the engine's four test profiles in rings, or a game's RON), a
   `DistrictMap` raster and a `CapacityMap` cell per leaf cell of the city, `install_population`
   with a wandering planner and no hooks, agents spread over the city from the seed, and a
   `population.tick` system that runs `population_tick` with the session's tick numbers.
2. Density reads: `tile_target` at inputs from the pinned clock, else the world's `WorldClock`
   and the weather grid at the point, else noon on weekday 0, clear. Actual counts place a live
   member at its `MemberPose` and a virtual one at `position_at(now)`.
3. The heatmap: tiles over a square around a centre, row-major from the least x and z, values
   per layer; with `png`, an 8-bit grey PNG (stored deflate, no new crate).
4. The other read and write tools over the store, the live set and `PopulationSources`.
5. Register in `euc_engine_mcp`; regenerate the client's catalogue; `docs/agents.md`.

**Tests.** `euc_population/tests/agent_surface.rs`, on a host that is not the MCP server: no
population until setup; setup paints rings and every agent is on the agents layer; a tile's
target, actual and error, following the pinned hour, weekday and weather, and a heatmap's
target and error equal to the tile's; a source brings agents alive out of view, within the
Minimal distance and past the minimum spawn distance, and they go back when it leaves, keeping
their ids; the same calls give the same population at different step splits; spawned agents
take ids after the last; a game's tables paint the city and bad tables name their field; a
host's own population takes the same tools; the PNG's header and size; bad arguments name their
field; reads need `world.read` and writes `world.write`. `euc_engine_mcp/tests/pop.rs`:
`session_step` runs population on the server's own sessions, two sessions agree, and density
follows `env_setup`'s clock. `every_tool_keeps_its_contract` and
`the_committed_catalogue_matches_the_server` cover the new tools.

**Settings.** None. `pop.debug_heatmap` (the in-game overlay) stays not live: the heatmap tool
is not that overlay.

**Done when.** `cargo test -p euc_population --features tools`, `cargo test -p euc_engine_mcp`,
`cargo test -p euc_engine_mcp_client` and `cargo run -p xtask -- ci` pass.

**Review.** The tools change only the session's world. No tool steps the session: stepping is
`session_step` (`session.manage`). The generated city and its profiles are engine test data.

**Built (review).** As above. Provisional on: POP-04 (done), POP-01, POP-03 and POP-10
(review). Choices made here:
- **The surface is in `euc_population`, behind `tools`,** like `env_*` in `euc_weather`: the
  module owns its tools, and a game or dedicated server build does not link them.
- **A generated city, not a cooked one.** Nothing yet cooks a game's districts to a folder a
  session could open, so `pop_setup` paints rings of districts with the engine's own four test
  profiles, or a game's profiles and district table passed as RON. Agents wander (an errand
  within 400 m, 30 s to 10 min); a game's own planner comes with its own host.
- **Tools read whatever population a world holds.** A host that installed population itself
  (resources from `install_population`, plus `PopulationTables`, `DistrictMap` and
  `CapacityMap` for density) gets the same tools without `pop_setup`.
- **Heatmaps are data first.** A heatmap is the values per spawn tile, row-major, with its
  origin; `png: true` adds a grey picture (black at the least value, white at the most), written
  as a stored-deflate PNG in the crate, so no image crate is added. The tool is `world.read`, not
  the spec's `capture`, because it returns data and the PNG is a view of the same data.
- **Density reads are computed on demand** with `tile_target`, not from a field updated every
  tick, so the tools add no work to the session's tick. They share one set of inputs per call
  (the weather at the centre), as `DensityField::update` does.
- **Names are `pop_*`,** the registry's rule, where the spec writes `pop.*`. `pop.density`
  takes a position, not a cell, and reports one spawn tile. `pop.budget` became `pop_stats`:
  there is no `SpawnBudget` preset or CPU timing yet (and no wall clock in a shared crate), so
  it reports counts and the last tick's work. `pop.set_clock` (`pop_set_clock`) also pins the
  weekday, weather and scale, and changes no agent.
- **Added beyond the spec's table:** `pop_setup`, `pop_agents`, `pop_set_sources` and
  `pop_spawn`, which the spec's "spawn scenarios" item needs for a session with no game.
- Not built: `pop.override` and `pop.clear_override` (POP-08), `pop.incident` (POP-07),
  `pop.budget`'s preset and `cpu_ms` (with the spawn budget), `surface.invariants` (no such
  tool in the registry yet; `POP_INVARIANTS` is the list, as `ENV_INVARIANTS` is).

Still open:
- Person check: the tool descriptions, read as an agent would.
- Person check: `catalogue.json` grew by nine tools; the typed client is generated from it.
- Person check: `pop_heatmap` is `world.read` where the module spec's table says `capture`.
- Person check: the generated city's four test profiles (`test_core`, `test_mixed`,
  `test_residential`, `test_parkland`) are engine test data and carry no game's content.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-a.md` "POP-05: MARK"; record `reviews/done-sweep/POP-05.md`.
Person checks made (delegated): the tool descriptions approved; `catalogue.json`'s nine new tools approved; `pop_heatmap` decided as `world.read` (the module spec now says so); the four test profiles approved as engine test data.

### POP-06 Pedestrians

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | POP-04, BEH-14, NAV-09 | todo |

**Scope.** 1,000 pedestrians at P5 caps wired to behaviour LOD. Makes people to the density field's target with
POP-11's accounts: sidewalk nodes as slots, `MADE` records. Somebody gets into a parked car that is to drive off
(POP-31): the wish can be told to the game a second before the car goes, for its lights. Gate: P5 soak.

**Spec.** Task slicing step 5.

### POP-07 Dispatcher and wanted hooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-06 | todo |

**Scope.** Police and service dispatch, hooks a game's wanted system calls. Gives each unit in a chase its goal (follow, get
ahead, stop) and its side of a box (VEH-24, VEH-29), as goals of behaviour's. Gate: the drill. Turns behaviour's
`CallPolice` events (BEH-11: caller, its position, the suspect and where the caller perceived it)
into incidents with the caller as a witness; this needs the `euc_population -> euc_behavior` peer
edge the population spec's Depends on already names.

**Spec.** Task slicing step 6.

### POP-08 Schedules, persistence and overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-06, WPART-13 | todo |

**Scope.** Daily schedules, saved state, designer overrides. Gate: save round trip. Provides
`PopulationOverrides::push` and `pop` and `PopulationOverride` as the population spec's API
sketch names them; narrative's scene overrides bind to them in NARR-22. Leaves `MADE` records out of saves.

**Spec.** Task slicing step 7.

### POP-09 v3 caps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | POP-08 | todo |

**Scope.** 2,000 pedestrians and 800 vehicles with a SoA virtual store, 500k agents per shard, same
CPU budget.

**Spec.** Task slicing step 8.

### POP-10 District and capacity cell payloads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-01, WPART-06, NAV-06 | done |

**Goal.** Districts and spawn capacity stream with the world. A leaf cell's cooked district
raster and polygon overrides (`.mdist`) and its spawn capacity (`.mpopcap`: sidewalk area and
lane length per 32 m spawn tile) are its `"district"` and `"spawn_capacity"` payloads; world
partition loads them with the cell, and they go into the world's `DistrictMap` and
`CapacityMap` when the cell activates and leave when it goes, so the density field reads what
is streamed. A data layer can carry either payload for a cell (a mission repaints a block or
empties a closed street), which stands in for the cell's own while the layer is on. The cook
steps make both payloads; navigation exports what a lane chunk puts in each tile, so
population's cook does not re-derive it. Split from POP-01, which takes the same data from code.

**Read first.** Population module spec: What to build items 2 and 3, Data formats and schemas
(district map, spawn capacity), Integration points (world-partition, navigation, asset-pipeline)
and Interface requests (navigation's capacity export). This build spec's POP-01. Navigation's
NAV-07 and NAV-16 (the worked examples of a payload kind with data-layer overrides).
`CellPayloadKind` in `euc_world/src/activate.rs`. `DistrictMap` (`src/map.rs`) and
`CapacityMap` (`src/capacity.rs`) in `euc_population`; `LaneChunk` in `euc_nav/src/lane.rs`.

**Change.**
- `euc_population`: `src/payload.rs` (new: `DistrictCellData`, `CapacityCellData`, their
  formats and cook steps), `src/kinds.rs` (new: `DistrictCellKind`, `CapacityCellKind`),
  `src/map.rs` (cooked polygons per leaf cell), `src/lib.rs`, `tests/streaming.rs` (new),
  dev-dependencies `euc_asset_db` and `euc_world_cook` for the scripted-IO rig (as
  `euc_nav_world`'s).
- `euc_nav`: `src/lane_capacity.rs` (new: `LaneChunk::tile_capacity`), `src/lib.rs`.
- Module specs' Implementation status (population, navigation); `progress.md`.
- No new crate, layer edge or setting. No crate edge between population and navigation: the
  world's cook copies the numbers across, as terrain's road data reaches the lane cook.

**API.**

```rust
// euc_nav
pub struct LaneTileCapacity { pub sidewalk_m2: f32, pub lane_m: f32 }
pub const MAX_CAPACITY_TILES_PER_SIDE: u32 = 256;
impl LaneChunk {
    /// Sidewalk area (length × width of sidewalk lanes) and drivable lane length (car and bus
    /// lanes, each direction) in each square tile from the chunk's origin, row-major.
    pub fn tile_capacity(&self, tile_size_m: f32, tiles_per_side: u32) -> Vec<LaneTileCapacity>;
}

// euc_population
pub const DISTRICT_CELL_MAGIC: [u8; 4] = *b"MDST";
pub const DISTRICT_CELL_VERSION: u16 = 1;
pub const CAPACITY_CELL_MAGIC: [u8; 4] = *b"MPCP";
pub const CAPACITY_CELL_VERSION: u16 = 1;
pub const DISTRICT_KIND: &str = "district";
pub const CAPACITY_KIND: &str = "spawn_capacity";

pub struct DistrictCellData { pub cell: CellId, pub raster: DistrictRaster,
    pub polygons: Vec<DistrictPolygon> }
impl DistrictCellData {
    /// The cell's raster and every polygon clipped to the cell; polygons that miss it are
    /// left out.
    pub fn cook(grid: &GridDesc, cell: CellId, raster: DistrictRaster,
        polygons: &[DistrictPolygon]) -> Result<Self, PopulationError>;
    pub fn encode(&self) -> Vec<u8>;
    pub fn decode(bytes: &[u8]) -> Result<Self, PopulationError>;
}
pub struct CapacityCellData { pub cell: CellId, pub capacity: CellCapacity }
impl CapacityCellData {
    /// From the 16 tiles' measures (navigation's export, copied in); sidewalk capped at the
    /// tile's ground.
    pub fn cook(grid: &GridDesc, cell: CellId, measured: &[TileCapacity]) -> Result<Self, PopulationError>;
    pub fn encode(&self) -> Vec<u8>;
    pub fn decode(bytes: &[u8]) -> Result<Self, PopulationError>;
}

impl DistrictMap {
    /// A leaf cell's cooked polygons, read only inside the cell; a map polygon wins over them
    /// at equal priority.
    pub fn set_cell_polygons(&mut self, cell: CellId, polygons: Vec<DistrictPolygon>)
        -> Result<(), PopulationError>;
    pub fn remove_cell_polygons(&mut self, cell: CellId) -> bool;
    pub fn cell_polygons(&self, cell: CellId) -> impl Iterator<Item = &DistrictPolygon> + '_;
}

pub struct DistrictCellKind { /* … */ }
impl DistrictCellKind {
    pub fn new(grid: GridDesc, fallback: DistrictId) -> Self;
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16);
    pub fn staged_cells(&self) -> usize;
    pub fn refused(&self) -> u64;
}
pub struct CapacityCellKind { /* … */ }
impl CapacityCellKind {
    pub fn new(grid: GridDesc, default: TileCapacity) -> Result<Self, PopulationError>;
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16);
    pub fn staged_cells(&self) -> usize;
    pub fn refused(&self) -> u64;
}
impl CellPayloadKind for DistrictCellKind { /* … */ }
impl CellPayloadKind for CapacityCellKind { /* … */ }
```

**Steps.**
1. **Formats.** Both are little-endian: four magic bytes, a `u16` version, a `u16` that must
   be 0, the cell's bits, then the body. `.mdist`: 64 `u16` texels, a polygon count, and per
   polygon its district, priority, corner count and `f64` world `(x, z)` corners. `.mpopcap`:
   16 tiles of `f32` sidewalk m² and lane m. Decoding refuses anything that is not exactly one
   payload, never panics and never reserves past what the bytes can fill.
2. **Polygons are clipped to the cell that carries them.** A polygon override can span many
   cells, and a cell payload must work alone. Each cell carries every polygon that reaches it,
   clipped to its square (Sutherland–Hodgman; a concave polygon's doubled-back edges along the
   square cancel in the even-odd test), and the map reads a cell's cooked polygons only for
   points in that cell. So a point reads the same as with the whole polygons, whichever cells
   are loaded and in whichever order they came, and nothing is added twice. Cooked polygons
   rank by priority then their order in the cell; a polygon a game adds with `add_polygon` (a
   run-time override) wins over them at equal priority.
3. **Capacity comes from navigation's lane data.** `LaneChunk::tile_capacity` cuts each lane at
   the tile edges and counts each piece in the tile its middle is in: sidewalk lanes add
   length × width, car and bus lanes add length (each direction: "every lane counted").
   `CapacityCellData::cook` takes those 16 numbers, copied across by the world's cook (no crate
   edge), and caps sidewalk at the tile's ground, which overlapping sidewalks can pass.
4. **Kinds.** Each kind keeps, per cell, the payloads it has loaded (the cell's own and one per
   data layer) and which are active; the winner is `NavTileKind`'s ranking (a layer over the
   cell's own, then priority, then id), and a layer's payload replaces the cell's whole raster
   and cooked polygons, or its whole capacity. `on_loaded` decodes, checks the cell and checks
   the data as the map would, so a bad payload fails its cell before anything is staged. The
   kinds make the world's `DistrictMap` and `CapacityMap` if it has none.
5. Leaf cells of slab 0 only. Servers load both kinds: spawning runs on the server.
6. No `Processor`: the asset pipeline has no processor trait yet. The cook steps are the
   functions above, as NAV-07's and NAV-16's are.

**Tests.**
- `euc_nav` `lane_capacity.rs`: `lanes_are_measured_tile_by_tile` (a lane cut at tile edges, a
  diagonal through a tile corner, a sidewalk past the cell, kinds that count nowhere).
- `euc_population` `src/map.rs`: `cell_polygons_apply_inside_their_cell_and_yield_to_map_polygons`.
- `euc_population` `src/payload.rs`: `district_payload_round_trips`,
  `capacity_payload_round_trips`, `capacity_cook_caps_sidewalk_at_the_tile_and_refuses_bad_measures`,
  `cooked_polygons_read_as_the_whole_polygons_inside_their_cell` (a concave polygon over three
  cells, 115,600 points against the map with the whole polygons),
  `damaged_payloads_are_refused_without_panicking` (every cut and every flipped byte).
- `euc_population` `tests/streaming.rs` on world partition's scripted IO:
  `districts_and_capacity_arrive_with_their_cell_and_leave_with_it`,
  `the_density_field_follows_streamed_cells`, `a_layer_repaints_a_cell_and_gives_the_base_back`
  (both layer orders; the layer on before the cell loads), `a_bad_payload_fails_its_cell_and_leaves_nothing`,
  `a_server_loads_population_payloads`.

**Settings.** None.

**Done when.** `cargo test -p euc_population -p euc_nav`; `cargo run -p xtask -- check-deps`;
`check-server`; `check-plan`; `cargo run -p xtask -- ci`.

**Review.** `euc_world` names no population type; population and navigation still have no
crate edge. The kinds never read a file or block; a failed `on_loaded` stages nothing. Decoding
cannot panic or allocate far past the bytes. No hash-ordered container; a lookup does not
depend on the order cells arrived. A warm density update still allocates nothing.

**Built (review).** As above. Provisional on: NAV-06 (review; `tile_capacity` measures its
`LaneChunk`), carrying its person checks (the lane golden and the turn-lane rule); POP-01
(review), carrying its person checks (the `layers.ron` rows; densities as base × multiplier and
weather by kind). WPART-06 is done. Choices made here, for a person to confirm:
- **Two formats, version 1 each** (`MDST`, `MPCP`), with the header `.mlane` uses. `.mpopcap`
  v1 carries only what `CapacityMap` reads; the spec's lane length by type, spawn point lists
  and PVS-lite bits come with the WPs that read them (POP-04, POP-06) as a version 2.
- **Cooked polygons are per cell and clipped**, read only inside their cell, instead of
  whole polygons shared between cells: a cell payload stands alone, nothing is added twice,
  and the result does not depend on which cells are loaded or in what order. A polygon over
  many cells costs a few corners in each. Ties between cooked polygons go to the later in the
  cell's list (authoring order); a run-time `add_polygon` wins over cooked ones at equal
  priority.
- **A layer's payload replaces the cell's whole raster and polygons, or its whole capacity**,
  ranked as nav tiles and lane chunks are, so a mission that closes a street ships that
  street's cell with the street's capacity at zero.
- **Lane length counts car and bus lanes, each direction**; bike, tram, rail and parking
  lanes and junction curves count nothing, and sidewalk area is sidewalk-lane length × width,
  capped at the tile's ground by population's cook.
- **The export lives in `euc_nav`** (`LaneChunk::tile_capacity`), answering population's
  interface request, and the world's cook copies its numbers into `CapacityCellData::cook`;
  population does not link navigation.
- **Kind names** `"district"` and `"spawn_capacity"`: their hashes go into cooked manifests, so
  they are fixed from here.
- No `Processor`: the asset pipeline has no processor trait yet; no cell arena is used
  (WPART-30 changes the contract); no plugin registers the kinds (POP-04 adds the plugin).

Still open:
- Person check: the `.mdist` version 1 and `.mpopcap` version 1 formats (header, bodies, the
  checks before staging) and the kind names `"district"` and `"spawn_capacity"`.
- Person check: what counts as capacity (car and bus lanes each direction; sidewalk length ×
  width, capped at the tile) and per-cell clipped polygons with run-time polygons winning ties.
- Person check (carried from POP-01 and NAV-06): see their `Still open` lists.
- Not built: the district, capacity, habitat, place and signal cook processors (no processor
  trait), the spawn point lists and visibility bits of `.mpopcap`, a plugin that registers the
  kinds.
- The eucalyptus MCP server did not connect in this container, so the board was not updated.

**Spec.** Data formats and schemas (district map, spawn capacity); Interface requests
(navigation's capacity export).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-a.md` "POP-10: MARK"; record `reviews/done-sweep/POP-10.md`.
Person checks made (delegated): the `.mdist` v1 (`MDST`) and `.mpopcap` v1 (`MPCP`) formats and the kind names `"district"` and `"spawn_capacity"` approved; the capacity rule (car and bus lanes each direction, sidewalk length × width capped at the tile, per-cell clipped polygons with later cooked and run-time polygons winning ties, a layer's payload replacing the cell's raster or capacity) approved.

### POP-11 Density spawn manager

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-04, POP-10, POP-13 | review |

**Goal.** A game says how dense traffic is in each district, and the streets round the player hold that many cars: by
day and night, in rain, standing or at 120 km/h. Cars come and go out of view. The game's own members are never touched.

**Read first.** `reviews/pop11-ruling.md`. In `euc_population`: `src/density.rs`, `src/capacity.rs`, `src/profile.rs`,
`src/traffic_vehicles.rs`, `src/tiers.rs`, `src/plugin.rs`, `density_inputs` in `src/agent_surface.rs`.
`VehicleLodStats::publish` in `euc_vehicles/src/lod.rs`, for the shape of the metrics.

**Change.**

| File | Change |
|---|---|
| `euc_population` `src/traffic_density.rs` (new) | `TrafficDensity`: the count, what to make and where, who goes, the error. |
| `euc_population` `src/traffic_vehicles.rs` | `come` in two parts; a car that is to leave; `leaving` lists it. |
| `euc_population` `src/tiers.rs` | `velocity_mps`; the place ahead; `min_spawn_ahead_m`. The comment on occlusion names POP-18. |
| `euc_population` `src/plugin.rs` | The manager's turn in the tick; made records go; `density_scale`; two settings. |
| `euc_population` `src/capacity.rs`, `src/density.rs`, `src/agent.rs` | `set_lanes`; `DensityInputs::of_world`; `MADE`, `MADE_IDS`. |
| `euc_population` `src/agent_surface.rs` | Uses `of_world`, with its pins on top. Its sources have velocity zero. |
| `euc_population` `src/lib.rs`, `Cargo.toml`, `AGENT.md` | Exports; `euc_diagnostics` (layer 0, no row). |
| `euc_nav` `src/lane.rs` | `Lane::bounds()`: the middle and reach it already keeps. |
| `euc_population` `tests/traffic_density.rs` (new), `tests/support/*`, `tests/bench.rs` | Below. |
| Everywhere a `TierSource` is written out (tests, the example, `euc_client/tests/population_tiers.rs`) | The new field. |
| `euc_client` `examples/traffic.rs`, `docs/guide/traffic.md` | Step 9. |
| `population.settings.ron` | `live: true` on two keys; the comment at the top. |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write`. |

**API.**

```rust
// euc_nav
impl Lane {
    /// The middle of the box round the lane, and the furthest a point of it is from there.
    pub fn bounds(&self) -> (WorldPos, f32);
}

// euc_population
pub struct TierSource {
    pub pos: WorldPos,
    pub view: Option<ViewCone>,
    /// How it moves. Members come alive round where it will be in 4 s too. Zero for one that stands.
    pub velocity_mps: Vec3,
}

pub struct TierRules {
    /* as before */
    /// `pop.min_spawn_dist_m.vehicle`: as `min_spawn_m`, in front of a source at 15 m/s or more. 80.
    pub min_spawn_ahead_m: f64,
}

pub struct PopulationConfig { /* as before */ pub density_scale: f32 /* pop.density_scale, 1 */ }
pub struct PopulationTiers { pub rules: TierRules, pub density_scale: f32, /* planner */ }

impl VirtualFlags {
    /// Made by `TrafficDensity`; its record goes when its car does, unless it is notable.
    pub const MADE: u8 = 1 << 4;
}
/// Made members are numbered from here. A game's own ids stay below.
pub const MADE_IDS: u64 = 1 << 48;

impl CapacityMap {
    /// Sets the capacity of every cell these lanes touch, from their lengths: for a game whose cells do not
    /// bring it. Car and bus lanes, and sidewalks, as `LaneChunk::tile_capacity` counts them.
    pub fn set_lanes(&mut self, lanes: &LaneGraph) -> Result<(), PopulationError>;
}

impl DensityInputs {
    /// The world's hour, weekday and weather at `pos`; noon, 0 and clear for what it does not have.
    pub fn of_world(world: &World, pos: WorldPos, scale: f32) -> Self;
}

/// Makes traffic to meet the density of the districts. A resource. Needs `TrafficVehicles`, `PopulationTables`,
/// `DistrictMap` and `CapacityMap` in the world, and does nothing without them.
#[derive(Clone, Debug)]
pub struct TrafficDensity {
    /// The most cars it asks for round all sources together. Where the districts want more, all get the same share.
    pub max_cars: u32, // 150
    /* seed, next id, tries, field, areas, slots, 60 counts */
}
impl TrafficDensity {
    pub fn new(world_seed: u64) -> Self;
    /// The field of the last count.
    pub fn field(&self) -> &DensityField;
    pub fn stats(&self) -> TrafficDensityStats;
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrafficDensityStats {
    /// Cars wanted and there at the last count.
    pub target: f32,
    pub live: u32,
    /// Cars missing at the last count in areas with no hidden place to put one.
    pub short_in_view: u32,
    /// Of the densest district, over 30 s; 0.1 is 10 %.
    pub density_error: Option<f32>,
}
impl TrafficDensityStats { pub fn publish(&self, metrics: &Metrics); }
/// `euc.population.density_error` (permille), `traffic_target`, `traffic_live`, `traffic_short_in_view`.
pub const POPULATION_METRICS: [MetricDesc; 4];

pub struct PopulationStats {
    /* as before */
    /// Traffic members made this tick, and made ones whose record went.
    pub made: u32,
    pub unmade: u32,
}
```

**Steps.**

1. **Sources that move.** The three rules of D5, in `nearest` and `unseen`, so that the planner, `come` and the manager
   all use them. The planner also takes candidates from the cells round the place ahead. A velocity that is not finite
   is zero. With every velocity zero, each plan is the one it was.
2. **`come` in two parts.** One finds the lane near a record. The other takes a lane and `s_m`, and does all the
   rest: length, a way on, both ends unseen, speed, room, path. The first calls the second.
3. **`set_lanes`.** Cut each lane in pieces of 1 m at most, each counted in the tile its middle is in. Sidewalk is
   capped at the tile's ground. Cells that no lane touches keep what they have.
4. **The count**, on the first tick and then each half second (`tick_hz / 2`), after the plan:
   1. Update the field. Sources: every `TierSource` and its place ahead, radius `minimal_m`. Scale:
      `PopulationTiers::density_scale`.
   2. A tile's district is the one at its middle, and its area is that district and its leaf cell. An area's target is
      the sum of its tiles, and at most 40 cars a km of its lanes: a street fuller than that stands still (POP-02).
      Then, if all targets together are over `max_cars`, multiply every one by `max_cars / sum`.
   3. Count the flow's cars by the tile their front is in. Outside the field, or in a district the tables do not
      know, a car counts nowhere.
   4. Write each district's two numbers to the ring of 60, and work out the error (D6).
   5. Take back every "is to leave" mark. A district with more cars than 1.1 times its target, rounded up, marks as many
      as bring it down to its target: made ones only (D3), nose unseen now, from the area with the most too many
      first, in it the farthest first, then by id.
   6. For the districts that are short, list the slots: every 16 m on each car lane that has a way on and is near
      enough by `bounds()`, where the tile is in the field, the tier there would not be Virtual, and `unseen` holds.
      Sort by area, lane and place.
5. **The turn**, each tick, after the game's own traffic (D4). Up to 4 tries, while `COMES_PER_TICK` and
   `spawns_per_tick` have room. For each:
   - take the districts with `live + 0.5 <= target`, and in them the areas with slots that are short
     of cars. First come areas a moving source heads for: more than 3/4 of `minimal_m` from it and within 45
     degrees of its way. Among equals, the one that is shortest of cars, then by district and cell;
   - draw a slot of the area, up to 8 m forward or back, an archetype, and take the next free id;
   - call the second part of `come`. If it gives a car: insert the record, promote it at the tier its distance gives,
     and count it in. If not, count a refusal; at 4 the area is out until the next count.

   A made record dwells where it is until `u64::MAX`, so the game's planner is never asked about it.
6. **The end.** Where the plan demotes a made member that is not notable (D3), remove the record after the hook is
   queued, and count it in `unmade`. A live member whose entity is gone is removed already; count it too if it was made.
7. **`population_tick`** without lanes makes nobody and counts nothing.
8. **The bench**, then the spec's row, then `budgets-sync --write`.
9. **Example and guide.** The example drops its records: one district, 30 cars a km all day, `set_lanes`,
   `TrafficDensity::new(7)` with `max_cars` 60. The view stays off for the first 5 s. The guide: the four resources in
   one block; a game with cells and one without; its own members beside the made ones; "keep a car: `mark_notable`";
   the velocity; and, in bold, that a view that reaches past `pop.tier_distances_m.minimal`, or past the loaded
   streets, leaves the road ahead empty: use 350 m, or read `traffic_short_in_view`.

The vectors of the count are kept from one to the next. Making a car allocates, as it did.

**Tests.** In `euc_population/tests/traffic_density.rs` unless said, ticked in full, in the world of
`tests/support/town.rs`. The long town has 25 by 11 junctions, 100 m apart, with 5 cars a km in a middle band of 500 m
and 2 beside it.

| Test | Shows | Control |
|---|---|---|
| `the_density_holds_on_a_drive` | **The gate.** 2.2 km along the band at 14 and at 33 m/s, a view of 400 m, 20 s to fill without a view. From the first full window on, `density_error` is 0.15 or less. The mean share of the wanted cars in the view within 300 m is 0.5 or more. No box comes or goes in view, or nearer than 25 m, or than 80 m in front at 33 m/s. | The same drive with velocity zero has under 0.2 ahead, and `short_in_view` is above 0. *By hand*: leave `unseen` out of the slots and of `come`, and cars come in view. |
| `a_dense_district_stays_dense` | A source stands 5 minutes where 8 cars a km meet 2. In the last 3 minutes the dense side is within 15 %. | *By hand*: one account for all districts. |
| `the_games_members_stay` | 40 of the game's records near by, then density 0 for 2 minutes: all 40 ids are in the store and their cars drive. Made cars beside them are gone. With 40 of 50 wanted, 10 are made. | The made ones going is the control. *By hand*: leave `MADE` out of step 4.5. |
| `a_made_record_goes_with_its_car` | At every tick the made records in the store are the made cars alive. Drive 2 km off: none is left but the one marked notable, which comes alive again on the way back with its id and seed. | The notable one. |
| `less_density_empties_out_of_view` | Scale 1 to 0.3: within a minute the count is right, and nobody went in view. A seen car drives on. | At scale 1 for that minute, few go. |
| `hour_and_mix` | Hourly multipliers of 1 and 0.2: the count follows the clock. Over 200 cars, a mix of 3 to 1 comes out within 0.65 to 0.85, and each district has its own. An archetype without a model gives no car. | Two districts with their profiles changed over. |
| `streets_are_never_packed` | The grid of 16 junctions, 1,000 a km wanted and `max_cars` 1,000: no more than 44 a km after 5 minutes, and at least a fifth of them move. With `max_cars` 30, no more than 33. | *By hand*: no limit of 40. |
| `the_same_seed_the_same_cars` | 0 and 3 workers, 2 minutes of the drive: the same store hash, flow hash and ids. | Another seed differs. |
| `an_id_that_is_taken` | The game holds `MADE_IDS` and the one after: both keep their records, and cars are made. | |
| `nobody_is_made_unasked` | Without `TrafficDensity`, or without one of the four other resources, nobody is made. A density of people makes nobody. | With all five, cars. |
| `lanes_give_their_length` (`tests/density.rs`) | `set_lanes`: the tiles' sum is the car lanes' length within 0.1 %, a lane across two tiles is split where it crosses, a bike lane adds nothing. | *By hand*: count each lane in the tile it starts in. |
| `a_moving_source_reaches_ahead` (`src/tiers.rs`) | A member 480 m ahead of 33 m/s comes alive as Minimal, stays, and 480 m behind does not come. At 300 m/s the place ahead is 400 m off. At 33 m/s, 60 m in front is refused and 60 m behind is not; at 14 m/s neither is. | Velocity zero gives the old plan. |
| `settings_reach_the_rules` (`src/plugin.rs`) | Both keys; out of range is refused. | The defaults. |

The tests of POP-04 and POP-13 pass with velocity zero and no other change.

**Bench.** `bench_traffic_density` in `tests/bench.rs`, in ms a tick: the 45 by 45 grid of `bench_signals` and the
vehicles, 40 registered types and `Paint` hook of `bench_traffic_vehicles`. The source goes to and fro along a middle
street at 33 m/s with a view of 350 m, and the density wants 150 cars. Fill it, then time 1,000 calls of
`population_tick_on_lanes` a sample. Print the worst tick and how many cars were made. The plain fixture check: over
120 live, and cars are made and go on the drive. Target 0.5 ms, hard limit 1 ms. If the worst tick is over 1 ms, tell me
before review: the count would then be spread over ticks.

New row in the spec's budgets:

```markdown
| Traffic made to the density on a drive at 120 km/h, 150 vehicles, 2k junctions | ≤ 0.5 ms | — | 1 ms | `bench_traffic_density` |
```

**Settings.** `pop.density_scale` and `pop.min_spawn_dist_m.vehicle` get `live: true`. The 4 s, 15 m/s, 16 m, 40 a km,
half second, 1.1 and 4 tries are constants beside the code.

**Goldens.** None.

**Done when.** The tests pass and every control by hand fails as told; the bench is under its target; the example fills
its streets by itself; the affected pre-merge check, `check-server`, `check-code-pins` and `check-feature-tests` pass.

**Review.** The Decision Maker, with the numbers of the gate at both speeds: worst error, mean and worst share ahead,
cars made and gone. Person check: the example as in POP-13; look for streets that fill, and nothing that
appears or vanishes in the picture.

**Not in it.** People (POP-06). Places hidden by buildings, and lanes the player is likely to take (POP-18). Parked cars
(POP-17). Wanted, event and override terms (POP-07, POP-08). `SpawnBudget`, its presets and a scale that follows the
frame time. Drivers by district: `DistrictRules::driver` stays unread by traffic. The same car again when the player
comes back. Virtual traffic away from the player. A heatmap on the screen, or a new `pop_*` tool.

**Limits to write down.**

- The count can be right while the road in view is short: cars reach a view only from outside it. `short_in_view` says
  so. A player who stands and looks one way sees about what drives in.
- A view that reaches past 400 m, or past the streets that are loaded (384 m and the look-ahead), keeps the road ahead
  empty. POP-18 helps in a city; on an open plain nothing does but a shorter view.
- Bus lanes count towards the target, and cars do not use them.
- A road through a district with no density loses its cars out of view.
- Districts are counted over all players together. Two far apart in one district share its account.
- `pop_set_clock` pins what the tools read, not what the manager reads.
- After a load the streets fill afresh, with other cars.

**Spec.** What to build items 4 and 5; "Density and spawning"; "Data flow per tick"; Performance budgets.

**Built, and what differs from the text above.** The baseline entry is the Decision Maker's approval
(`reviews/pop11-ruling.md`).

- A member near the place ahead counts as `reduced_m` and the band off (180 m), not `reduced_m`: at 150 m the band
  keeps a member that was Reduced so for as long as the source drives towards it.
- The minimum distance is still measured from where a source is, never from the place ahead.
- The places are looked for in the tick after the count. In one tick the two took up to 1.15 ms at 2,025 junctions.
- The cars that leave are taken in turn from the area that then has the most too many, so no area is emptied first.
- A made car's district is its area's, by the middle of the tile. A car that is refused uses up a try, but no id.
- **Found in POP-13:** a record on a piece of lane too short for its car never came alive again. Streets are cut
  where cells meet, so there are such pieces. `come` now passes over up to 3 of them to the lane they lead to
  (`a_piece_of_street_too_short_for_a_car`).
- `a_dense_district_stays_dense` counts the cars on the dense side itself too: with one account for all districts
  the error is right and the dense side has 82 % of its cars.
- "Use 350 m" for the view is right only at High. The guide says at most 7/8 of the rules' `minimal_m`, and the
  example does so (`reviews/pop11-review.md`).
- Places are listed for every area that is short, also in a district that is full, or `short_in_view` counts cars that
  nobody misses (`short_in_view_is_about_the_view`).
- `the_density_holds_on_a_drive` and its control are two tests, so that they run side by side.

Measured on the 4-core container this was built in, on the drive of the gate:

| Speed | Worst error | Ahead, mean | Ahead, worst half second | Made | Gone | Ahead without the look-ahead |
|---|---|---|---|---|---|---|
| 14 m/s | 2.5 % | 98 % | 44 % | 304 | 240 | 5 % |
| 33 m/s | 2.1 % | 98 % | 37 % | 287 | 224 | 1 % |

`bench_traffic_density` 0.134 ms a tick, worst tick 0.75 to 0.83 ms. The packed grid holds 156 cars on 3.9 km, and
64 of them move. All eight controls done by hand fail as they should.

After the review's fixes the bench takes 0.116 to 0.122 ms a tick, worst tick 0.67 to 0.77 ms in six runs on a quiet
machine (1.23 ms once with a compiler running beside it). `short_in_view` is 0 without a view and up to 22 with one that
reaches too far; its control reads 25 without a view.

### POP-12 View cones through `det::cos`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | POP-04 | done |

**Goal.** Filed by the POP-04 done ruling (`reviews/done-sweep/batch30-ruling.md` F2;
`reviews/done-sweep/retro-b30-prs.md` POP-04 S1). `ViewCone::sees` uses the platform `cos` in a
shipping shared crate, so in strict mode an agent on a cone's edge can be seen on one platform
and not on another, and a tier plan (who is promoted, who is held) differs. The cone's edge
goes through `euc_math::det::cos`, and nothing else in `euc_population` calls a platform
transcendental on a path that changes simulation state.

**Read first.** Module spec: "Implementation status" (POP-04's `ViewCone`), What to build
item 6 (tiers). The math module spec's `det` section and MATH-14 in its build spec (the same
fix for `Quat::from_axis_angle`, and how its result was pinned). `euc_math/src/det.rs`
(`cos`, `set_strict`, `soft::cos64`, `soft::sin64`). `euc_population/src/tiers.rs`
(`ViewCone`, `TierSource::sees`, the planner's two calls), `agent_surface.rs` (`pop_spawn`),
`capacity.rs` and `payload.rs` (the spawn tile's area). `euc_gameplay/tests/movement_strict.rs`
(GAME-48's guard against platform transcendentals).

**Change.** `euc_population`: `src/tiers.rs`, `src/agent_surface.rs`, `src/capacity.rs`,
`src/payload.rs`; new `tests/view_cone_strict.rs`. No other crate.

**API.** None changes. `ViewCone` keeps its public fields and `from_fov`; `sees` keeps its
signature.

**Steps.**
1. `ViewCone::sees` compares the normalised dot with `det::cos(self.half_angle_rad)`. Outside
   strict mode that is the platform's `cos`, so non-strict results do not move.
2. Audit `src` for every platform transcendental (`sin`, `cos`, `tan`, `atan2`, `exp`, `ln`,
   `powf`, `powi`, `hypot` and the rest; IEEE `sqrt` is exact and allowed) and route each one on
   a path that writes simulation state through `det`.
3. A strict-mode test binary of its own (strict mode is process-wide) with the cone-edge
   cross-check, a pinned hash of the edge decisions, and GAME-48's source guard.

**Tests.** `tests/view_cone_strict.rs`: a sweep of 62 half angles with 33 points each at
1e-7 rad steps across the edge (about an ulp of the cosine), where `sees` must equal the dot
against `det::soft::cos` point for point and both sides of the edges occur; the sweep's
decisions are pinned by an FNV-1a hash; and no file in `src` calls a platform transcendental (since VER-41, #899, `xtask check-det-math` checks this for every shared crate, `euc_population` among them; the crate's own scan was removed; batch34-ruling.md D1).
Every existing `euc_population` test passes unchanged.

**Settings.** None.

**Done when.** `sees` and `pop_spawn` are on `det`; the strict test, `check-det-math` and the crate's
suite pass; the module spec, this file and `progress.md` say so.

**Review.** Outside strict mode the cone's bits are the old ones; no existing golden moved;
the guard scans every file in `src` (it fails if `src` gains a folder it does not scan).

**Built (review).** `ViewCone::sees` compares against `det::cos(half_angle_rad)`; `pop_spawn`
places agents on the disc with `det::soft::cos64` and `det::soft::sin64`; the spawn tile's area
squares by multiplication instead of `powi(2)`. `tests/view_cone_strict.rs` holds the edge
cross-check, the pinned sweep (`0x39d5_3a7f_3e78_9bb4`) and the source guard. Provisional on:
nothing (POP-04 is done). The audit found, in `src`:

- `tiers.rs`, `ViewCone::sees`: `half_angle_rad.cos()`, on the tick (the planner's visibility
  for every live and candidate agent). Now `det::cos`.
- `agent_surface.rs`, `pop_spawn`: `a.cos()` and `a.sin()` (f64) placing new virtual agents.
  Tools builds only, but the positions become simulation state. Now `det::soft`.
- `capacity.rs` (`check_tile`) and `payload.rs` (the capacity cell's check): `powi(2)` for a
  tile's area. `powi`'s precision is unspecified across targets; the value only bounds a check,
  but it is now `side * side`, exact everywhere.
- Test-only, left alone: `tests/density.rs` generates its fixtures with `powf`, `cos` and
  `sin`; `tests/agent_surface.rs` uses `powi` in an assertion. Neither writes simulation state.

Choices made here:

- **`det::cos` per call, not a stored cosine.** `ViewCone`'s fields are public and built as
  literals in tests and by games; a cached cosine beside `half_angle_rad` could disagree with it.
  One `det::cos` per visibility test is a few dozen flops in strict mode and the platform's
  `cos` otherwise, so the planner's cost does not change measurably.
- **`pop_spawn` uses `det::soft` in every mode.** There is no `f64` switch in `det`, and the
  angle is `f64`; going through `det::cos(a as f32)` would lose precision on a 2 km disc. The
  tool is not hot, so it takes the strict functions always: a session's spawns are the same on
  every platform whether or not strict mode is on. Its existing tests pass unchanged (they
  check spawns against the disc, not exact positions).
- **The guard is GAME-48's, copied.** A per-crate source scan is what the engine already uses
  (`euc_gameplay`); a workspace lint across shared crates is filed as VER-41 rather than built
  here.
- **No monotonicity check at the edge.** At ulp steps the f32 normalised dot rounds both ways,
  so a ray can flip seen and unseen more than once near its edge; the test asserts agreement
  with the `det` formula instead.

Still open:
- VER-41 (outline): a workspace check that stops platform transcendentals in simulation code
  of every shared crate, not only `euc_gameplay` and `euc_population`.
- Person check (delegated, Decision Maker, 2026-12-02): the hash `0x39d5_3a7f_3e78_9bb4` approved, reviews/done-sweep/batch34-ruling.md P4; the ARM and Windows run: Carried to VER-23 (reviews/done-sweep/batch34-ruling.md P1). The pinned sweep hash is a new golden (verification rule 2); approve it, and
  run `cargo test -p euc_population --test view_cone_strict` on ARM and Windows (VER-23's
  cross-platform run) to see the same hash.
- (Delegated, Decision Maker, 2026-12-02: moot: the marking records the status.) The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Spec.** [population.md](../../modules/game-ai/population.md), POP-04.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 3, with `reviews/done-sweep/retro-b34-prs.md` §2; the sweep hash approved (P4); D1; carry: the ARM and Windows run to VER-23 (P1); record `reviews/done-sweep/POP-12.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### POP-13 Traffic is vehicles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-02, POP-04, VEH-09 | review |

**Goal.** A game hands population its lanes and a table of car models. Members of those kinds then drive the streets as
real vehicles: they come alive out of view, keep their distance, stop at signals, and go back to their records when they
leave. Vehicle and flow never drift apart, and 150 cars fit the P4 row.

**Read first.** `reviews/pop13-ruling.md`. In `euc_population`: `src/plugin.rs`, `src/tiers.rs`, `src/traffic.rs`,
`src/member.rs`. In `euc_vehicles`: `src/path.rs`, `src/follow.rs`, `src/spawn.rs`. `make_networked_vehicle` in
`euc_gameplay_net/src/vehicle.rs`. `euc_client/examples/third_person.rs`, for the shape of an example.

**Change.**

| File | Change |
|---|---|
| `engine/layers.ron` (protected) | One edge, as in the ruling. |
| `euc_vehicles` `src/spawn.rs`, `src/lib.rs` | `make_vehicle`: a vehicle on an entity that is there. |
| `euc_nav` `src/lane.rs` | `nearest_lane` passes over lanes that are too far off to win. Same answers. |
| `euc_population` `src/traffic.rs` | `Car::moved_m`; the road under a car; a draw avoids lanes that lead nowhere. |
| `euc_population` `src/traffic_vehicles.rs` (new) | `TrafficModel`, `TrafficVehicles`: places, paths, who leaves. |
| `euc_population` `src/plugin.rs` | `population_tick_on_lanes`; both calls share one body; `PopulationStats::put_off`. |
| `euc_population` `src/tiers.rs`, `src/store.rs` | The planner's two new inputs; `put_off`. Crate-private. |
| `euc_population` `src/lib.rs`, `Cargo.toml`, `AGENT.md` | Exports; `euc_vehicles`; `euc_physics` for tests only. |
| `euc_population` `tests/traffic_vehicles.rs` (new), `tests/traffic.rs`, `tests/bench.rs` | Below. |
| `euc_vehicles` `tests/lod.rs`, `euc_nav_build` `tests/lanes.rs` | A test each. |
| `euc_gameplay_net` `tests/vehicle_world.rs` | A car on a path, seen by a client. |
| `euc_client` `examples/traffic.rs` (new), `Cargo.toml` | A small town a person can look at. |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write`. |

**API.**

```rust
// euc_vehicles
/// Makes a live entity a vehicle, as `spawn_vehicle` makes a new one. Replaces its place and velocity.
/// Refuses what `spawn_vehicle` refuses, and an entity that is not alive; then nothing has changed.
pub fn make_vehicle(world: &mut World, entity: Entity, spawn: &VehicleSpawn) -> Result<(), VehicleError>;

// euc_population
/// What a traffic member drives, and how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficModel {
    /// In `VehicleModels`. Its length is twice `chassis.half_extents_m[2]`, 1 to 25 m.
    pub vehicle: AssetId,
    pub driver: DriverParams,
}

/// The signals, the cars and the vehicles they are. A resource.
#[derive(Clone, Debug)]
pub struct TrafficVehicles { /* traffic: Traffic, models: BTreeMap<..>, runs: BTreeMap<AgentId, Run> */ }

impl TrafficVehicles {
    /// `tick_hz` is the world's tick, the same as physics'. Members of kind Vehicle whose archetype is in
    /// `models` are traffic. Refuses a driver out of range.
    pub fn new(tick_hz: u32, models: BTreeMap<ArchetypeId, TrafficModel>) -> Result<Self, PopulationError>;
    pub fn flow(&self) -> &TrafficFlow;
    pub fn signals(&self) -> &TrafficController;
    pub fn signals_mut(&mut self) -> &mut TrafficController;
}

/// `population_tick`, with routes on `lanes` and, if the world has `TrafficVehicles`, the traffic on them.
/// Call it once a tick, before the world's schedule or before `VehicleSet::PREPARE` in it.
pub fn population_tick_on_lanes(world: &mut World, tick: u64, lanes: &mut LaneGraph, jobs: Option<&JobSystem>);

pub struct PopulationStats {
    /* as before */
    /// Traffic members that found no lane, no room or no hidden place, and stay virtual for now.
    pub put_off: u32,
}
```

**Steps.**

1. **`make_vehicle`.** `spawn_vehicle` checks, spawns and builds; this one checks, asks whether the entity is alive, and
   builds. Share the code.
2. **`nearest_lane`.** Keep each lane's middle and reach (the furthest point from the middle), worked out where the
   chunk is inserted. Pass a lane over when the distance to its middle, less its reach, is more than the best so far
   plus 1 cm. The first of two equal lanes still wins.
3. **The draw.** Of more than one way, leave out those whose lane has no car lane after it, unless that leaves none.
   Then draw as now.
4. **The flow's side.** Keep in each `Car` how far it moved in the last step. Add a crate-private function that writes
   a car's road into a buffer the caller owns, rear first: the pieces it covers, the piece its front is on, and what
   comes next. That is the first connector ahead and its lane, or only the lane if the front is on the connector.
   With it go how many points lie before the front's piece, how many in it, the piece's length, `s_m` and the key
   `(turns, crossing, the next lane)`. Take a lane's points from `points()`. Sample a connector with `connector_at`,
   1 m apart at most, both ends in. A continuation has no points of its own.
5. **The order of a tick** in `population_tick_on_lanes`:
   1. Cars whose entity the game took (D10) leave the flow. Remove the `KinematicPath` if there still is one.
   2. `Traffic::step(lanes)`.
   3. Each car: write its path and its `MemberPose` (step 6).
   4. The tick as it is now: virtual step (with `LaneRouter::new(lanes)`), live members, plan, changes.
6. **A car's path.** If the key has changed, make a new `KinematicPath`. Leave out a point closer than 5 cm along the
   ground to the one before. Build it in three parts and read `left_m()` after each: that gives where the front's piece
   begins on the path and how long it is there. The axle's place is `begins + s_m / piece_length * length_there -
   overhang`, not below 0; the overhang is `half_extents_m[2] + axles[0].position[2]` (the front is -Z), not below 0. A
   new path starts at that place less what the car moved this tick. In every case `speed_mps = (place -
   travelled_m()) / dt`, not below 0. Write `MemberPose` from `TrafficFlow::pose`. If a path is refused, treat the
   car as lost.
7. **Who comes.** The planner gets a test for "is traffic". At most 4 of a tick's promotions are traffic's, nearest
   first, and those that must wait take no other member's place in `spawns_per_tick`. For each one:
   - find the nearest car lane; refuse one more than 12 m off, shorter than the car plus 1.5 m, or with no way on;
   - hold the front to between the car's length plus 0.5 m and the lane's end less 1 m;
   - ask the planner's own questions of the new place, front and rear: no source sees it, and it is `min_spawn_m` off;
   - try at the driver's speed for the lane, held to 0.95 of what stops by its end at 3 m/s²; if there is no room,
     try once more at 0;
   - if all fails, `put_off`: the record stays virtual and its last tier change counts as now, so it waits the dwell.

   An unknown vehicle model is refused in the same way, with one warning for each model. A record with `PARKED` is
   never given a car (POP-17).
   When the flow has taken the car, promote. The command inserts the member, its pose, the vehicle (Kinematic, no
   `VehicleLod`) and its path, then calls `spawned`.
8. **Who goes.** The planner gets a sorted list of cars that are to leave: those in `at_end`, and those lost, until they
   are gone. One that no source sees and that is `min_spawn_m` off is demoted whatever its distance and dwell, within
   `despawns_per_tick`. A lost car that is seen stands: its path keeps speed 0. Every demoted car leaves the flow in
   the same tick.
9. **`population_tick` with traffic in the world** has no lanes: set every path's speed to 0 and bring no traffic
   member alive. The next tick with lanes goes on from there.
10. **The bench**, then the spec's row, then `budgets-sync --write`.
11. **The example.** The grid of `tests/support/roads.rs` (by `#[path]`), 3 junctions a side and 100 m a block, with 60
    cars of three models from `euc_vehicles::examples`. Draw each car as a box with a smaller box for its cabin towards
    the front, a flat road, and a post at each line in its signal's colour. Keys 1 and 2 choose a camera above the town
    or one at a street corner. For the first 2 s the source has no view, so that the town fills; after that it has the
    camera's cone. `--film` and `--shot` work as in `third_person`;
    with `EUC_TRAFFIC_CAMERA=street` they start at the corner. The engine ships no art: boxes only.

**Tests.** In `euc_population/tests/traffic_vehicles.rs` unless said, in a world with physics, `VehiclesPlugin` and the
Deterministic executor, ticked in full.

| Test | Shows | Control |
|---|---|---|
| `a_car_is_where_the_flow_says` | 40 cars, 5 minutes: on a straight, the car's nose is within 5 cm of the flow's front. No worse in the last minute than in the first. | *By hand*: set the path's speed to the car's own `speed_mps`, and it grows. |
| `a_new_path_moves_nothing` | At each tick where a path is made again, the car moves as far as in the ticks beside it, within 1 cm, and turns no more than 1 degree beyond its rate. | *By hand*: start the new path at its first point. |
| `another_way_is_taken` | A car held for room at a line draws again, and goes down the lane the flow says. | *By hand*: leave the next lane out of the key. |
| `vehicles_do_not_touch` | 100 cars on the grid, 5 minutes: the boxes of no two vehicles overlap, from `WorldTransform`. | The check finds two boxes put on each other. |
| `cars_come_and_go_out_of_view` | A source with a view drives down a long road for 5 minutes. No car appears or goes in view or within `min_spawn_m`. Id and seed are the record's, and some car comes alive twice. | *By hand*: leave out the second question about the moved place. |
| `the_end_of_the_road` | A car at a dead end stands while it is seen, and is a record soon after it is not. It is not put back on that lane. | *By hand*: allow lanes with no way on. |
| `a_street_unloads` | The cars on a chunk that goes leave in the same way. The others drive on. | The lost list is not empty. |
| `the_game_takes_a_car` | Made Full, despawned, or its path removed: the car leaves the flow, its path is gone, and the car behind moves up. | A car that nobody took stays. |
| `other_vehicles_are_as_before` | A Vehicle member whose archetype is not in the table gets no car. With no table, on an empty lane graph, the new call gives the same store hash and entities as `population_tick`. | One whose archetype is in the table gets one. |
| `no_road_no_car` | Members 20 m from any lane stay virtual, are tried once each dwell, and pedestrians still come at the full rate beside 500 of them. | *By hand*: let them count in `spawns_per_tick`. |
| `without_lanes_cars_stand` | `population_tick` for a second stops the cars; then they go on with no jump. | Speeds are above 0 before. |
| `nothing_is_added_to_the_schedule` | The world's system names are the same before and after traffic is installed and has run. | |
| `the_same_seed_the_same_town` | Two runs, 0 and 3 workers: the same flow hash, store hash and transforms, bit for bit. | Another seed differs. |
| `a_draw_avoids_a_lane_that_leads_nowhere` (`tests/traffic.rs`) | Of 200 seeds at such a corner none takes it; where it is the only way, all do. | *By hand*: the old draw. |
| `make_vehicle_is_spawn_vehicle` (`euc_vehicles`) | Same components as `spawn_vehicle` gives, at each fidelity. A dead entity and an unknown model are refused, and change nothing. | |
| `nearest_lane_is_the_nearest` (`euc_nav_build`) | 2,000 places over the grid, with and without a heading: the same lane and offset as a search of all lanes with `project`. | *By hand*: halve the reach. |
| `a_car_on_a_path_is_seen` (`euc_gameplay_net`) | A Kinematic vehicle on a `KinematicPath`, made networked: a client sees it move, within 0.5 m of where the server had it at the tick shown. It never predicts it. | A server that stops it. |

The POP-02 tests must pass as they are, except where a number was measured with the old draw. Say which.

**Bench.** `bench_traffic_vehicles` in `tests/bench.rs`, in ms a tick. The grid of 16 junctions; 150 live cars of three
models; `VehiclesPlugin` and physics in the world; 40 registered component types, 4 of them put on each car by the
hook. Fill it, run a minute, then time 1,000 calls of `population_tick_on_lanes` a sample. Tick the world after each
call, untimed. Print the worst tick, and the mean of `vehicles.follow` beside it. The fixture's plain test checks that
150 cars are live and moving. Target 1 ms, hard limit 1.5 ms. I expect well under 0.3 ms; if it is over 0.5 ms, find
out why before review.

**Settings.** None. The 12 m, the 4 a tick and the margins are constants beside the code. `pop.min_spawn_dist_m.vehicle`
stays not live (POP-11).

**Goldens.** None.

**Done when.** The tests pass and every control by hand fails as told; the bench is under its target; a person can run
the example; the affected pre-merge check, `check-server`, `check-code-pins` and `check-feature-tests` pass.

**Review.** The Decision Maker, with the film below. Person check:
`cargo run --release -p euc_client --example traffic`, or without a window `-- --film <dir>@600-1020/60`, which
writes eight pictures a second apart; once more with `EUC_TRAFFIC_CAMERA=street`. Look for: cars in their lane and on
the right side, gaps between them, queues at red, none inside another, none sliding sideways or jumping at a junction.
Put both sets of pictures in the pull request.

**Not in it.** Cars with bodies (POP-28), and cars that see the player, people or anything but cars (POP-27). Lane changes
(POP-15) and driving to a place (POP-23). Busier junctions (POP-16). Parked cars (POP-17). Making members to fill the streets
(POP-11): the game puts the records in the store. Drivers by district. Service units (POP-07). Saves (POP-08).
A `pop_*` tool for traffic.

**Limits to write down.**

- Cars further than 80 m from every source have no body on the server, and nearer ones have one since POP-28.
- A live car wanders; it does not drive to its record's destination. Back as a record, it goes there from where it is.
- A member whose trip goes straight across country gets a car only near a road. Give it routes on the lanes.
- A car the game took is still a member: the game keeps `MemberPose` current, or population takes the car away.
- The tick after lanes load or go costs the signals more (2.1 ms at 2,025 junctions, POP-02).

**Spec.** Population: "Traffic", "Data flow per tick", Performance budgets. Vehicles: "Fidelity LOD", VEH-D7.

**Built, and what differs from the text above.** The crate edge and the baseline entry are the Decision Maker's
approvals (`reviews/pop13-ruling.md`).

- `population_tick_on_lanes` tries at most 4 traffic members a tick (`TRIES_PER_TICK`). A try looks at every lane and
  car, and 400 members with no road would all try in one tick. In a town of 2,025 junctions a tick with 16 refused tries
  took 0.91 ms (worst 1.14) and one with 4 takes 0.29 ms (worst 0.46). With more than 480 traffic members near the
  player that find no road or room, the farther ones wait for as long as that lasts. A car that comes takes the place of the
  farthest other member only if none is to spare and it is nearer.
- `DriverParams` is `Copy` now, because `TrafficModel` is. `euc_population` links `tracing`, for the one warning.
- The path's three parts are measured as they are gathered, not by `left_m()` after each `extend`; the sums are the same.
- `a_new_path_moves_nothing` also asks that a new path goes at the car's own speed. Started at its first point, a path
  puts the vehicle in the right place all the same, at thousands of metres a second, so the places alone show nothing.
- `another_way_is_taken`: with the next lane left out of the key no vehicle goes wrong, for the path is made again when
  the front passes the line. The control fails because no path changes while its car stands.
- A car at the end of the road, or whose street unloaded, goes only when its nose and its tail are both unseen. The
  text of step 8 gave the one place the planner had, its nose, and a truck could vanish with its back half in view
  (`reviews/pop13-review.md`; `a_truck_goes_when_its_tail_is_out_of_view_too`).
- The planner takes the traffic resource, not a closure that says who drives. A closure could hold a plugin's code.
- `bench_traffic_vehicles` starts when all 150 cars are live, which is a minute or a little more: a record beside a busy
  line waits for a gap.
- Since POP-11 `come` passes over up to 3 pieces of lane too short for the car, to the lane they lead to: a record on
  one never came alive again.
- The example's source has no view for 5 s, not 2: a record that finds no room waits 2 s and tries again.
- The old draw was behind one number in the POP-02 tests: in `a_full_street_does_not_block_the_one_that_crosses_it` the
  street south was 300 m, which goes on past a cell edge, so no car would have drawn the short street east. It is 150 m.

Measured on the 4-core container this was built in: `bench_traffic_vehicles` 0.077 ms a tick (worst 0.14 to 0.61), with `vehicles.follow` at 0.045 ms beside it. In the tests a
nose is less than 0.1 mm from the flow's front on a straight, 100 vehicles drive five minutes with no two boxes
overlapping, in bends too, and a networked car is drawn at most 0.066 m from where the server had it.

### POP-14 Cars near the player drive themselves

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-29, BEH-12 | todo |

**Scope.** Outline, filed by `reviews/next3-ruling.md`, cut by `reviews/next5-ruling.md`; expand before starting. What is
left: cars that leave their line, to swerve, to drive on after a crash, to chase. Reduced and Full cars steer through
behaviour's driver task; split that out of BEH-12 first. To settle: who holds a car's place while it steers, and the
milestone of NAV-17, which measures these cars. A car that a player gets out of. A car goes round what stands in its
way: today one that must leave a lane that ends stands for good behind a road user who stands in the lane that goes on,
half way over or closed up to them (found by hand in POP-23, 96 of 120 starts with nobody else about).

### POP-15 Lane changes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-22 | review |

**Goal.** A car whose lane leads nowhere gets into one that goes on, and cars that let it in. A car behind a slow one,
or behind one that waits to turn, goes round it where there is a second lane. No two cars touch, and no street locks.

**Read first.** `reviews/pop15-ruling.md`. In `euc_population`: all of `src/traffic.rs`, `src/traffic_vehicles.rs`
(`drive`, `path_of`), `tests/traffic.rs` (`Watch`), `tests/support/roads.rs`. In `euc_nav`: `Lane::left`, `successors`.
In `euc_nav_build`: `link_neighbours`.

**Change.**

| File | What |
|---|---|
| `src/lane_change.rs` (new, private) | How long a change is, its curve, MOBIL's sum, which lane is needed. Pure functions with unit tests |
| `src/traffic.rs` | The state of a change, the pieces beside, when one begins, following on both lanes, asking and letting in, both lines, the hash, two counts |
| `src/traffic_vehicles.rs` | The path through a change, and the stretch in three parts |
| `tests/traffic.rs`, `tests/traffic_vehicles.rs`, `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| `tests/support/roads.rs` | Three lanes one way; a grid with its own lanes along x and along z; two lanes in a bend, by hand |
| `docs/guide/traffic.md`, the module spec, root `progress.md` | See "Changes elsewhere" |

**API.** Two counts, nothing else public:

```rust
pub struct TrafficStats {
    /* as before, and */
    /// Cars on their way from one lane to the one beside it.
    pub changing: u32,
    /// Cars that stand in a lane that leads nowhere until they can leave it.
    pub waiting_to_change: u32,
}
```

`DriverParams::politeness` and `change_threshold_m_s2` do what their comments say. Inside the crate:

```rust
/// The least length of a change is this and the body; it takes this long at speed.
const LEAST_M: f32 = 12.0;
const TAKES_S: f32 = 3.5;
/// So much of it is done before the car is past the back of one ahead on its old lane.
const PAST: f32 = 0.9;

pub(crate) fn change_m(length_m: f32, speed_mps: f32) -> f32;
/// The part of the way across at `p`, 0 to 1, and how fast it grows there.
pub(crate) fn across(p: f32) -> (f32, f32);

pub(crate) enum Side { Left, Right }
/// The side to go to and how many lanes, for a car in a lane that leads nowhere.
pub(crate) fn needs(lanes: &LaneGraph, lane: LaneId) -> Option<(Side, u8)>;

/// In `Car` and in `Covered`: the lane beside the piece, while the body is on both.
struct Beside { lane: LaneId, length_m: f32 }
struct Change { done_m: f32, length_m: f32 }

pub(crate) struct RoadKey { /* as before, and */ changes: u32 }
```

**Steps.**

1. *Pure parts* with their unit tests. `needs` follows `Continue` for up to `WAY` pieces; a lane that has not ended by
   then leads on. Only car lanes count. Keep the answer in the car: worked out when its lane changes, when it draws, and
   when the graph does.
2. *On both lanes.* `touches` gives the pieces beside too, with the front as far along as on its own piece, by the share
   of the length. So `note_pieces`, `last_on`, `fits` and `insert` see it at once. `gap_to` looks along both lanes when
   *this* car is the one that changes, and gives the smaller gap.
3. *Begin.* `change_lanes`, in `step` after `note_pieces` and before `decide_entries`; if anyone began, `note_pieces`
   again. The cars that look are those with `(tick + id) % max(1, hz / 4) == 0`. First with the list alone: the line,
   the pieces ahead and behind, the ones ahead on both lanes, the one behind on the same piece, MOBIL. Only a car that
   passes all of that asks every car, with the live state and not the list: D1's second row and the promised room.
4. *What begins.* Lane, `s_m` and covers become the new lane's, with the old ones beside. The way ahead is drawn anew.
   `gave_way_s`, `waited_s` and `held_at` are as for a new car. `turns` stays, `changes` goes up.
5. *Go on.* `advance` adds to `done_m`. Over a `Continue`, the piece beside goes on by its own, if it is still a
   neighbour. Into a connector, the front has none and the covers keep theirs. At `length_m` and the car's own, all are
   dropped.
6. *Follow.* `next_speed` takes the nearest car ahead on the old lane too, while less than `PAST` is done, over a cell
   edge if need be. It needs the graph for that.
7. *Both lines.* In `order_joining` and `decide_entries`, a car that changes sets the place, `began` and `held` of the
   line its old lane leads to as well.
8. *MOBIL*, for cars that need nothing. Accelerations are the least of the free road and following, on the lane's own
   limit; the line and the signal are the same for both lanes and stay out. The follower's part counts the car behind on
   the same piece only. The better of the two sides; if equal, left.
9. *Needed.* The stop before the end, `fits` up to there, "came too late" and "given up", the ask, letting in, 10 s of
   an open gap. The ones that ask are a small sorted list like `pieces`; `next_speed` looks at it on its way ahead, and
   only when it is not empty. A car that let one in in the last tick is held as `Behind` at its first line.
10. *`come_on`* puts no car where it needs a change that no longer fits. `insert` allows it.
11. *Pose, road and path* (D2, D4). In the change a point every metre on both lanes' lines, mixed by `across`. The
    pieces behind the front take part too.
12. *Hash and counts*, docs, pictures.

Only `sqrt`. No closure kept in a field. If a check is asked of all cars more than once a tick on average, find out why.

**Tests.** In `tests/traffic.rs` unless said. *By hand*: make the change, see it fail, put it back, and say so in the
PR. Do not loosen a touch test; if one fails, tell me which rule was short and by how much.

| Test | Shows | Control |
|---|---|---|
| Unit tests in `lane_change.rs` | The length for 4.5, 12 and 25 m at 0, 8 and 33 m/s. `across` is 0, 1/2, 1 with no slope at the ends. `needs`: none on a live lane, over two cell edges, two lanes over, none when all lanes end, not across a bus lane | Each names a case with the opposite answer |
| `nobody_stays_in_a_lane_that_ends` | Two lanes one way, one lane out to the left, 20 cars in each lane, lights and none. All 40 are through, nobody touches | *By hand*: `needs` gives none. 20 stand at the end |
| `a_full_street_lets_them_in` | The same street, fed so that both lanes stay full for 10 min. After the second car from the dead lane, never more than four from the other in a row; one in five of all that pass is from the dead lane; no car stands for 60 s (`reviews/pop15-full-street-ruling.md`). Print them | *By hand*: nobody lets one in. Each run fails at least one |
| `one_that_lets_another_in_keeps_to_it` (unit, `traffic.rs`) | The gap ahead is shut for 20 s. The one behind lets the asker in on every tick until the change begins | *By hand*: it stands no further back than `min_gap_m`. It drives on |
| `a_slow_car_is_overtaken` | A fast car 60 m behind one at half the limit, 600 m of two lanes: it is ahead at the end and never below 0.8 of its speed | The same with one lane: it stays behind |
| `a_car_that_waits_to_turn_is_passed` | Two lanes each way, oncoming traffic that never ends, one car waits to turn across. A car that comes from 80 m behind goes straight on and is through first | One lane each way: it waits |
| `two_go_for_one_gap` | Three lanes, a slow car ahead in both outer ones, two cars side by side that look in the same tick. The one with the lower id goes, the other finds it there. No touch | The same cars put in the other order: the same hash. Ids swapped: the other goes |
| `the_one_ahead_may_stop` | In a change, the one ahead on the new lane, then on the old one, brakes at 3 m/s² to a stand, begun at ten places of the change. No touch; when it drives on, the change ends | *By hand*: follow the new lane only. The old one's back is hit |
| `the_one_behind_is_not_cut_up` | A change that pays, with the next one behind at 13.9 m/s: in 200 gaps from 5 to 80 m, that one never brakes harder than 2.2 m/s² for it, and for the largest the change happens | *By hand*: leave out the last check. It brakes harder |
| `a_change_keeps_its_line` | Over a cell edge and in the bend: from tick to tick the pose moves no further than the speed says and 2 cm, turns no more than 3 degrees, and ends on the new lane | *By hand*: `s_m` is not turned into the new lane's. It jumps in the bend |
| `promised_room_stays` | Cars in the junction on their way to a lane with room for just them, and one beside that would gain by it. It waits, and nobody stands inside | *By hand*: no such check. `standing_inside` is over 0 |
| `a_car_between_two_lanes_holds_both` (unit, `traffic.rs`) | A car stands in a change, held at its line, with one behind it on the old lane. That one is held and claims nothing; one from another arm that crosses its way goes | *By hand*: one line only. The other arm waits |
| `one_that_comes_too_late` | A car is put 10 m before the end of the dead lane. It stands at the end and is in `at_end`; two behind it still get out | *By hand*: it does not count as the end. The two stand for good |
| `nobody_is_asked_for_ever` (unit, `traffic.rs`) | A car asks with the gap open and is kept from going. After 10 s the other drives on | The one that may go does, before that |
| `a_street_goes_in_a_change` | The next cell unloads and comes back. The car stands, nobody touches, and it ends the change | A car on the piece that went is in `lost`, as now |
| `ten_minutes_without_a_touch`, `a_full_town_keeps_moving`, `drivers_of_every_kind_do_not_touch` | As now with their numbers, and once more on a grid with two lanes each way along x and one along z, whose corners have dead lanes. Drivers of every kind have every politeness and threshold too. Each run prints and asserts how many changes it made | *By hand*: a car that changes is on its new lane only. The new runs must fail |
| `vehicles_do_not_touch`, `a_car_is_where_the_flow_says` (`traffic_vehicles.rs`) | Real boxes with lorries on the new grid, lights and none. In a change from standing, the nose is within 0.1 m of the flow's front | *By hand*: one stretch for the whole piece. Over 0.1 m |
| `a_new_path_moves_nothing` (`traffic_vehicles.rs`) | As now, where a change begins and at a cell edge in the middle of one | As now |
| `the_same_seed_gives_the_same_traffic`, `traffic_alloc.rs` | As now, on the new grid too | As now |

**Bench.** No new row, no baseline changed. Nothing else running.

| Bench | Now | Look into it over | Hard limit |
|---|---|---|---|
| `bench_minimal_traffic` | 0.040 ms | 0.06 ms | 0.3 ms (target 0.15) |
| `bench_traffic_density` | 0.177 ms | 0.21 ms | 1 ms (target 0.5) |
| `bench_traffic_vehicles` | 0.093 ms | 0.12 ms | 1.5 ms (target 1) |
| `bench_signals` | 0.002 ms | no change expected | 0.1 ms (target 0.05) |

The bench's town has two lanes each way in one row of streets only. So also print, without a limit, a tick of the same
150 cars on the new grid, the changes a minute, and how often all cars were asked. Over 0.09 ms there, find out why
before review.

**Settings.** None. The 12 m, 3.5 s, 0.9, 6 s, 10 s and the quarter of a second are constants with a comment each.
`nav.lane_change_length_m` stays what `route` plans with; this does not read it.

**Goldens.** None.

**Done when.** The tests pass and each control by hand fails as told; the benches are under their targets; the guide and
the spec say what is built.

**Review.** The Decision Maker, with:
- junctions passed, least by a car and longest stand of the towns of 150 and 250 cars, before and after, and on the new
  grid;
- both numbers of `a_full_street_lets_them_in`, changes needed and changes that paid, how many cars were given up (0
  expected in the towns);
- the longest time a car stood between two lanes;
- the benches, and what each control gave;
- pictures from above, not in the repository: a change at speed in six steps; a queue in a dead lane beside a full one;
  a car going round one that waits to turn.

**Not in it.** Cars with a place to go, and the lane for a turn that comes later (POP-23). Overtaking against the
traffic. Keeping to one side. Lanes that join on a slip road, beyond "the lane ends". Bus lanes. Indicators. The player
and parked cars (POP-27, POP-17). A driver who swerves for an emergency vehicle.

**Limits to write down.**
- A car that has closed up to one that waits cannot go round it: it needs 15 m and more. It changes on the way there or
  waits.
- In a queue, a car may stand across two lanes until the queue moves.
- A dead lane too short to turn out of still ends in a stand, as before. Do not build one under 30 m.
- A lane that ends is known only within eight pieces of road.
- A car that lets one in slows the lane it is on.
- Two cars from both sides into a full middle lane are not fair: one side can wait for minutes.
- A body of 25 m has no room to spare beside another one in lanes of 3 m.

**Spec.** "Traffic": driver model; what to build item 11.

**Built, and what differs from the text above.** No protected file, crate edge, code-pin row, setting or crate. The
rulings are `reviews/pop15-ruling.md` and `reviews/pop15-full-street-ruling.md`.

- **Past the one ahead** is 0.9 of the change, `min_gap_m` and 1 m. The model only nears its standing distance, so
  without the metre a car stands across two lanes just short of being past.
- **While a car asks, the room of the lane beside it ends at its back**, and an ask begins only when the cars on their
  way there still have the room they were promised (`one_that_asks_ends_the_room`).
- **One that lets another in stands 1 m further back** than its own distance. Without it, it dropped the asker by a
  rounding error and drove on: a car in a dead lane then stood for 298 s in a town,
  now 101 s at most in 72 runs of 30 minutes. `one_that_lets_another_in_keeps_to_it`.
- **A car changes for a quicker lane unless that one needs leaving and its own does not.** On a street whose lanes all
  end, as at the edge of what is loaded, none is worse than another.
- **Two changes one after the other need a car's length between them**, for the body to be straight again.
- The 10 s of an open gap count only while somebody lets the car in and nobody is beside it.
- **A member that comes alive near the end of a dead lane comes on the lane beside it**, and one on such a lane comes
  no faster than lets it stop before the place where it must change.
- **The limit of `a_full_street_lets_them_in` was changed.** It was one from the dead lane for every three that pass.
  With green for ever 39 of 159 came, one too few. The street settles at exactly one for every three, so the first and
  last cars alone decided it. Counted over the whole run the limit is now looser, one in five; the other two are new or
  stricter. Before it settles five pass in a row: four before the asker had stood for 2 s or too near to stop, the
  fifth with one of those between them until it was 0.7 m too near.
- **A car that needs two changes** slows for the second one during the first, and begins the first only if it can stop
  where the second one begins (review, M1). Without that it came out of the first too fast, was given up and stood at the
  end for good. `a_street_that_loses_two_lanes_lets_all_through`, `one_that_comes_late_and_fast_makes_both_changes`.
- **The car ahead is the one with the nearest back, not the nearest front** (review, M2). A long one that goes round a
  standing one has its front past it and its back still behind; the next one drove into its side.
  `a_long_one_that_goes_round_is_seen_behind_the_one_it_passes`, with bodies 2.5 m wide.
- **A car between two lanes holds its old line however far off it is** (review, S1).
  `a_changer_far_from_its_line_holds_it`.
- `the_one_ahead_may_stop` also brakes at 5 m/s² on the old lane: at 3 m/s² the rule for the first tick is enough.
- The nose of a car in a change is within 0.1 m of the flow's front along the road and 0.15 m across it: the flow's
  point is on the line, the nose ahead of the front axle.
- The full town with lights runs with seeds 7, 8 and 9. Seed 7 has a stand of 257 s in a street of one lane. It ends,
  no changer took room from it, and 40 other seeds have 51 to 165 s with changes and 48 to 165 s without.

| Junctions passed (least by a car; longest stand) | Before | Now | On the new grid |
|---|---|---|---|
| 150 cars, 10 min, default lights | 2,141 (8; 51 s) | 2,212 (9; 33 s) | 2,248 (7; 60 s) |
| 150 cars, no lights | 3,712 (16; 26 s) | 3,738 (16; 25 s) | 3,453 (15; 62 s) |
| 150 cars, every arm green | | 3,875 (19; 28 s) | 3,344 (11; 142 s) |
| 250 cars, 20 min, default lights, seed 7 | 4,273 (11; 97 s) | 4,329 (6; 257 s) | 4,525 (6; 97 s) |
| the same, seeds 8 and 9 | | 4,514 (10; 90 s), 4,404 (11; 56 s) | |
| 250 cars, no lights | 7,969 (21; 35 s) | 8,152 (24; 30 s) | 6,936 (13; 90 s) |

On the new grid 24 seeds each of 150 cars, and of 250 with lights and with none: nobody was given up and nobody stood
at the end of a lane; the longest stand was 176 s, in a lane that ends 101 s, and between two lanes 82 s, in a queue. A full street beside a lane
that ends: 39 of 159 with green for ever, longest stand 8 s; 14 of 56 with green for 12 s in 40, 32 s. Of 400 cars at
most 7 change in one tick. All cars are asked in 0.4 % of ticks for 150 cars, 2.3 % on the new grid and 3.6 % there
with no lights.

*By hand* each of these fails as it should: no lane needs leaving; nobody lets one in (1 of 56 comes, a stand of 567 s);
following on the new lane only (at 5 m/s²); no last check behind (3.5 m/s² where 2.2 is the most); `s_m` not turned (a
jump of 0.28 m in the bend); no promised room; one line only; one that came too late is no end; nobody given up (30 s);
a car on its new lane only (cars touch); one stretch for the path (0.18 m); no room kept for one that asks; no metre for
the one that lets in; either half of the rule for two changes left out; the nearest front in place of the nearest back.

*One more limit*: at the edge of what is loaded every lane ends, so no car there needs to leave one. When the next cell
comes, a car in the last metres of a lane that does end is past its place. It stands until nobody sees it.

| Bench, 4-core container, one after the other on one day | Now | Before |
|---|---|---|
| `bench_minimal_traffic` | 0.049 to 0.050 ms, worst tick 0.17 to 0.19 | 0.046 to 0.047 ms |
| the same cars on the new grid | 0.051 to 0.052 ms, worst tick 0.21 to 0.24; 33 changes a minute | |
| `bench_signals` | 0.0024 ms | the same |
| `bench_traffic_density` | 0.211 to 0.219 ms, worst tick 1.1 to 1.4 | 0.199 to 0.200 ms |
| `bench_traffic_vehicles` | 0.106 to 0.107 ms, worst tick 0.27 to 0.40 | 0.103 to 0.104 ms |

`bench_traffic_density` is over the 0.21 ms at which to look into it: the machine was about 13 % slower than when 0.177
was measured, and the change adds 6 to 10 %. Asking where a lane leads after the cheaper checks took 0.01 ms off; the
rest is not explained (POP-24). One tick of 2.9 ms before the fixes did not come again in three runs.

### POP-16 Busier junctions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-13 | review |

**Goal.** Opposite arms of a junction are green together. A car that turns across oncoming traffic waits for a gap. A
junction can do without lights. Lights of a town do not change in step. No two cars touch, whatever the lights
say, and a full street cannot lock the town.

**Read first.** `reviews/pop16-ruling.md`. In `euc_population`: `src/signals.rs`, `src/traffic.rs` (`decide_entries`,
`fits`, `next_speed`, `note_occupied`), `tests/traffic.rs`, `tests/support/roads.rs`. In `euc_nav`: `connector_at`,
`LaneConnector`, `signal_state`.

**Change.**

| File | What |
|---|---|
| `src/signals.rs` | `ArmSet`; phases of several arms; the default pairs; `SignalPlan::none`; starts from the id |
| `src/junctions.rs` (new, private) | Conflict of two connectors, near, time to a line, the order. Pure functions with unit tests |
| `src/traffic.rs` | `decide_entries` in the order of D4 with claims; `Hold::Way` and `Hold::Behind`; two new fields of a car |
| `src/lib.rs` | Export `ArmSet` |
| `tests/traffic.rs`, `tests/traffic_alloc.rs`, `tests/traffic_vehicles.rs`, `tests/bench.rs` | Below |
| `tests/support/roads.rs` | A junction with its own radius, and a street with its own limit |
| `euc_client/examples/traffic.rs` | The middle junction has no lights and no posts |
| `docs/guide/traffic.md`, the module spec, `population.settings.ron` | See "Changes elsewhere" |

**API.**

```rust
/// Arms of a junction, 0 to 63.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArmSet(u64);
impl ArmSet {
    pub const fn none() -> Self;
    /// None for an arm over 63.
    pub fn with(self, arm: u8) -> Option<Self>;
    pub fn of(arms: &[u8]) -> Option<Self>;
    pub fn has(self, arm: u8) -> bool;
    pub fn iter(self) -> impl Iterator<Item = u8>;
}

/// The arms that have green together. They may cross: cars give way to each other.
pub struct SignalPhase { pub arms: ArmSet, pub green_s: f32 }

/// The phases in order. With no phases the junction has no lights.
pub struct SignalPlan { pub phases: Vec<SignalPhase> }
impl SignalPlan {
    pub fn none() -> Self;
}

pub struct TrafficStats {
    /* as before, and */
    /// Cars that wait for another one's way through a junction.
    pub held_by_way: u32,
}
```

`SignalPhase::arm` goes. Nothing outside `euc_population` uses it.

**Steps.**

1. *Phases.* `validate` refuses an arm in two phases, a phase with no arm and a green outside 1 to 120 s. It takes an
   empty plan. `fits`: no phases, or the phases hold exactly the arriving arms. Amber lasts as long as the longest of
   the phase's arms. A phase's slots change in one tick. A junction with an arm over 63 runs as one without lights.
2. *Default plan.* For each arm, the heading at the end of its first lane (lowest `LaneKey`). Going up through the
   arms, pair an arm with the one still free whose heading is the most opposite, if the dot product on the ground is
   -0.866 or less. Read headings only for a junction that is new or whose arms changed.
3. *Starts.* D7. A junction that stayed keeps its phase and time, as now.
4. *No lights.* The slots are `Off`. A plan with phases that follows one without starts with red for all until the
   junction is empty. A plan with none that follows one with phases starts after amber and clearing.
5. *One phase* stays green. `set_plan` ends it in the next tick; today `u64::MAX` would keep the old plan.
6. *Claims.* In `decide_entries`: list as now, but out to `look_m` or near, whichever is farther. First, for each car
   that is in: claim and promise room. A body that still covers a connector claims it too; look the connector up as
   `Car::road` does. Then work out the order of D4. In a sweep by distance to the line, a car's place in the order is
   the later of its own, that of the car ahead in its lane for this junction, and its own at the junction before. Sort
   once by place, distance, id, hop. Decide each car once.
7. *What holds a car*, first that is true: `Signal` (amber or red; not at amber for a car that has given way and stands
   first), `Room`, `Behind` (the car ahead is held at this line), `Way` (a claim, or a car with no gap). A car that is
   held promises nothing and claims nothing. A held car is not decided at junctions further on.
8. *Two new fields.* `gave_way_s`: grows while a car stands held by `Way` at its first line, and is 0 again when it
   enters. `held_at`: the lane at whose end it was held in the last tick (D3, rule 4). Both go in `state_hash`.
9. *Room.* `Hold::Room` and drawing another way after 2 s stay as they are, for a car behind another one too. A car held
   by `Way` or `Behind` does not draw again.
10. *The curves.* Nine points of each connector, on the ground, as f64, in scratch that is kept; only for claims and
    near cars, and only at a junction with cars of two arms. Two lines cross or their pieces are nearer than the
    limit. Only `sqrt`. If real vehicles touch in the test, make the 3.0 m or the bend larger. Never loosen the test.
11. *`occupies`* and "green waits for an empty junction" stay. Claims make them no longer needed for safety, but a new
    green into an empty junction is quicker for everybody.
12. *Docs*, the example and the pictures.

**Tests.** In `tests/traffic.rs` unless said. The ones marked *by hand* have a control that needs a change in the code:
make it, see it fail, put it back, and say so in the PR.

| Test | Shows | Control |
|---|---|---|
| `ten_minutes_without_a_touch` | 150 cars, 16 junctions, 10 min, nobody touches. Three runs: default lights; every plan `none`; every arm of every junction green for ever | *By hand*: no claims. The second and third run must fail. This replaces today's control with the lights off |
| `drivers_of_every_kind_do_not_touch` | The same for 100 drivers, 3 to 15 m, with default lights and with none | *By hand*: `bend` is 0, or say that this alone does not fail |
| `vehicles_do_not_touch` (`traffic_vehicles.rs`) | Real boxes, with trucks, opposite arms green, and once with no lights | *By hand*: no claims |
| `a_full_town_keeps_moving` | 250 cars on `grid(4, 100)`, 20 min, default lights and none. No car stands for 240 s, and each passes 5 junctions | *By hand*: cars enter without room. It must lock |
| `a_full_street_does_not_block_the_one_that_crosses_it` | As now, and with no lights | As now: `held > 0` and the count in the street |
| `opposite_arms_are_green_together` | On `cross`: phases {0, 2}, {1, 3}; on three streets a pair and one alone; all slots of a phase change in one tick; never a slot of the other phase | A game's plan of four phases shows one arm at a time, in its order |
| `two_arms_at_once_move_more` | 40 cars on each of two opposite arms and 5 min: at least 1.4 times the cars through than with four phases of one arm | The run with four phases is the control |
| `a_turn_across_waits_for_a_gap` | One car turns across a line of ten at green. It enters after the last one near. No oncoming car goes below 0.9 of its wanted speed | The same car alone does not stop |
| `cars_behind_do_not_lock_two_turners` | Two opposite cars turn across, each with one behind that goes straight. All four are through in 20 s | *By hand*: decide a follower without its leader |
| `two_turners_that_cross_do_not_lock` | Lines 8 m from the centre: the two ways conflict, one goes and then the other, no touch | At 14 m both go at once |
| `a_long_line_does_not_shut_a_turn_out` | Oncoming traffic never ends. With lights the car is through by the end of the second amber; with none within 40 s | *By hand*: neither the amber rule nor the 20 s |
| `the_faster_road_goes_first` | No lights, 50 against 30 km/h, both arrive together: the faster one keeps its speed | With equal limits, moving the other car 5 m nearer changes who goes first |
| `a_lorry_takes_more_room` (unit test in `junctions.rs`) | D2's table: each pair at 14 m and 8 m, 4.5 m and 12 m long | The two lengths differ for straight and near turn |
| `lights_do_not_change_in_step` | `grid(20, 100)`, 400 junctions, 5 min from loading: at most 5 % change in one tick, and the same ticks in a second run | *By hand*: start with full greens. All change at once |
| `a_plan_is_kept_and_checked` | As now with `ArmSet`; none is taken, and comes and goes in a loaded junction; one phase ends for a new plan | The refused plans in the list |
| `one_arm_at_a_time_has_green` | As now, with a plan of one arm a phase set first | As now |
| `green_waits_for_an_empty_junction`, `a_lone_arm_stays_green` | As now | As now |
| `the_same_seed_gives_the_same_traffic` | As now, and with no lights; the hash has the two new fields | Another seed gives another hash |
| `traffic_alloc.rs` | No allocation in a warm minute, with default lights and with none | As now |

If 250 cars lock the town at `1bb2b25e` too, lower the number to what passes there, and tell me both numbers.

**Bench.** No new row. In `tests/bench.rs`, measured with nothing else running:
- `bench_minimal_traffic` (150 cars, 16 junctions): target 0.15 ms, limit 0.3 ms, both as now. Print how many cars were
  near and how many pairs were compared in the mean tick. Over 0.08 ms, find out why before review.
- `bench_signals` (2,025 junctions): target 0.05 ms, limit 0.1 ms. The worst tick, printed, is to be under 0.05 ms;
  today it is 0.15 ms. The tick after a chunk came, printed, may not go over 3 ms; today it is 2.1 ms.
- `bench_traffic_vehicles` and `bench_traffic_density` stay under their targets.
- `the_fixtures_do_their_work` counts green slots; it now counts junctions that have green or are changing, and says
  that every junction has changed after `TICKS` or a longer run.

**Settings.** None goes live. The 4 s, the 20 s, 3.0 m and the first green of 3 s are constants with a comment each.

**Goldens.** None.

**Done when.** The tests pass and each control by hand fails as told; the benches are under their targets; the example
runs with no lights at the middle junction; the guide and the spec say what is built.

**Review.** The Decision Maker, with the numbers of all four benches, the ratio of `two_arms_at_once_move_more`, the
longest stand of `a_full_town_keeps_moving`, what each control by hand gave, and three pictures of the example from
above: opposite arms at green with a car waiting to turn across; the same street a cycle later, to see how long the line
is; the junction without lights with cars from two streets. Keep them out of the repository.

**Not in it.** Greens that grow with the line, green waves, `force_phase` (POP-19). Congestion (POP-20). Which junction
has lights, right-before-left, stop signs (POP-21). Lane changes (POP-15). The player, people on the road and emergency
vehicles (POP-27 and dispatch). Lights for people on foot (with POP-06).

**Limits to write down.**
- A car claims its whole way through until its rear is out, so one that turns waits a little longer than a driver would.
- Claims know the traffic's own cars only. A car the game took, a parked one that was moved and the player hold none; cars stop for them (POP-27).
- With no lights a car does not slow down to look. It brakes only for a car that is there.
- Equal roads have no right-before-left.
- A long lorry that turns the near way takes turns with oncoming traffic.
- Where a street loads or goes with a car already at its line, the car may get another way and claims that. This is at
  the edge of what is loaded.
- In a block shorter than a car, the car stands with its tail in the junction behind it, as before. Two of these in a
  ring can lock. Do not build such blocks.

**Spec.** "Traffic": signals and junctions; what to build items 10 and 11; the API sketch; Performance budgets.

**Built, and what differs from the text above.** No protected file, crate edge or code-pin row changed. The ruling is
`reviews/pop16-ruling.md`.

- **A car that has given way for 20 s also keeps its way free.** Step 1 of D4 put it first in the order, and that was
  not enough: in a line of cars that never ends there is always one too near to stop, so it found its way claimed at every
  tick, at any patience. Now a car that is held by `Way` after 20 s claims its way all the same. The others that
  can stop do, those that are in drive out, and it goes (`a_long_line_does_not_shut_a_turn_out`, which fails without it).
- **Two arms at once move twice as many cars only where they go straight on:** 74 against 37 in 5 min. With turns
  drawn, as traffic does, it is 46 against 37, so 1.24 times and not 1.4. A third of the cars turn across, and one that
  waits holds up the ones behind it in the one lane there is. The test asks for 1.8 and 1.2.
- **Two that had both given way for 20 s took each other's turn.** The one let in stopped counting, so the other
  overtook it in the order, and they swapped every few ticks and crept. Now the time of a car past 20 s grows until it
  enters (`two_that_have_waited_do_not_swap`; found by `reviews/pop22-ruling.md`). With no lights 150 cars went from
  2,602 to 2,813 junctions in 10 min and the longest stand from 158 s to 33 s; 225 cars from 5,374 to 5,736 and from
  181 s to 55 s.
- In the closed town of 16 junctions 150 cars pass 1,838 junctions in 10 min (1,745 before); with no lights, 2,813.
- **`a_full_town_keeps_moving` has 225 cars, not 250.** Neither locks. With 250 and the default lights the unluckiest
  car passes 4 junctions in 20 min and not 5 (longest stand 93 s), and with no lights all pass 16 or more (45 s). At
  `1bb2b25e` 250 cars passed 9 or more (142 s). So in a very full town the unluckiest car does worse than before; the
  town as a whole does not. The test looks for touches in every sixth tick.
- The curves are kept from one tick to the next while the graph stays as it is, at most 8 for each car. Looked up
  afresh in every tick they took a quarter of the time at 2,025 junctions.
- `a_turn_across_waits_for_a_gap` has six cars, not ten: ten take longer than the 20 s after which the turner goes first.
- `drivers_of_every_kind_do_not_touch` passes with `bend` at 0 too. `a_lorry_takes_more_room` is what fails.
- `ten_minutes_without_a_touch` fails without claims in all three runs, the default lights too. Its run with every arm
  green has other cars: every street has one limit, so with the same cars it is the run with no lights.
- From the review: `a_skew_junction_keeps_cars_apart` (arms at 0, 50, 180 and 240 degrees, bodies of 4.5 and 12 m, no
  lights, 5 min; fails without claims) and the unit test `a_held_car_keeps_its_line_over_a_cell_edge`. The line a car is
  held at is noted before the cars move: noted after, a car that passed a cell edge in that tick named the wrong lane.
- `less_density_empties_out_of_view` (POP-11) compares with 1 in 2 cars, not 1 in 3: at full density 28 cars leave in the
  minute, for they move more.
- `lights_go_out_and_come_back` is a test of its own. The amber rule asks only that the car has given way and is the first at its
  line, not that it stands: once it moves it would be held again.
- Letting the car that has given way longest go first, among equals, was tried and is worse: 150 cars passed 835
  junctions in ten minutes, not 1,838, and stood up to 269 s, not 67. The order stays as ruled. That was measured before
  the fault above was fixed.
- Leaving a car that is already in out of its followers' place in the order was tried too: with the lights 1,882
  junctions, but with none 2,715, not 2,813, and a stand of 45 s, not 33.
- How many cars were near and how many pairs were compared was measured with a counter that is not in the code.

Measured on the 4-core container this was built in:

| Bench | Now | Before |
|---|---|---|
| `bench_minimal_traffic` | 0.034 ms, worst tick 0.21 to 0.29 (69 cars near a line, 9 pairs of curves) | 0.022 ms |
| `bench_signals` | 0.002 ms, worst tick 0.017 to 0.073; after a chunk came 2.6 to 3.0 ms | 0.0016 ms, worst 0.15; 2.1 ms |
| `bench_traffic_density` | 0.170 to 0.178 ms, worst tick 0.78 to 0.94 | 0.116 to 0.122 ms, worst 0.67 to 0.77 |
| `bench_traffic_vehicles` | 0.077 to 0.082 ms, worst tick 0.14 to 0.34 | 0.077 ms |

At most 7 of 400 junctions change in one tick. Of the controls by hand, all fail but the one named above.

### POP-17 Parked cars

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-13, POP-11 | review |

**Goal.** Streets with parking lanes have cars standing in them, as many as the district wants at the hour. They are
the same cars when the player comes back. Near the player they are real vehicles: they stop a person and a shot, and a
game can let the player drive one off. None stands in the way of traffic, and none appears or goes in view.

**Read first.** `reviews/pop17-ruling.md`, `reviews/pop17-settle-ruling.md`. In `euc_population`: `src/plugin.rs`, `src/tiers.rs` (`unseen`),
`src/traffic_density.rs` (`count`, `find_slots`), `src/profile.rs`. In `euc_vehicles`: `src/place.rs`, `src/spawn.rs`,
`src/rest.rs`.

**Change.**

| File | What |
|---|---|
| `euc_vehicles` `src/place.rs`, `src/model.rs`, `src/lib.rs` | `spawn_standing_vehicle`, `vehicle_pose`, `VehicleModel::rest_height_m`, `VehicleModel::rest_pitch_rad` |
| `euc_population` `src/parking.rs` (new, private) | Spots of a lane; what stands in one. Pure functions with unit tests |
| `euc_population` `src/parked_cars.rs` (new) | `ParkedCars`, `ParkedCar`: the list, the entities, what went |
| `euc_population` `src/profile.rs` | `parked` |
| `euc_population` `src/member.rs` | Two hooks |
| `euc_population` `src/plugin.rs`, `src/lib.rs`, `AGENT.md` | The step; exports |
| `euc_population` `tests/parked_cars.rs` (new), `tests/parked_alloc.rs` (new), `tests/bench.rs`, `tests/support/roads.rs` | Below |
| `euc_vehicles` `tests/place.rs` | One test |
| `euc_client` `examples/traffic.rs` | Parking lanes in the town, and cars in them |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write` |
| `docs/guide/traffic.md`, the module spec, root `progress.md` | See "Changes elsewhere" |

**API.**

```rust
// euc_vehicles
/// A new vehicle that stands on its springs on the ground at `at`, or none: refuses what `spawn_vehicle` and
/// `place_vehicle` refuse, and then nothing is left behind. Call it where `place_vehicle` may be called.
pub fn spawn_standing_vehicle(
    world: &mut World, model: AssetId, at: WorldPos, yaw: f32, fidelity: Fidelity,
) -> Result<Entity, VehicleError>;
/// Where a vehicle's chassis is and how it is turned. For crates that do not know physics.
pub fn vehicle_pose(world: &World, vehicle: Entity) -> Option<(WorldPos, Quat)>;
impl VehicleModel {
    /// How far its origin is above level ground when it stands.
    pub fn rest_height_m(&self) -> f32;
    /// How far its nose is up when it stands on level ground.
    pub fn rest_pitch_rad(&self) -> f32;
}

// euc_population
/// A place to park: a lane of kind `Parking`, and which 6 m of its road.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpotKey { pub lane: LaneKey, pub index: u32 }

/// On the entity of a parked car. While it is there, population may take the car away unseen.
/// Remove it to keep the car.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParkedCar { pub spot: SpotKey, pub archetype: ArchetypeId, pub appearance_seed: u64 }

/// One parked car, near or far. A game draws those with no entity itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownCar {
    pub car: ParkedCar,
    pub vehicle: AssetId,
    /// Of the chassis' origin, as a vehicle's `WorldTransform`.
    pub pos: WorldPos,
    pub rotation: Quat,
    pub entity: Option<Entity>,
}

/// The parked cars round the sources, on the ticks of `population_tick_on_lanes`. A resource. Needs
/// `PopulationTables` and `DistrictMap`; does nothing without them. Traffic is not needed.
#[derive(Clone, Debug)]
pub struct ParkedCars {
    /// The most entities, round all sources together. 64.
    pub max_bodies: u32,
    /* private */
}

impl ParkedCars {
    /// Which vehicle each archetype is. The same seed parks the same cars.
    pub fn new(world_seed: u64, models: BTreeMap<ArchetypeId, AssetId>) -> Self;
    /// Ascending by spot.
    pub fn shown(&self) -> &[ShownCar];
    /// Goes up when `shown` changes.
    pub fn revision(&self) -> u64;
    pub fn stats(&self) -> ParkedStats;
}

/// `without_ground`: cars near enough for a body whose place refused one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParkedStats { pub spots: u32, pub shown: u32, pub bodies: u32, pub without_ground: u32, pub gone: u32 }

pub struct PopulationProfile {
    /* as before, and */
    /// The share of a street's parking spots that are taken, `base` 0 to 1, by the hour.
    #[serde(default = "none_parked")]
    pub parked: DensityCurve,
}

pub trait MemberHooks {
    /* as before, and, each doing nothing by default */
    /// A parked car has its entity, at rest: paint it, make it networked, make it one to get into.
    fn parked(&self, world: &mut World, entity: Entity, car: &ParkedCar) {}
    /// Before population despawns it.
    fn unparked(&self, world: &mut World, entity: Entity, car: &ParkedCar) {}
}
```

**Steps.**

1. **`euc_vehicles`.** `spawn_standing_vehicle` spawns, finds the standing place with `place.rs`'s own code, writes it,
   and gives the entity its `Wheels` as they stand. `Standing::place` only overwrites `Wheels` that are there, and a new
   entity has none yet. On a refusal it despawns. `rest_height_m` is the stance's height.
2. **The spots of a lane** (`parking.rs`). `SPOT_M` 6. Spot `k` is the road from `6k` to `6k + 6` metres, for both ways
   of travel. Map it onto the lane by the share of its road distance, as the lane is longer or shorter in a bend.
   Leave out a spot
   - that is not wholly in this lane (at the edge of a cell one spot is lost);
   - within 5 m of an end of the lane where no parking lane goes on, either end. Where the next cell is not
     loaded, the spot waits: it is made when the lane goes on. It is not taken back when that cell goes;
   - whose real length is under 5.4 m, or where the lane's line leaves the straight between the spot's ends by more
     than 0.2 m;
   - whose strip comes nearer than 0.1 m to the strip of a car, bus, bike, tram or rail lane of *any* road. The strip
     is the lane's line and half its width. For the spot take half the widest car that fits (step 3).

   A lane written as `Both` is two lanes in one place. Use only the one with `reverse: false`.
3. **What stands in a spot.** Seed: `mix64` over the world's seed, a constant of its own and the key (road, lane, way,
   index), then an `Rng` stream for the draws, always in this order: taken, model, place, appearance.
   - *Taken* if the draw is below `parked.at(hour) * district.density_scale * density_scale`, held to 0 to 1. The
     district is the one at the spot's middle.
   - *Model*: by the weights of the profile's `Vehicle` archetypes, of those only that have a model in the table that is
     loaded, up to 0.8 m shorter than the spot and 0.2 m narrower than the lane. None: the spot is empty. One warning
     for each archetype whose model is not loaded.
   - *Place*: up to 0.25 m along and as far across as the lane leaves free, less 0.05 m, so a row does not look ruled.
     Always 0.3 m or more from the spot's ends. It faces the way of the lane, and pitches with it.
4. **When lanes come and go.** Look when `LaneGraph::revision` changes. Make the spots of at most 2 lanes a tick, those
   nearest a source first. A lane that goes takes its spots with it, but a car on the list stays until it may go unseen.
5. **The list.** Each lane has its turn twice a second. For each of its spots:
   - *Comes*: it is taken, not gone (step 7), within `minimal_m` of where a source is or will be
     (`TierSource::places`), and `unseen` at its front and its rear.
   - *Goes*: it is further than `minimal_m * (1 + band)` from all of those, or no longer taken, or its lane went; and
     `unseen` at both ends. One with an entity gives that up first, and only if it is still ours (step 7).

   Two cars of two lanes that would overlap cannot both come: the first by key stays.
6. **The entities.** Every tick, before the list, look at each entity (step 7). Then at most 2 come a tick, nearest
   first: a car on the list within 80 m of where a source is or will be, seen or not. If there are `max_bodies`, it
   takes the place of the furthest that is 16 m further off and still ours. An entity further than 96 m from all of
   them is despawned if it is still ours, seen or not. A car whose place is refused stays on the list without an entity
   and is asked again after 2 s.
7. **Still ours**: alive, has its `ParkedCar`, `Reduced`, whole (`VehicleDamage::is_whole`), and within 0.25 m and 3
   degrees of where it was set down. If not, it is off the list at once and its spot is *gone* for 20 minutes. If it is
   alive and has its `ParkedCar`, keep it apart and despawn it when it is `unseen` at both ends and
   `minimal_m * (1 + band)` from every source. At most 256 are gone at a time; the one gone longest comes back first.
8. **The tick.** After everything else in `population_tick_on_lanes`, on the world itself, between ticks as
   `place_vehicle` asks. `population_tick` has no lanes: the list stands still, and step 7 goes on.
9. **The hour** is `DensityInputs::of_world`'s, as for traffic.
10. **The example.** `roads.rs` gets a way to add parking lanes to a street (2.3 m wide, beside its outer lanes) that
    changes nothing of the streets there are. The town of the example gets them on every street, at 0.6. Draw a car of
    the list as a box in its appearance's colour, and one with an entity from the entity. Nothing else tells them apart.
    Key 3 walks a camera down a street at 1.5 m/s.

**Tests.** In `tests/parked_cars.rs`, in a world with physics, `VehiclesPlugin` and flat ground, ticked in full, unless
said.

| Test | Shows | Control |
|---|---|---|
| `nothing_parks_without_a_parking_lane` | The grid of the traffic tests, share 1, five minutes: no car. | The same grid with parking lanes has cars. |
| `as_many_as_the_district_wants` | Shares 0, 0.3, 0.6 and 1 on a town of 400 spots or more: within 5 points. Two districts, each its own. | *By hand*: leave the district's scale out. |
| `no_car_touches_traffic` | 150 cars with lorries and changes of lane, share 1, ten minutes: no traffic vehicle's box touches a parked one's, at their real sizes, nor do two parked ones. | *By hand*: no 5 m at the ends. Say if it holds without them, and keep them all the same. |
| `a_spot_in_a_driving_lane_is_left_out` | A parking lane drawn 0.5 m into a car lane, one that crosses another road, and one over a bike lane: no spot there, the rest are. | *By hand*: only lanes of the same road. |
| `the_same_cars_come_back` | Go 1,500 m away and return: the same spots, models, seeds and places, bit for bit. | Another world seed differs. |
| `the_cells_come_in_any_order` | Chunks loaded forwards, backwards and one a second: the same list in the end. | *By hand*: count spots from the lane's own start. |
| `nobody_sees_one_come_or_go` | Walk, drive at 14 and 33 m/s and turn round, with a view of 7/8 of `minimal_m`, while the hour goes from full to empty: no entry comes or goes in view or within `min_spawn_m`. | *By hand*: leave out the rear. |
| `the_street_ahead_is_full` | On that drive, of the spots that should be taken within 300 m ahead 95 % are on the list. | Without the source's velocity at 33 m/s. If that holds too, use a shorter `minimal_m`. |
| `a_near_one_is_where_the_far_one_was` | When an entity comes or goes, its pose and the list's differ by at most 5 cm and 1 degree, on level ground and on a slope of 5 %. | *By hand*: leave `rest_height_m` out. |
| `they_stand_and_sleep` | 40 of them for a minute: each is within 12 mm of where it was set down until it sleeps and within 0.1 mm of that from then on, and all sleep within 3 s. | One that is pushed wakes. |
| `a_person_and_a_shot_stop_at_one` | A sweep of a capsule and a ray meet the chassis within 80 m. | At 100 m they meet nothing. |
| `one_that_is_driven_off` | Give one throttle, or push it 0.3 m, or damage it: off the list that tick, the entity lives, its spot is empty for 20 minutes and until unseen, then full again. | One that nobody touched stays. |
| `one_that_is_left` | A moved car 500 m off and unseen goes. One without its `ParkedCar` stays for good. | At 400 m it stays. |
| `no_more_bodies_than_allowed` | `max_bodies` 10 in a full street: the ten nearest within 16 m, never 11, and no swapping back and forth at one place. | *By hand*: no 16 m. |
| `no_ground_no_body` | Without ground under a street, cars are on the list only. When it comes, they get bodies within 3 s. | `without_ground` is above 0 before. |
| `it_adds_nothing_by_default` | An old profile file reads as before and parks nobody. The traffic tests' flow and store hashes with `ParkedCars` at share 0 are those without it. | |
| `the_same_seed_the_same_street` | Two runs, 0 and 3 workers: the same list, entities and transforms, bit for bit. | |
| `a_new_vehicle_stands_at_once` (`euc_vehicles`) | In the 3 s after `spawn_standing_vehicle` it moves at most 12 mm on level ground and 40 mm on 10 degrees (the truck and the bicycle 70 mm), and turns at most 2 degrees (those two 3). Before the first tick the loads of the wheels add up to its weight within 10 %. A motorbike stands with the balance assist off by default, and a boat stays on still water. A refusal leaves no entity. | *By hand*: without the wheels. |
| `tests/parked_alloc.rs` | A tick in which nothing comes, goes or loads allocates nothing. | |

**Bench.** `bench_parked_cars` in `tests/bench.rs`, in ms a tick: `population_tick_on_lanes` with `ParkedCars`, less
the same without, both in one process. A town with 2,000 spots or more within 400 m, share 0.5, on a drive at 14 m/s,
no traffic. Print the worst tick and the numbers of `ParkedStats`. Its plain test checks that 500 are shown and 20 have
bodies. **Target 0.1 ms, limit 0.2 ms, worst tick 1 ms.** Print beside it what the sleeping bodies add to the world's
own tick; the vehicles' and physics' rows hold that.

**Settings.** None. The distances are constants beside the code. `pop.density_scale` scales this too.

**Goldens, code pins.** None.

**Done when.** The tests pass and every control fails as told; the bench is under its target; `bench_traffic_vehicles`
and `bench_traffic_density` are as before within 5 %; a person can walk the street in the example; the affected
pre-merge check, `check-server`, `check-code-pins` and `check-feature-tests` pass.

**Review.** The Decision Maker, with pictures: from above, from the corner, and eight a second apart from the walk
(key 3), chosen so that several cars change from the list to an entity. Look for: cars in line at the kerb and facing
their way, none on a corner or in a lane, and none that jumps, changes or flickers on the walk. Person check:
`cargo run --release -p euc_client --example traffic`, then 3.

**Not in it.** Cars that park and leave, and owners (POP-25). Parked cars for online players (POP-26). Parking lanes in
generated cities (PROC-32). Saves, and a car the player parked (POP-08). Angled parking. Alarms, locks and who may
take a car: the game's.

**Limits to write down.**

- Traffic does not see a parked car that was moved into the road, and drives through it (until POP-27).
- Past 80 m a parked car is a picture: a shot or a thrown thing passes through it.
- Online, a client sees only those that have an entity, and sees them come at 80 m. Until POP-26 give an online game no
  `ParkedCars`.
- The same car stands in a spot every day. After it was taken and 20 minutes have passed, it is there again.
- Each side of a street loses up to one spot at each cell edge.
- A car's list place comes from the road's line. Where the ground lies more than 5 cm off that, it steps by as much when
  it gets its body.
- A view that reaches past 7/8 of `minimal_m` leaves the street ahead empty, as with traffic.
- Nothing longer than 5.2 m parks.
- Something under 0.5 m high counts as ground, so a parked car may be set on top of a very low vehicle that was left in
  its spot.

**Spec.** Population: What to build 12, "Density and spawning", Integration points, Performance budgets.

**Built.** As written, on parked vehicles that sleep (VEH-18, done; not in the row above, as its phase is later), with the
limits of `reviews/pop17-settle-ruling.md` for how still a new vehicle stands, and:
- `VehicleModel::rest_pitch_rad` as well: a car whose weight is not over its middle stands with its nose up, the SUV by
  about 1 degree, and without that the list and the entity differed by 1.05 degrees.
- A new standing vehicle has its handbrake on, or its brakes where no axle has one. A two-wheeler has every assist on, as
  its stand. A hull gets no brake, for that would drive it astern. Whoever takes the vehicle writes the whole
  `VehicleInput`.
- For its first 3 s a car is still ours within 10 degrees of where it was set down. Then its place is taken once more, and
  the 3 degrees hold from there: on 15 degrees a car that only settles turns by more than 3.
- A spot does not fill while any vehicle reaches into it that is neither traffic nor a car of the list, by their boxes.
  Such a car on the list goes, unseen. Looked at twice a second.
- A car that was nudged takes its new place to the list when it gives its body up, if it is more than 5 cm or 1 degree off.
- At `max_bodies` the furthest gives way only once the new one stands.
- Of two parking lanes in one place, the first by key has the place, decided when the spots are made.
- The spots of a lane are made again when a new lane comes in its way, or when the lane goes on in a new cell. They are
  not when a lane that was in the way goes, so at the edge of what is loaded a spot or two can differ.

| Measured | |
|---|---|
| Near and far, how far apart | 4.8 mm and 0.06 degrees on level ground, 6.6 mm and 0.16 on 5 % |
| Standing | 9.1 mm at most until asleep, then 0; asleep after 129 ticks at most (52 cars) |
| Ten minutes beside 150 cars with changes of lane | 720 parked, no touch |
| Two drives and a walk while the hour goes from full to empty | 1,505 came and 2,646 went, none in view |
| The street 300 m ahead at 33 m/s | 100 % of what should be there; 56 % without the velocity, at a `minimal_m` of 100 |
| Shares 0, 0.3, 0.6 and 1 of 432 spots | 0, 128, 263 and 432 |
| `bench_parked_cars` | 0.032 to 0.033 ms with 9,122 spots, 1,110 cars and 50 bodies; worst tick 0.24 to 0.33 ms, and 1.57 ms seen once and not again; after a chunk went 0.45 to 0.48, came 0.38 to 0.39. The bodies add 0.17 ms to the world's own tick |

By hand each control fails, but one: with no 5 m kept clear at the ends of a lane, `no_car_touches_traffic` still holds.
The 5 m stay, as ruled. Counting spots from the lane's own start fails in `as_many_as_the_district_wants`, not in
`the_cells_come_in_any_order`; that one fails when the spots are not made again.

After the review (`reviews/pop17-review.md`) four tests were added: `they_stay_on_a_steep_street`,
`a_spot_somebody_parks_in_stays_empty`, `one_that_is_nudged_does_not_jump` and `a_refused_one_takes_no_body_away`. Each
failed before its fix.
`tests/parked_alloc.rs` compares with a town whose `ParkedCars` has no models, not with one without the resource: what it
costs to put a resource back into the world depends on which others are there.

### POP-18 Spawns hidden by buildings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-11 | todo |

**Scope.** Outline, filed by `reviews/pop11-ruling.md`; expand before starting. A place inside the view that a building
hides counts as unseen: visibility bits per tile in `.mpopcap` (POP-10 left them out), else one ray. Settle who casts
it, for population has no edge to physics outside tests. Then lanes the player is likely to take come first.

### POP-19 Lights that answer the traffic

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-16 | review |

**Goal.** A green lasts longer while cars still come, if a game asks for it. Lights along a road can turn green one
after the other. A mission can give a phase green. If nobody asks, every town runs as before, to the bit. **Longer
greens begin with a measurement, and are left out if they do not beat a plan with longer times.**

**Read first.** `reviews/pop19-ruling.md`, `reviews/pop16-review.md`. `src/signals.rs`, all of it; in `src/traffic.rs`
`decide_entries`, `list_joining` (how far it is to a line), `leaves_at` and `held_at`; `tests/traffic.rs` (`drive`,
`full_town`, `greens`, `two_arms_at_once_move_more`).

**Change.**

| File | What |
|---|---|
| `src/signals.rs` | Longer greens, the offset, `force_phase` |
| `src/traffic.rs` | The cars before each line, on request. No new state |
| `src/lib.rs` | Export `wave_offset_s` |
| `tests/lights.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| Every `SignalPlan { phases }` in tests, the example and the guide | `..SignalPlan::none()` |
| `population.settings.ron`, the module spec, `docs/guide/traffic.md`, `progress.md` | Below |

**API.**

    pub struct SignalPlan {
        pub phases: Vec<SignalPhase>,
        /// The first phase gets green when the lights have run for so many seconds, 0 to 3,600, and again after each
        /// cycle: all greens, ambers and a second of red after each. Its greens never grow. None: whenever.
        pub offset_s: Option<f32>,
    }

    /// The offset of a junction so far along a road, so that cars at that speed find green after green. The plans must
    /// have the same greens, with the road's arms in the first phase.
    pub fn wave_offset_s(along_m: f32, speed_mps: f32) -> f32;

    impl TrafficController {
        /// Green goes on while at least so many cars (1 to 20) still come to one line, up to twice the plan's. None,
        /// as at first: the plan's times.
        pub fn set_longer_greens(&mut self, cars: Option<u32>);
        /// `pop.signal_actuation` and `pop.signal_actuation_queue`, for [`Self::set_longer_greens`].
        pub fn longer_greens_from(values: &Resolved) -> Option<u32>;
        /// Gives a phase of a loaded junction green for 1 to 600 s, once the one that is on has ended through amber
        /// and the junction is empty. Then the plan goes on with the phase after it. Forgotten with a new plan, and
        /// when the junction unloads.
        pub fn force_phase(
            &mut self,
            junction: JunctionId,
            phase: usize,
            duration_s: f32,
        ) -> Result<(), PopulationError>;
    }

**Steps.**

1. **Measure first.** Build steps 2 and 3 roughly, on a branch. Each run below 20 minutes, seeds 7, 8 and 9, four ways:
   greens of 12 s as now; fixed greens of 24 s; longer greens from 3 cars; and from 2.

   | Run | Look at |
   |---|---|
   | `grid(4)` with lights, cars that wander, 150 and 250 | Mean speed, junctions passed, longest stand |
   | `grid(4)` with lights, 150 cars on trips that keep clear (POP-20) | The same, and trips there |
   | One `cross(500)`: cars keep coming on two arms that face each other, one in 20 s on each of the others | Cars through, by arm; longest stand on the quiet arms |

   Means of the seeds; for the longest stand the worst seed. **Longer greens are built if**, with 3 cars, all of this
   holds:
   - In at least one run 5 % more junctions are passed (in the last run: cars through) than with 12 s, and in none
     over 1 % fewer.
   - No longest stand is over 360 s, the limit of `a_full_town_keeps_moving`.
   - In at least one run they pass 3 % more than fixed 24 s, and in none over 3 % fewer.

   If only 2 cars pass, send the figures before going on. If neither does, leave out step 3 and its tests, keep both
   settings not live, write the table under "Built, and what differs", and go on with steps 4 to 6. If fixed 24 s are
   as good, say in the guide that a busy junction wants a longer green. The default of 12 s stays: another one changes
   every town and needs its own ruling.
2. **The cars before a line.** A function of the flow fills a list it is given: for each car that is not in a junction
   and not at the kerb, the first line on its way, if its front is within 60 m of it: the signal slot, the lane that
   ends there, how far, and whether `held_at` is that lane. Sorted by slot, lane, distance and id. The count of a lane
   stops at the first car that is held. It reads the cars only, never `entries` or other scratch.
3. **Longer greens.** When a green ends that may grow, count. As many cars as asked, in one lane of an arm that has
   green: `until` goes on by 2 s, but not past twice the plan's green from its start. The first, shorter green after
   loading has the same end. The pass over the cars runs at most once a tick, and only in a tick in which such a green
   ends.
4. **Offsets.** In `Junction::start`, for a plan with an offset and more than one phase. A phase's length is its
   green, its longest amber and the second of red, in ticks; the cycle is their sum. The place in the cycle is the
   controller's tick less the offset, modulo the cycle.
   - The next phase: if it is late by up to half a cycle, its green is that much shorter, but 3 s at least, or the
     plan's green if that is less. If it is early, longer.
   - After loading, after a new plan and after a forced phase: the phase that the clock says; if less than the least is
     left of its green, the one after it, early.
   - A phase of green for good (one phase) takes no notice of the offset.
5. **`force_phase`.** Refuse a junction that is not loaded, a phase the plan has not got, and a time that is not 1 to
   600 s. If the phase is green now, it stays so for the time, from now. If another is green, it ends in the next tick.
   In amber or red, the forced one is next. A plan of one phase: nothing to do, `Ok`. A forced green does not grow.
   `set_plan` forgets it. It never cuts amber, red or the wait for an empty junction.
6. **Nothing in `match_junctions`** but the first values of the new fields. `fits` and the default plan stay; a plan
   that does not fit loses its offset with it.

**Tests.** `tests/lights.rs`, unless said.

| Test | Shows | By hand, must fail |
|---|---|---|
| `nobody_asked` | `grid(4)`, 150 cars, 10 minutes: flow and signal states tick for tick as before. The old hash is printed on the commit before and compared by hand; in the test, a controller with `Some` and then `None` before the first tick is the same as a new one | |
| `green_grows_while_cars_come` | The last run of step 1, 5 minutes: greens of the busy arms last up to 24 s and never longer; those of the quiet arms 12 s | Do not look at the twofold: longer than 24 s |
| `green_does_not_grow_for_a_full_street` | The street behind the green is full: 12 s. A car that waits to turn across with five behind it, and nobody coming: it goes; oncoming cars without end: they alone make it grow | Count held cars too |
| `a_line_is_counted` (unit test in `traffic.rs`) | Cars at 5, 20, 59 and 61 m: 3. Over a cell edge as well. The second one held: 1. Two lanes: the longer, not the sum | |
| `a_full_town_with_longer_greens` | 250 cars, seeds 7, 8 and 9, 20 minutes: no touch, the limits of `a_full_town_keeps_moving`, and as many junctions as step 1 gave, less a third of the gain | |
| `an_offset_is_kept` | Empty junction, offsets 0, 7.5 and one over the cycle: the first phase gets green in the very tick, for ten cycles; loaded in the middle of a cycle too | Reckon the offset once, at the start |
| `an_offset_is_kept_with_traffic` | 150 cars: the first phase never starts over 10 s late, 20 minutes; every phase has at least 3 s | |
| `a_green_wave` | Five junctions 200 m apart, a group of eight cars that go straight on: offsets by `wave_offset_s` against all at 0. Print the stands; at most half as many | |
| `a_phase_is_forced` | From green of another phase, from amber, from red, from its own green; the time; the phase after it; never two phases at once; amber and red whole; a car in the junction is waited for | Leave out the wait: a car is met in the junction |
| `what_force_phase_refuses` | An unknown junction, one that is unloaded, one without lights, a phase too many, 0.5, 601 and no number. After a new plan and after unloading: forgotten | |
| `the_same_with_all_of_it` | Longer greens, offsets on one row, a forced phase now and then: two runs, cars put in forwards and backwards: the same flow and signal states | |
| `tests/traffic_alloc.rs` | Warm, with longer greens on: a tick allocates nothing | |

Every test that is there passes unchanged but for `..SignalPlan::none()`. TOURHASH, TRIPHASH and CITYHASH stay.

**Bench.** No entry. `bench_signals` within its limits and, off, within 5 % of before; the tick after a chunk came is
not longer than before (limit 3 ms). Printed: `bench_minimal_traffic` with longer greens on, at most 0.005 ms a tick
more in the mean.

**Settings.** `pop.signal_actuation` and `pop.signal_actuation_queue` go `live: true` if step 1 passes, read by
`longer_greens_from`; its unit test reads the file, as `config_reads_the_settings` does. The help of the second says
"Cars that still come to one line for a green to go on". 60 m, 2 s, twice and 3 s are constants with a comment each.
**Goldens, file formats, crate edges.** None.

**The rest.**
- *Guide*, "Signals": how to turn longer greens on, with settings and without; a green wave, with the helper, and that
  it is for one direction; `force_phase` for a mission, with the warning that a player may still be in the junction.
  Take the three out of "What is not built yet".
- *Module spec*: "Signals", the API sketch, build item 10, the data formats line on offsets; the limit about a car
  that waits to turn names no package any more. *POP-21's outline* gets: "a green that nobody uses ends early, once
  the lights know of the player and people at a line".

**Limits to write down.**
- The lights count the traffic's own cars, not the player's nor virtual ones.
- In a street of one lane a car that waits to turn across still holds up those behind it; a longer green does not help.
- An arm on red waits up to twice as long while the other one is busy.
- A green nobody uses runs its time.
- A wave fits one direction and plans with the same greens and speed limits. Each green starts late by the time the
  junction takes to empty, and a full road breaks the wave.
- An offset counts from when the game's lights began to run, so lights in two worlds agree only if they began together.
- `force_phase` is forgotten when the junction unloads and is not saved.

**Not in it.** Greens that end early. Phases for people on foot (POP-06). Red for all. Priority for emergency vehicles
(POP-07 may call `force_phase`). Which junctions have lights (POP-21). Waves that find themselves. Lights online.

**Done when.** The figures of step 1 are in "Built, and what differs" with the outcome; the tests pass and the changes
by hand fail as told; the hashes with nothing asked are those from before; the benches are as said; the usual gate
passes.

**Review.** The Decision Maker, first with the figures of step 1, then with the change. No pictures.

**If it grows past an M**: offsets, the helper and their three tests become a package of their own. `force_phase` stays.

**Built, and what differs.** Step 1, 20 minutes each, sums of seeds 7, 8 and 9: junctions passed, in the cross cars
through; in brackets the longest stand of any seed, in the cross on the quiet arms.

| Run | 12 s, as now | 24 s | Longer from 3 cars | Longer from 2 |
|---|---|---|---|---|
| 150 cars that wander | 13,759 (58 s) | 14,989 (49) | 14,842 (35) | 15,075 (59) |
| 250 cars that wander | 14,140 (257 s) | 16,116 (52) | 15,485 (129) | 15,411 (91) |
| 150 cars on trips | 16,452 (32 s) | 17,377 (51) | 16,918 (39) | 16,969 (47) |
| A cross with two busy arms | 958 (18 s) | 1,029 (31) | 1,056 (30) | 1,081 (33) |

- **Longer greens are left out**, by the rule. From 3 cars they pass 10 % more than 12 s in the cross, but never 3 % more
  than plain greens of 24 s (2.6 % at best), and 3.9 % fewer with 250 cars. From 2 cars 4.4 % fewer there. So step 3,
  `set_longer_greens`, `longer_greens_from`, step 2, which served only them, and their tests are not built, and both
  settings stay not live. The guide says that a busy junction wants a longer green: 24 s pass 6 to 14 % more.
- In the cross a car was due every half second on each busy arm and came in where there was room.
- There is no `nobody_asked`: without longer greens nothing is new for a plan without an offset. TOURHASH, TRIPHASH and
  CITYHASH are those from before.
- `an_offset_is_kept_with_traffic`: 345 of 1,091 greens late, by 6.2 s at most, and the shortest 5.8 s. With the
  lateness left out of the reckoning the greens drift, and it fails.
- `a_green_wave`: 0 stands of eight cars at four junctions, against 20 with all offsets at 0; through in 79 s against 141.
  Its cars are on trips, which go straight on, with greens of 20 s along the road.
- `a_forced_phase_waits_for_the_junction` is a test of its own, with 16 cars and a phase asked for every 7 s; it fails
  without the wait.
- A phase that comes early by the clock, after loading or after a forced one, is longer by that much.
- `wave_offset_s` gives 0 where there is no speed, and 3,600 at most.

`bench_signals`, 2,025 junctions, release, the 4-core container: a tick takes 0.0020 ms, before and after. The tick after
a chunk came was 9 % longer at first, since a junction's record had grown; its list now gets its room at once. Medians of
14 runs in turn: 3.00 ms, and 3.13 for the commit before; single runs of both spread from 2.7 to 4.2, so on this machine
the limit of 3 ms is met by neither every time.

### POP-20 Congestion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-23, NAV-28 | review |

**Goal.** Cars that drive to a place keep out of streets that are full or blocked, if a game asks for it. If it does
not, every town runs as before, to the bit. **The package begins with a measurement, and ends there if there is no
gain.**

**Read first.** `reviews/pop20-nav28-ruling.md`, `reviews/pop23-speed-ruling.md`. `src/traffic.rs` (`Traffic::step`,
`plan_ways`, `draw_again`), `src/trips.rs` (`plan`), `tests/trips.rs` (`drives`, `a_blocked_street_is_driven_round`);
`LaneGraph::set_congestion` and `look_round` in `euc_nav`.

**Change.**

| File | What |
|---|---|
| `src/congestion.rs` (new, private) | What is measured of each lane, and the seconds it makes of that. Unit tests |
| `src/traffic.rs` | The switch, the sampling, the hash; `Traffic::step` writes |
| `src/traffic_vehicles.rs` | Passes the switch and a game's delays on |
| `euc_nav` `src/lane.rs` | The comment of `set_congestion`: one writer, and who |
| `tests/congestion.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| Both module specs, `docs/guide/traffic.md`, `progress.md` | Below |

**API.** On `TrafficFlow`; the first two on `TrafficVehicles` too.

    /// Whether it measures how much time cars lose on each lane, so that trips keep out of full streets. Off at first.
    /// While it is on, nobody else may write [`LaneGraph::set_congestion`]. Turned off, it takes back what it wrote.
    pub fn measure_congestion(&mut self, on: bool);

    /// Seconds that a lane costs a trip beside what is measured, 0 to 600: for a street that is closed. 0 takes it
    /// back. It is forgotten when the lane's cell goes, as signal states are, and does nothing while
    /// nothing is measured. It keeps trips out, not cars that wander: put something in the road for them.
    pub fn set_delay(&mut self, lane: LaneId, seconds: f32);

    /// How full a lane is: 0 where cars go as fast as they may, 1 where they stand. 0 if nothing is measured.
    pub fn congestion(&self, lane: LaneId) -> f32;

**Steps.**
1. **Measure first.** Build steps 2 to 4 roughly, on a branch, and run each town below with trips, seeds 7, 8 and 9, for
   20 minutes: without, with it, and, by one line in `look_round`, with each road up to a fifth dearer by a
   hash of the car's seed and the road.

   | Town | Look at |
   |---|---|
   | `grid(4)`, 150 cars, with lights and without | Mean speed as a share of the wandering town's |
   | `grid(4)`, 100 cars, no lights, a street in the middle blocked in both lanes by somebody who stands there | Trips there, trips given up, plans, cars that come into the blocked street |

   **It goes on if** the share without lights rises by 0.03 or more and the one with lights falls by no more than
   0.01; **or if** in the blocked town a tenth more trips arrive, or half as many are given up, and neither share
   falls by more than 0.01. Means of three seeds. Otherwise stop: send the figures, and nothing is merged but them. If
   the third way is as good as the first in the first town, send the figures too before going on.
2. **Sampling.** A lane has its turn once a second: when its slot, modulo the ticks of a second, is this tick's number.
   In the pass over the cars after they have moved, a car whose front is on a lane that has its turn adds 1 to its
   cars and its speed, no more than the limit, to its speeds. Not one in a junction, and not one at the kerb (coming in
   it counts, standing not).
3. **Smoothing.** For each lane with something on it, `cars` and `speeds` go a sixtieth of the way to what was just
   counted. A lane under 0.01 cars is forgotten, and 0 is written. The list is sorted by lane, and lanes that went
   are dropped at a turn.
4. **The value.** `v = (speeds + 0.25 * limit) / (cars + 0.25)`: as if a quarter of a car always drove there freely, so
   that an empty lane is free and one car that stops for a moment is no jam. The seconds are
   `length / v - length / limit`, at most 120, and the game's delay on top. `congestion` is `1 - v / limit`.
   For 100 m at 13.9 m/s: one car that stands for good 29 s, four 115 s.
5. **Writing** in `Traffic::step`, after the cars, only the lanes that have their turn. The delays of a game are
   written at the lane's turn too, on lanes without cars as well.
6. **The hash** gets the lanes, their two numbers and the delays, only while it is on.
7. **Nothing else reads it.** `plan` and `LaneRouter` have weight 1 already. `TrafficDensity`, parked cars and cars that
   wander stay as they are.

**Tests.** `tests/congestion.rs`, unless said.

| Test | Shows | By hand, must fail |
|---|---|---|
| `src/congestion.rs`: `what_a_lane_costs` | The figures of step 4; a car at nine tenths of the limit under 1 s; a jam that goes is under 1 s after 6 minutes; never less than 0, over 720 or not a number, for a lane without a limit and one of 0.1 m too | Leave out the quarter of a car: an empty lane keeps its jam |
| `off_is_as_before` | The town with trips and the town without: flow, store and paths tick for tick as in a world that never heard of it, and every lane of the graph at 0. On, then off: 0 again | |
| `a_town_that_wanders_does_not_care` | On against off, without trips: every car at the same place in each tick, 10 minutes | |
| `they_keep_out_of_a_blocked_street` | The blocked town of step 1, seed 7: what the measurement gave, less a third of the gain. Once the street is free and 6 minutes have gone, it is used again | Do not write: as many go in as before |
| `a_closed_street` | `set_delay` of 600 on a street's lanes: within 2 s no new plan leads through it, but for a place in it. Taken back: they come. The cell goes and comes: nothing is left. | Do not add the delay |
| `it_does_not_swing` | Two ways of the same length between two places, 60 cars to and fro for an hour: neither has more than 70 % of the cars of any 5 minutes after the first ten. Print the shares | Smooth over 2 s in place of 60: print, it need not fail |
| `a_town_of_trips_keeps_moving_with_it` | 250 cars in `wide_grid` and `grid`, 20 minutes: no touch, the limits of `a_full_town_of_trips_keeps_moving` | |
| `the_same_with_workers_and_congestion` | 0 and 3 workers, with virtual trips in parts: the same flow and store | |
| `tests/traffic_alloc.rs` | Warm, with it on: a tick allocates nothing | |

Every test that is there passes unchanged, with it off.

**Bench.** No entry. Off: `bench_trips`, `bench_traffic_vehicles` and `bench_minimal_traffic` within 5 %. On, printed
beside `bench_trips`: at most 0.01 ms a tick more for 150 cars. More: send me the figure.

**Settings.** None: a town wants it or not, so the game says so where it makes its traffic. **Goldens, file formats,
crate edges.** None.

**The rest.**
- *Guide*: when to turn it on (a game that sends cars somewhere), how to close a street, and that this does not stop
  cars that wander. The limit "Cars on trips take the shortest way and do not avoid full streets" gets "unless".
- *Module spec*: in "Congestion", take out the virtual aggregates and "and to the density field (fewer new cars on
  jammed streets)", with the reason of the ruling; the API line gets the three functions.

**Limits to write down.**
- Only cars that plan read it. A plan holds for up to 800 m, so a car that has one drives into a jam that came after.
- It knows what was, not what will be: it looks back about a minute.
- Virtual cars are not counted, as they have no lane. They read it.
- A red light counts as time that is lost, as it is.
- A game's delay goes with the cell and has to be set again when it comes back.

**Not in it.** Cars that wander and choose by it. Virtual flow. Queues that are foreseen. A new plan for a car that has
one. Lights (POP-19).

**Done when.** The measurement passes and is in "Built, and what differs"; the tests pass and the changes by hand fail
as told; the hashes with it off are those from before; the benches are as said; the usual gate passes.

**Review.** The Decision Maker, first with the figures of step 1, then with the change. No pictures.

**If the measurement fails**, the outline stays closed with the figures under it, set to `review`, and says "not built".

**Built, and what differs.** The figures of step 1, those over 60 s from a rough build on NAV-28 and those over 20 s from
the finished one. Seeds 7, 8 and 9, 20 minutes each: means of the shares, sums of the rest. The share is of the speed of
the same town when it wanders.

| Town | Without | Over 60 s | Over 20 s, as built | Roads up to a fifth dearer by the car |
|---|---|---|---|---|
| 150 cars, no lights: share | 0.825 | 0.981 | **0.975** | 0.843 |
| there | 4,294 | 5,239 | 5,143 | 4,506 |
| 150 cars, lights: share | 0.901 | 1.009 | **1.009** | 0.909 |
| there | 2,803 | 3,124 | 3,071 | 2,868 |
| 100 cars, a street blocked: there | 2,646 | 3,360 | **3,400** | 2,697 |
| given up | 104 | 106 | 114 | 114 |

- **It looks back 20 s, not 60** (`reviews/pop20-review.md`, R1). In `it_does_not_swing` the largest share of 5 minutes
  that took one way was 0.68, 0.63 and 0.63 by seed over 60 s, 0.69, 0.65 and 0.68 over 30 s, and 0.59, 0.62 and 0.62
  over 20 s; 0.58 without it. The limit is 0.65 for each of the three seeds.
- The blocked street of the measurement and of `they_keep_out_of_a_blocked_street` is (100, 200) to (200, 200), which has
  one lane each way. Ten cars that stood in it from the start fill it, so none comes in with or without: the trips that
  arrive are what differs. In the test 1,107 against 880.
- `a_closed_street`: 32 came to a place in it, none by a plan through it, and 24 without a plan: cars that had just been
  sent on, or had missed a turn. Without a delay 124 planned through it.
- `a_cell_goes_and_comes` is a test of its own, and so is `a_delay_is_kept_in_bounds`.
- Room for every lane that the graph has slots for is taken once, 16 bytes each, or a warm tick could allocate.
- `Traffic::step` measures, as it has the lanes to write to. A flow that a game steps by itself measures nothing.
- 250 cars, 20 minutes, in both towns with lights and without: longest stand 33 to 94 s.
- The benches, on this commit against POP-31, each the middle of three medians: `bench_trips` 0.0098 ms against 0.0107,
  `bench_traffic_vehicles` 0.117 against 0.116, `bench_minimal_traffic` 0.052 against 0.051. On, a tick of 150 cars takes
  0.067 ms against 0.070, as they queue less.

### POP-21 Which junctions have lights

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-16 | todo |

**Scope.** Outline, filed by `reviews/pop16-ruling.md`; expand before starting with the owners of navigation and
terrain. The road cook says for each junction: lights, main road, or equal; and for each arm its rank. This is a new
version of `.mlane` with its golden, so it needs its own ruling. Population takes its default plan from it. Also:
right before left on equal roads with the side the traffic keeps to, stop signs, and slowing down where a driver
cannot see. And a green that nobody uses ends early, once the lights know of the player and people at a line
(`reviews/pop19-ruling.md`, D8);
and then look at 24 s as the default green (`reviews/pop19-review.md`). Both actuation settings wait for that too: use
them or take them out.

### POP-22 Claims that end where the ways part

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-16 | review |

**Goal.** A car starts into a junction while another one is still leaving it, if it cannot reach the place their ways
share before the other is past it. No two cars touch, no two wait for each other, and more cars get through.

**Read first.** `reviews/pop22-ruling.md` and `reviews/pop16-ruling.md` (D2 to D4). `src/junctions.rs`. In
`src/traffic.rs`: `list_joining`, `gives_way`, `claim`, the join at the end of `decide_entries`, `next_speed`,
`Car::advance`.

**Change.**

| File | What |
|---|---|
| `src/junctions.rs` | `Curve::shared`: start and end on both ways, in place of `conflicts`. `rear_m`: where a body's rear counts |
| `src/traffic.rs` | When a car crossed its line; where its rear is in a claim; the stop inside; who follows whom into a lane |
| `tests/traffic.rs`, `tests/traffic_vehicles.rs`, `tests/traffic_alloc.rs` | Below |
| `docs/guide/traffic.md`, the module spec, `progress.md` | See "Changes elsewhere" |

**API.** Nothing public but one count:

```rust
pub struct TrafficStats {
    /* as before, and */
    /// Cars that stand inside a junction.
    pub standing_inside: u32,
}
```

Inside the crate:

```rust
/// The part of a way where a car on it could touch one on the other, in metres from the line.
pub(crate) struct Shared { pub start_m: f32, pub end_m: f32 }

impl Curve {
    /// The part of each of the two ways, or None where they stay apart.
    pub fn shared(&self, length_m: f32, other: &Self, other_length_m: f32) -> Option<[Shared; 2]>;
}
```

**Steps.**

1. *Before anything else*, F1 of the ruling, as its own commit, with its test and new numbers for the towns.
2. *`shared`.* D1. The box check first, as now. If both ways lead to one lane, `end_m` is the whole length on both;
   the claim knows the lane. Only `sqrt`.
3. *When it crossed.* The flow counts its ticks. A car notes the tick in which its front passes a junction's line, and
   `Covered` keeps it for a connector behind the front. Of two cars that conflict, the one with the smaller tick is
   first, then the smaller id; the tie cannot happen between arms, but the order must be whole. The tick goes in
   `state_hash`.
4. *What a claim holds.* Also the tick (none before the line), how far along the connector the rear is (`rear_m`, D1),
   the speed, the speed gained in the last tick, and the most it wants there. A car's gain in the last tick is a new
   field, in the hash too.
5. *Asking.* In `gives_way`, for each claim that conflicts: past the end, go on to the next. Not over its line, or a
   reservation: held. Else both rules of D3: held if one fails; if both hold, note the stop `start_m - 0.5` and go on.
   The car is let in if no claim holds it. Its `Entry` keeps the nearest stop, as metres from its front.
6. *Cars that are in.* Each tick, each car that is in gets its stop again, from the claims of cars that crossed before
   it (all that have crossed, if it has not). When the first one is past the end the stop is gone. No guess here: only
   the place.
7. *Driving.* `next_speed`: `most = most.min(stopping_speed(stop))`. Nothing else. No new kind of hold.
8. *Joining.* D4. For each car, look for the nearest one ahead of it in the join order that has no stop, or is of its
   own arm.
9. *Unchanged*: signals, `occupies`, clearing until the junction is empty, the order of D4 of POP-16, the gap (D5),
   room, followers, the 20 s and its reservation, `held_at`.
10. *Keep it cheap.* Work a pair out once a tick. Over the numbers under "Bench", keep a pair's places while both cars
    and the graph stay, in scratch that does not allocate.
11. *Docs* and the film.

**Tests.** In `tests/traffic.rs` unless said. *By hand*: make the change, see it fail, put it back, and say so in the
PR.

| Test | Shows | Control |
|---|---|---|
| `shared_places` (unit, `junctions.rs`) | Two straight ways that cross at 14 m lines: 5.5 to 8 m long, with the crossing inside. Longer for 12 m on a turn. To the whole length for ways that join. None for ways apart. The same for (a, b) and (b, a) | Each point of a way outside the place is at least the distance from the whole other way; one part further in is not |
| `the_next_one_starts_in_time` | D6's scene, no lights. The second front is over its line by 7.5 s and the third by 12 s; nobody touches; no car goes below 0.1 m/s after it crossed | *By hand*: hold until the rear is out. The third then takes over 15 s |
| `a_car_that_stops_inside_is_not_hit` | A second car has started behind a first. Then a car is put in the first one's way out, so that it stops on the shared place. The second stops before it, no touch in 30 s. Once the way is free both get through | *By hand*: no stop inside. They touch |
| `a_tail_past_the_place_holds_nobody` | The same, but the first one stops with its rear past the end and still in the junction. The second drives through | *By hand*: hold until the rear is out |
| `two_that_join_do_not_lock` | The first one turns across from the west, the second takes the near turn from the east into the same lane and is nearer to it. Both through in 20 s, no touch | *By hand*: follow a car that has a stop |
| `oncoming_cars_do_not_brake_for_a_turner` | `a_turn_across_waits_for_a_gap`, with one more car that comes as soon after the turner as the gap allows. It keeps 0.9 of its wanted speed | *By hand*: hold until the rear is out |
| `ten_minutes_without_a_touch`, `drivers_of_every_kind_do_not_touch`, `a_skew_junction_keeps_cars_apart`, `a_full_town_keeps_moving` | As now. The 150 cars with no lights pass at least 1.1 times the junctions they did after F1; with lights not fewer. Cars stand inside for less than 1 % of all standing | *By hand*: no stop inside; and `end_m` 3 m too small. Each must fail at least one |
| `vehicles_do_not_touch` (`traffic_vehicles.rs`) | Real boxes, lights and none | *By hand*: `end_m` 3 m too small, or say that this one does not fail |
| `cars_behind_do_not_lock_two_turners`, `two_turners_that_cross_do_not_lock`, `a_long_line_does_not_shut_a_turn_out`, `a_full_street_does_not_block_the_one_that_crosses_it` | As now. In the last, still nobody stands inside. In the second, "one after the other" at 8 m may be less than a second apart: ask that the later front stays before its start | As now |
| `the_same_seed_gives_the_same_traffic`, `traffic_alloc.rs` | As now, lights and none | As now |

Do not loosen a touch test. If one fails, make the slack larger and tell me by how much.

**Bench.** No new row, no baseline changed. Nothing else running.

| Bench | Now | Look into it over | Hard limit |
|---|---|---|---|
| `bench_minimal_traffic` | 0.034 ms | 0.06 ms | 0.3 ms (target 0.15) |
| `bench_traffic_density` | 0.17 to 0.18 ms | 0.22 ms | 1 ms (target 0.5) |
| `bench_traffic_vehicles` | 0.077 to 0.082 ms | 0.11 ms | 1.5 ms (target 1) |
| `bench_signals` | 0.002 ms | no change expected | 0.1 ms (target 0.05) |

**Settings.** None. The half metre, the half second and the part's length are constants with a comment each.

**Goldens.** None.

**Done when.** The tests pass and each control by hand fails as told; the benches are under their targets; the guide
and the spec say what is built.

**Review.** The Decision Maker, with:
- junctions passed, least per car and longest stand for 150 and 225 cars, with and without lights: at `7e640d3b`,
  after F1, and at the end;
- `two_arms_at_once_move_more`, both cases;
- the three times of `the_next_one_starts_in_time`;
- seconds that cars stood inside, and how often a stop inside made a car brake;
- pairs looked at in the mean tick, the four benches, and what each control gave;
- the same film as for POP-16: the middle junction over the whole time, and one light with a turner.

**Not in it.** Green before the junction is empty. Creeping over the line to wait for a gap. Cars the game took,
parked cars and the player (POP-27). Two lanes that let a turner be passed (POP-15).

**Limits to write down.**
- A car may stop inside a junction, before the place it shares, when the one that crossed before it slows down.
- While it stands there it holds its own way, so others wait for it too.
- A car that joins a lane still waits until the one before it is out of the junction, but may roll up to it.
- The first car holds a place that it has not reached yet, however far off. There is no going through ahead of it.
- As before: a street that loads or goes with a car at its line, and blocks shorter than a car.

**Spec.** "Traffic": junctions; what to build item 11.

**Built, and what differs from the text above.** No protected file, crate edge, code-pin row or crate. The ruling is
`reviews/pop22-ruling.md`.

- **The distance to spare (1.5 stops and a metre) counts only for a car that was held in the last tick.** One that was
  let in keeps its way with less: it can stop at its line, so it can stop at the later place too, and the stop inside
  still holds. With the distance asked of it in every tick, an oncoming car was held again a second before its line
  and did 11.9 m/s in `oncoming_cars_do_not_brake_for_a_turner`; now 13.2.
- The three fronts of `the_next_one_starts_in_time` cross at 2.0, 5.6 and 9.4 s.
- `two_that_join_do_not_lock` is through without the join rule too: by the time the second one is let in, the first is
  nearer to the lane. The unit test `a_car_that_waits_inside_is_not_followed` sets the two up as the rule means them,
  and locks without it.
- `wherever_the_first_one_stops_it_is_not_hit` is new: the first one comes to stand in 12 places along the shared one.
- *By hand*, a place 3 m too short fails that test (cars go that should stand), and 4 m too short makes them touch. No
  town test fails with either, nor without the stop inside: the guess is so seldom wrong there.
  `a_car_that_stops_inside_is_not_hit` and the new test fail without the stop. Holding until the rear is out fails
  `the_next_one_starts_in_time`, `a_tail_past_the_place_holds_nobody` and `oncoming_cars_do_not_brake_for_a_turner`.
- `a_full_town_keeps_moving` has 250 cars again, as POP-16 first asked.
- `two_turners_that_cross_do_not_lock` did not need to change.
- **Two lanes of one arm that join, with a car between them** (`reviews/pop22-review.md`, M1). A crosses its line, X
  crosses behind it and waits for it, C comes beside A, joins the same lane nearer to it and waits for X: A then
  follows C, and all three stand for ever. Set up by hand they did. Now C is held at its line while a car beside it
  that joins the same lane is in and crossed before X (`two_that_join_wait_for_the_one_between`; without the rule C
  goes at tick 120).
- `standing_inside` counts cars whose *front* stands in a junction.
- No pair is kept between ticks: it was not needed.

| Junctions passed (least by a car; longest stand) | As POP-16 was reviewed | Two that waited keep their order | Now |
|---|---|---|---|
| 150 cars, 10 min, default lights | 1,838 (5; 67 s) | 1,838 (5; 67 s) | 2,141 (8; 51 s) |
| 150 cars, no lights | 2,602 (6; 158 s) | 2,813 (12; 33 s) | 3,712 (16; 26 s) |
| 225 cars, 20 min, default lights | 3,594 (5; 162 s) | 3,594 (5; 162 s) | 4,357 (8; 123 s) |
| 225 cars, no lights | 5,374 (15; 181 s) | 5,736 (15; 55 s) | 7,889 (24; 44 s) |
| 250 cars, 20 min, default lights | (4; 93 s) | 3,575 (4; 93 s) | 4,273 (11; 97 s) |
| 250 cars, no lights | (241 s) | 5,888 (16; 45 s) | 7,969 (21; 35 s) |

Two arms at once: 74 against 37 straight on, 56 against 37 with turns drawn. No car stood inside in any of these runs.
In 10 min of 150 cars a stop inside was set for 2.1 % (lights) and 7.9 % (none) of the ticks of a car, and braked it
in 1 to 2 % of those; a mean tick looks at 17 and 77 pairs of ways.

A single tick of `bench_minimal_traffic` took 1.1 ms in two of five runs. That is the machine: 15,000 ticks run twelve
times over from one state never have the same slow tick, and the slowest at its best takes 0.062 ms.

| Bench, 4-core container | Now | Before |
|---|---|---|
| `bench_minimal_traffic` | 0.039 to 0.041 ms, worst tick 0.07 to 0.25, twice 1.1 | 0.031 to 0.034 ms |
| `bench_signals` | 0.002 ms, worst tick 0.017 to 0.019; after a chunk came 2.2 to 2.3 ms | the same |
| `bench_traffic_density` | 0.180 to 0.183 ms, worst tick 0.74, once 1.57 | 0.170 to 0.178 ms |
| `bench_traffic_vehicles` | 0.091 to 0.095 ms, worst tick 0.25 to 0.38 | 0.077 to 0.082 ms |

### POP-23 Cars that drive to a place

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-15 | review |

**Goal.** A live car whose record is on a trip drives there. A game sends a car somewhere with one call, hears when it
is there, and can have it stop there. No street locks for it, and a town without trips runs as before, to the bit.

**Read first.** `reviews/pop23-ruling.md`, `reviews/pop23-speed-ruling.md`, `reviews/pop23-bench-ruling.md`,
`reviews/pop23-review.md`. In `euc_population`: in `src/traffic.rs` `Car::draw`, `draw_again`, `link`,
`begun`, `move_to`, `change_lanes`, `decide_entries` and `next_speed`; `src/lane_change.rs`; `src/traffic_vehicles.rs`
(`step`, `come`); `src/store.rs` (`promote`, `demote`, `apply`); `src/plugin.rs` (`tell_of_crashes`). In `euc_nav`:
`LaneGraph::route`, `LaneRouteStep`, `LaneKey`.

**Change.**

| File | What |
|---|---|
| `src/trips.rs` (new, private) | A route as streets, which lanes lead to a turn, when a plan counts, the plan itself. Unit tests |
| `src/traffic.rs` | A car's trip: the draw, the change for a turn, the stop, the hash, two counts |
| `src/traffic_vehicles.rs` | Who has a trip, who plans in this tick, who is there |
| `src/store.rs`, `src/agent.rs`, `src/virtual_sim.rs` | `STOPS`, sending, arriving |
| `src/plugin.rs`, `src/member.rs`, `src/lib.rs` | `send_member`, the hook `arrived`, `PopulationError::UnknownAgent(AgentId)` |
| `src/traffic_density.rs` | A made car on a trip is not chosen to leave |
| `src/agent_surface.rs` | `pop_agent` shows the trip |
| Tests: `tests/trips.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs`, `tests/agent_surface.rs` | Below |
| `euc_client` `examples/traffic.rs` | Key 7 |
| `docs/guide/traffic.md`, both specs, `AGENT.md`, `progress.md` | Below |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write` |

**API.**

```rust
/// Sends a member somewhere: its record goes on `errand`, whatever it was doing. If it has a car in the traffic, that
/// drives there. With `stops` it stands in its lane there for `errand.dwell_s`, 60 s at most, before it drives on;
/// without, it only passes. Refuses a member without a record (`UnknownAgent`), and a place or a time that is not a
/// number (`Invalid`).
pub fn send_member(world: &mut World, id: AgentId, errand: Errand, stops: bool) -> Result<(), PopulationError>;

impl VirtualFlags {
    /// Its car stands in the street where this trip ends.
    pub const STOPS: u8 = 1 << 5;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TripEnd {
    /// It is there. One that stops has come to a stand.
    There,
    /// It found no way, and wanders. Its record goes on with the trip once the car is gone.
    GaveUp,
}

pub trait MemberHooks {
    /// A car of the traffic came to the end of its trip. Send it on from here with [`send_member`], or take it. Not
    /// called for a member that has no car.
    fn arrived(&self, world: &mut World, entity: Entity, member: &PopulationMember, end: TripEnd) { /* nothing */ }
}

impl TrafficVehicles {
    /// Where a car is driving to, if it is on a trip.
    pub fn trip(&self, id: AgentId) -> Option<CarTrip>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarTrip {
    pub to: WorldPos,
    /// Junctions left on the road planned so far; none while it waits for a plan.
    pub junctions_left: Option<u32>,
    /// It stands there.
    pub stands: bool,
}

pub struct TrafficStats {
    /* as before, and */
    /// Cars on a trip.
    pub trips: u32,
    /// Cars that left their planned road in this step.
    pub missed: u32,
}
```

Inside the crate:

```rust
/// The street a car leaves a junction by. The same in every cell and after a reload.
struct Exit { junction: JunctionId, road: u32, reverse: bool }

/// In `Car`, boxed or shared so that `Car` does not grow by the list, and none for a car that wanders.
struct Trip {
    to: WorldPos,
    stops: bool,
    /// The way planned so far, and how many of its exits are behind the car.
    exits: Arc<[Exit]>,
    passed: u16,
    /// The street it ends in, and whether the goal itself is in it.
    last: (u32, bool),
    is_last: bool,
    /// The car left the planned way, or gave a turn up: it draws at random until it has a new plan.
    off: bool,
}

/// How a lane lies to a turn at the end of its street.
enum Leads { Here, Over(Side, u8), Nowhere, NotYet }
```

**Steps.**

1. **The record.** `send_member` sets `Travel` from where the member is, timed as a direct trip by the simulation's
   own speeds, with the errand's activity and dwell. It adds one to the cursor, and sets or clears `STOPS`. The store
   counts what was sent, so that traffic looks at its cars' records only when the count has changed. A new errand from
   the planner clears `STOPS`. Arriving alive turns the record into a `Dwell` that begins now.
2. **Exits from a route.** `route` with car lanes only, from the car's lane and place. Each step reached through a
   junction gives an `Exit` of that junction and of the lane's key. The goal is the nearest car lane to the place, if
   it is within 50 m. (Where its chunk is not loaded there is none yet, and the next plan asks again.) If not, or if
   the place is more than 800 m off, it plans to the lane nearest to the point 800 m towards it, and that is not the
   last part.
3. **The draw.** `draw` counts the junctions among the hops that are drawn and so knows which exit comes next. At a
   line it takes only connectors to that exit: first those to a lane that goes on, then those with the fewest changes
   to the exit after it; among equals it draws as now. If there are none, or the car is off its way, it draws as now.
   `Leads` is worked out on the street's last piece, over the cell edges, and is `NotYet` more than 300 m before the
   line or where the end is not loaded.
4. **Getting over.** In `change_lanes`, a car that looks in this tick and is not `Here` goes in the first round, with
   those that need a change. It uses `move_to`, `has_way_out`, `gap_beside` and `may_begin` with 3 m/s², and begins
   only if all the changes it needs still fit before the line. It never sets `need`, `asks` or `stop_short_m`. A dead
   lane comes first: `need` is as before. `paying_change` leaves out a lane that lies further from the turn than its
   own.
5. **Off the way, and planning.** Entering a street through a junction either matches the next exit, or sets `off` and
   counts as missed. Waiting 2 s for room, or behind somebody in the street behind the line, sets `off` too, in place
   of drawing the same turn again; so does a street from which no lane leads to the exit any more. A car wants a plan
   when it has a trip and is off its way in a new street, when two exits or fewer are left and the plan is not the
   last part, or when it has none yet. At most every third tick at 60 Hz (20 a second at any rate) one car plans: the
   one that has waited longest, then by id, of those whose front is on a lane with the line further off than `move_to`
   asks. The way is put on in that tick: the hops go, and it draws. A car plans once a street at the most. What counts
   towards giving up is in D6 of the ruling. `route` finds no way to a place a little behind the car on its own piece
   of lane, for it enters no piece twice: such a car drives on and plans in the next street.
6. **The end.** When all exits of the last part are passed and the car is in the goal's street: it is there once its
   front is level with the place, in whatever lane. With `STOPS` it brakes for that point like for a line, at least a
   car's length and a metre into the street, or as soon as it can if that is too near. Within 60 m of it there is no
   change of lanes. `decide_entries` holds it like a car that lets another in. It is there when it has stood for 1 s
   within 15 m of the point, for another may stand on it. It stands for the dwell, 60 s at most, and wanders on. A new
   errand ends the wait at once.
7. **Telling.** As with crashes: `step` lists who ended, and the plugin calls `arrived` before the members are
   planned. A car that crashes, is taken or goes back to a record ends its trip in the flow without a call.
8. **Coming alive.** `come` looks for a lane that goes the trip's way first, then for any, as now.
9. **Hash.** A car with a trip adds the place, the exits, `passed`, `off`, the plans counted and the time it stood.
   One without adds nothing.

**Tests.** In `tests/trips.rs` unless said. `Watch` of `tests/traffic.rs` checks for touches in all of them.

| Test | Shows | Control |
|---|---|---|
| `src/trips.rs`: `which_lanes_lead_there` | Two and three lanes, over a cell edge, with a turn from one side only: `Here`, `Over` with side and count, `Nowhere`, `NotYet` at 310 m and not at 290 | |
| `src/trips.rs`: `a_route_is_its_streets` | Exits of a route through five junctions and four cells; the same after every chunk was taken out and put back | |
| `a_car_drives_to_a_place` | One car on a grid of 6 by 6, 100 trips of 300 to 700 m: all end `There`, level with the place within 1 m, over the junctions of `route`. And one whose place is 20 m behind it in a street of one lane: it comes round the block | *By hand*: ignore the route in `draw`. Fewer than one in five arrive in the same time (estimate) |
| `it_gets_over_in_time` | Two lanes each way, a turn that only one lane has, a car in the other, 120 m before the line, empty street: it turns off there, 50 of 50 | *By hand*: leave out step 4. None does |
| `it_enters_in_the_lane_it_needs` | Two turns 80 m apart, the second from one lane only: the car comes into the street in that lane, 50 of 50 | *By hand*: drop the choice by the next exit. Some do not |
| `two_that_need_each_others_lane` | Side by side at a red light with cars before and behind both, each in the other's lane. At green neither holds up its lane for longer than the same two without trips, plus 0.5 s. Both end `There` within 5 min. Neither gets over and both go round: it shows that nobody is held up, not that anybody gets over | *By hand*: a car whose turn needs a change stops where the change would have to begin. The cars behind both stand for good |
| `a_town_of_trips_gets_there` | `grid` with 150 cars, with lights and without, 20 min, a new trip as each ends: at least 95 % of the trips that ended are `There`; at least 85 % of the wandering town's mean speed with lights, 75 % without | *By hand*: three seeds without step 4's rules. The mean ratio without lights is 0.840 against 0.824, so the rules are not what costs the speed; 6.3 to 7.6 % of the turns are missed against 1.2 to 2.1 %. Taken before the rules for a blocked lane; the town itself was run again after them |
| `a_full_town_of_trips_keeps_moving` | The 250 cars and seeds of `a_full_town_keeps_moving` (`grid`) and of `a_full_town_where_lanes_end_keeps_moving` (`wide_grid`), 20 min: no touch, those tests' own limits for the longest stand (360 s with lights, at most one run of 240 s or more; under 240 s without), and at least 80 % `There` | |
| `a_lane_that_is_blocked` | Two lanes, somebody stands in the lane that the turn needs, or in the car's own: it does not stand half way into the other one, and goes on | *By hand*: leave out either rule for a blocked lane. It stands for good |
| `one_called_at_speed_is_there` | Sent at 16 m/s to a place 2 m ahead, or 4 m behind: `There` once, 18 and 24 m past it, and it drives on | *By hand*: there only within 15 m to either side. It stands for good |
| `sent_again_a_little_behind_it_stays` | One that stands is sent to 2 m behind it, beside the other lane: it stays, and `arrived` runs again | *By hand*: always ask for a route. It drives round the block |
| `a_place_in_a_queue` | Second in a queue that has no room in the next street, its place 3 m ahead: `There` as it passes | *By hand*: give the way up there too. Nobody is told |
| `what_the_hook_sends_is_in_the_record` | Sent on from `arrived`, after `There` and after `GaveUp`: the trip begins at the car, and its record keeps the new activity | *By hand*: call the hook without `LiveMembers` in the world. The old activity comes back |
| `src/traffic.rs`: `a_long_one_stops_behind_a_junction` | 18 m long, its place 1 m into a street: it stands with its rear out of the junction, and is there | *By hand*: as for one called at speed |
| `src/traffic.rs`: `a_stop_in_a_lane_that_ends` | 160 places in a lane that ends: it stands in one lane, never half way, and then leaves the lane | *By hand*: begin a needed change at the stop, or stop before a change is over. It stands across both |
| `src/traffic.rs`: `stops_where_lanes_end_let_all_through` | Nine cars, each with a stop, where two of three lanes end, 60 seeds: no touch, all through in 2 min | |
| `a_stop_behind_somebody` | The place is behind somebody who stands there: the car goes round and arrives | *By hand*: as above, the rule for its own lane |
| `a_blocked_street_is_driven_round` | Somebody stands in the only lane of a street on the way: the cars take another one and arrive | |
| `no_way_there` | The place is in a street that no lane leads into: `GaveUp`, once, within six streets, and the car goes on moving. The record still has its trip | |
| `it_stops_and_waits` | `stops`, 10 s: it stands within 2 m of the place for 10 s, within a tick, then drives on. Sent on after 3 s, it goes at once. A second one to the same place ends `There` behind it. An hour's dwell: 60 s | |
| `the_junction_is_free_meanwhile` | It stops 6 m before a line without lights: 20 cars that cross there lose no more than 0.5 s on the mean | *By hand*: leave out the hold. They wait |
| `those_behind_it` | One lane: all behind it drive on afterwards. Two lanes: at least half go round it | |
| `the_record_of_a_trip` | A record under way comes alive, drives, goes back half way and keeps its trip. One that arrived alive dwells for what its errand said. One sent while it was a record comes alive, drives there and stops | |
| `who_is_told` | `arrived` once for each trip, with the entity alive; sending the next errand from the hook works; not called after a crash, a taken car or a demotion | |
| `a_made_car_is_sent` | It is not taken away for being too many while it drives, and may go once it is there | |
| `the_same_with_workers` | 10 min, 150 cars with trips, 0 and 3 workers, and cars put in in another order: the same hash on every tick | |
| `a_street_ahead_goes_and_comes` | A chunk on the planned way goes while the car is two streets before it and comes back: it arrives, and it needs no plan because of that. A chunk whose way out is gone for good: a new plan, and it arrives. A place that is not loaded: the car drives to the edge, and on when it loads | |
| `tests/traffic_alloc.rs` | 150 cars with trips: a tick in which nobody plans allocates nothing | |

Every test that is there passes unchanged. Print the hash of `ten_minutes_without_a_touch`'s towns before and after,
by hand: they are the same.

**Bench.** `bench_trips` in `tests/bench.rs`: `bench_traffic_vehicles`' 150 cars, in the middle of a town of 45 by 45
junctions, twice: in one all are on trips of 1 to 2 km and get a new one at the end, in the other they wander. Record
by how much population's tick is longer. Target 0.05 ms, limit 0.15 ms (estimate: 0.02 to 0.05). Print plans a second,
the median and worst plan, the longest wait for one, and the worst tick. If a plan takes more than 1 ms or a car waits
more than 5 s for one, tell me and do not widen anything. `bench_minimal_traffic`, `bench_traffic_vehicles` and
`bench_road_users` stay within 5 % of the same machine's numbers from before.

**Settings.** None. **Goldens.** None.

**The rest.**
- *`pop_agent`* gets `trip`: `to`, `stops`, `junctions_left`, `stands`; null without one. No new tool.
- *Guide*, a section "Send a car somewhere" after "Take a car": a taxi in ten lines (pick a car near, `send_member`,
  the hook, send it on), what `stops` does, and the limits a game meets. "What is not built yet" loses its line on
  cars that only wander.
- *Example*, key 7: somebody stands at the edge of a street; the nearest car that is not a lorry is sent there,
  painted yellow, and stops. After 6 s it is sent to the far corner of the town. The camera stands across the street
  from them. Its own test: the car stops within 3 m of them within 3 min, and then ends its second trip `There`.

**Limits to write down.**

- A car does not ask to be let over for a turn. In dense traffic it misses one now and then and drives round.
- It stops in the lane it is in, not at the kerb, and those behind it wait or go round (POP-25).
- It stands for 60 s at the most. To keep it longer, take it: one that must leave a lane that ends may stand half way
  behind it for as long as it stands.
- A car made by `TrafficDensity` has no trip unless a game sends it, and its record goes when its car does. Mark it
  notable to keep it.
- A place further than 50 m from every lane is never reached. One that is not loaded is driven towards by the straight
  line, 800 m at a time: at a river that can be the wrong bank, and then the car gives up.
- It arrives on the side of the street that is nearest to the place.
- Lights and full streets do not count in the plan before POP-20.
- After a live car has arrived, its record's next errand begins only when the car is a record again.
- A trip that goes on as a record keeps its time of arrival. A car that was late is there at once.
- In full streets a car may give up near its place: 12 % did in the fullest test town (250 cars on 16 junctions, no
  lights, lanes that end). The hook says so; send it again if it matters.
- Cars on trips take the shortest way and do not avoid full streets, so the middle of a town fills (POP-20).
- In a town of 2,025 loaded junctions one plan takes 0.2 ms, 0.5 at worst, in one tick (0.7 and 1.1 before NAV-27); at
  most one is made every third tick.
- A car that has closed up to somebody who stands in its lane cannot go round any more, as before (POP-15, POP-27).
- A car takes a new order only while its line is far enough off: from a stand 12 m and its own length, more at speed. One
  that is nearer drives on and comes round, also to a place where it stands.
- One that is called at speed stops as soon as it can, 20 m further on at 58 km/h, and is there.
- A car that arrives as a record does not stop in the street. It dwells as a record, and drives on if it comes alive
  then.
- A car that must leave a lane that ends may stand for good behind a road user who stands in the lane that goes on,
  half way over or behind them. As before (POP-27); it goes round nobody there until POP-14.

**Not in it.** The kerb and parking (POP-25). Asking for room before a turn. Buses, and streets for some vehicles
only. Following or fleeing somebody (POP-14). A road shown on the player's map: a game has `LaneGraph::route`.
Pedestrians.

**Done when.** The tests pass and every control by hand fails as told; the bench is under its target and the others
hold; the usual gate passes with `check-server`, `check-code-pins`, `check-feature-tests` and `check-plan`.

**Review.** The Decision Maker, with two rows of eight pictures of key 7: half a second apart up to the stop, and a
second apart from where it drives off. Look for: the car stops level with the person, in its lane, not in the
junction; the one behind it stands with a gap or goes round; it drives off into the street that its way needs.

**Built, and what differs from the text above.** The rulings are `reviews/pop23-ruling.md` (the text),
`reviews/pop23-speed-ruling.md` (the limits for the speed) and `reviews/pop23-bench-ruling.md` (what a plan costs).
One protected entry, `bench_trips`. No change in `euc_nav`, no crate edge, code-pin row, golden, setting or crate.
The towns without trips have the same hashes as before, tick for tick.

- **A lane in which somebody stands** (not in the text). The example's taxi stood for good half way into the outer lane
  behind a car at a stop: the change for its turn had begun and could not end. Now a car makes no change for a turn into
  a lane that is blocked before the line, by a road user or by a car at its trip's end, and begins one only if it can be
  over even if the one ahead there stops for good. Where its own lane is blocked, neither the turn nor the last 60 m
  before the place keep it there.
- The streaming test is in `tests/trips.rs`, beside the others of trips. There are 22 tests there, 2 min with
  `--release`, two unit tests in `src/trips.rs` and three in `src/traffic.rs`.
- **From the review** (`reviews/pop23-review.md`), each shown first by a test that failed: a car that stands past its place
  is there however far; hooks run with `LiveMembers` in the world, `crashed` too; a queue in the street of the place does
  not give the way up; a car stops only once a change of lanes is over, and begins none that its lane needs while it
  stands there or is within 15 m of it.
- **A place beside the car needs no route.** `route` wants 20 m for a change of lanes and finds no way backwards, so a
  car sent to a place 3 m ahead in the next lane drove round the block. Now a place up to 20 m ahead in the car's own
  street, or for one that stops up to 15 m behind, is planned without it.
- *By hand*, each of these fails the test that is there for it: no route in `draw`, no step 4, no choice by the next exit,
  no hold at the line, neither of the rules for a blocked lane.

| Trips, 20 min | There | Gave up | Turns missed | Longest stand |
|---|---|---|---|---|
| 150 cars, lights | 913 | 0 | 122 of 4,794 | 87 s |
| 150 cars, no lights | 1,429 | 3 | 139 of 8,120 | 25 s |
| 250 cars, lights, three seeds | 811, 845, 745 | 2, 6, 7 | 153 to 229 of about 5,250 | 92 s |
| 250 cars, no lights | 1,228 | 60 | 294 of 9,988 | 25 s |
| 250 cars, lights, lanes that end | 820 | 23 | 596 of 6,346 | 33 s |
| 250 cars, no lights, lanes that end | 1,028 | 145 | 1,043 of 11,110 | 28 s |

With 150 cars the mean speed is 2.52 m/s with lights (wandering 2.86) and 4.28 without (5.27). Of 100 trips by one car
the longest took 175 s, and each ended at most 0.23 m past its place. A car that stops 6 m before a line makes those who
cross there 0.03 s slower on the mean (6.41 s against 6.38). Behind one that stands, 6 of 7 went round where there are two
lanes.

| Bench, 4-core container | Now | Before |
|---|---|---|
| `bench_trips` (what trips add) | 0.017 to 0.022 ms; worst tick 1.35 to 1.59 against 0.54 to 3.7 | new |
| one plan, 2,025 junctions | median 0.65 to 0.76 ms, worst 1.05 to 1.20; 0.8 a second; at most 3 ticks from when a car may plan, 23 s without a plan for one near its line | new |
| `bench_traffic_vehicles` | 0.116 to 0.119 ms | 0.114 to 0.117 ms |
| `bench_road_users` | 0.089 to 0.093 ms | 0.090 to 0.094 ms |
| `bench_minimal_traffic` | 0.053 ms | 0.051 ms |

### POP-24 What making cars costs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-15 | review |

**Goal.** Know where the tick of `bench_traffic_density` goes, and take out what is cheap to take out. **It begins
with a measurement and may end there.** The target of 0.5 ms is kept today, so nothing waits for it.

**Read first.** `reviews/pop33-24-ruling.md`, `reviews/pop15-review.md`. `Drive` and `bench_traffic_density` in
`tests/bench.rs`, `src/traffic_density.rs`, `population_tick_on_lanes`, the making and taking out of members in
`src/plugin.rs` and `src/traffic_vehicles.rs`.

**Steps.**

1. **Measure**, on a quiet machine, on a branch that is thrown away. Timers round the parts of a tick of `Drive`: the
   flow and the signals; counting and targets; looking for places; making a car (its record, its entity, its hooks)
   and taking one out; the paths of the cars; the rest. For each: the mean of a tick, the mean of a tick in which a
   car is made or goes, and the worst tick. For the worst, run the same ticks five times from one cloned state and
   take each tick's best, or the machine is what is measured. Write the table under "Built, and what differs".
2. **Stop here if** the whole is at most 0.25 ms in the mean, no tick is over 1 ms by its best of five, and no part
   but the flow takes over 0.05 ms in the mean. The package is then its table, and goes to `review` as "measured,
   nothing changed".
3. **Otherwise** take the largest part that is over its line, and only that one. No hash may move: no fewer cars made,
   none later, no other order. If it cannot be had without that, or takes more than about 200 lines, stop and send the
   table with what you would do.

**Tests.** None new if nothing is changed. If something is: a test that the drive makes the same cars in the same ticks
as before, by CITYHASH and by the hash of `Drive` over 60 s, printed on the commit before; `density_alloc.rs` as it is.

**Bench.** `bench_traffic_density`, before and after. Entry, target and limit stay.

**Settings, goldens, API, docs.** None, but for the build spec's table and `progress.md`.

**Not in it.** Fewer looks for places a second, making cars in parts, other caps: all of these change towns.

**Done when.** The table is in the build spec, and either step 2 holds or the one part is cheaper with every hash as
before.

**Review.** The Decision Maker, with the table. No pictures.

**Built, and what differs.** Measured, nothing changed. A world cannot be cloned, but `Drive` runs the same each time, so
it was made anew for each run. 3,600 ticks, in 474 of which cars were made (378) or went (386). In ms, the best of 15 runs
for each tick, in the build container:

| Part | Mean | Mean where a car is made or goes | Worst |
|---|---|---|---|
| Flow and signals | 0.105 | 0.110 | 0.236 |
| Paths of the cars | 0.037 | 0.038 | 0.057 |
| Tiers | 0.017 | 0.018 | 0.022 |
| Records, the list of the live | 0.015 | 0.016 | 0.020 |
| Road users, crashes | 0.012 | 0.012 | 0.018 |
| Looking for places | 0.011 | 0.074 | 0.351 |
| Making cars, and records that come alive | 0.009 | 0.059 | 0.348 |
| Counting and targets | 0.006 | 0.005 | 0.182 |
| Changes of tier, cars that go | 0.003 | 0.010 | 0.029 |
| Bodies | 0.002 | 0.002 | 0.069 |
| Entities and hooks | 0.001 | 0.007 | 0.027 |
| The rest | 0.001 | 0.002 | 0.003 |
| The whole | 0.222 | 0.361 | 0.995 |

`bench_traffic_density`, three runs: 0.243, 0.244 and 0.245 ms.

With the best of five, as step 1 says, the worst tick was 1.067 ms in one try and 1.037 in another, 7 and 4 % over the line
of 1 ms. The Decision Maker waived that line: it lies in the noise of the machine, and 1 ms once in half a second is no
hitch. Ruling: `reviews/lgt67-ruling.md`.

**Limit.** Looking for places goes over all lanes, about 0.09 ms of such a tick at 14,784 lanes, and grows with the town.
Skip far lanes by their chunks once a town has more than about 50,000 loaded lanes, or once `bench_traffic_density` is
over 0.4 ms.

### POP-25 Cars that stop at the kerb

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-17, POP-23 | review |

**Goal.** A car that a game sends somewhere to stop pulls in to the kerb there if there is room, stands as long as it
was told to while the traffic drives by, and pulls out again when there is a gap. No street locks for it. A town
without parking lanes runs as before, to the bit.

**Read first.** `reviews/pop25-ruling.md`, `reviews/pop23-review.md`. In `euc_population`: `src/traffic.rs` (`Change`,
`begun`, `may_begin`, `next_speed`, `Car::road`, `Car::advance`), `src/trips.rs`, `src/parked_cars.rs` (`Streets`,
`some_come`), `src/parking.rs`.

**Change.**

| File | What |
|---|---|
| `src/kerb.rs` (new, private) | A place at the kerb and its measures; when a car may begin; the states of a car there. Pure functions with unit tests |
| `src/parked_cars.rs` | The car lane beside a parking lane; which places are free; held spots stay empty |
| `src/traffic.rs` | A car that pulls in, stands and pulls out; rule 2 of D3 in `may_begin`; the hash |
| `src/trips.rs` | Where a stop is; its time at the kerb; `CarTrip::at_kerb` |
| `src/traffic_vehicles.rs` | Asks for places, one a tick; a car that is shut in half way `leaves` |
| `src/agent_surface.rs`, `src/lib.rs`, `AGENT.md` | `at_kerb` in `pop_agent`, the two counts in the stats |
| `tests/kerb.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| `euc_client` `examples/traffic.rs` | The taxi of key 7 pulls in |
| Module spec, `docs/guide/traffic.md`, `progress.md` | Below |

**API.**

```rust
pub struct CarTrip {
    /* as before, and */
    /// It has a place at the kerb: it pulls in, stands there or waits to pull out.
    pub at_kerb: bool,
}

pub struct TrafficStats {
    /* as before, and */
    /// Cars that stand at the kerb.
    pub at_kerb: u32,
    /// Cars on their way to the kerb or from it.
    pub pulling: u32,
}
```

`send_member` keeps its form. Its comment gets: with `stops` it pulls in to the kerb within 30 m of the place if there
are three free spots in a row and it fits; there it stands for the whole `dwell_s`. Else it stands in its lane for 60
s at most. This needs `ParkedCars` with at least one model in the world, though no spot need be taken.

**Steps.**

1. **The car lane beside a parking lane.** When `Streets` makes the spots of a lane it also notes the car lane beside
   it: the same road and way, on a piece over the same road, edge to edge within 0.3 m. None if a bike or bus lane
   lies between, or if the pieces differ in where they begin or end by more than 0.1 m.
2. **A place** (`kerb.rs`). For spots `k-1`, `k` and `k+1`, all three on the list of good spots: where the front
   stands (7.3 m before the end of `k+1`), and where on the car lane the front begins to swing in (the curve and 0.6
   of the car's length before that). Leave it out if the way in begins less than the car's length and 1 m into the
   street, or if the way out, the curve and the car's length, ends less than 1 m before the lane's end.
3. **Looking for one.** After the flow's step, at most one car a tick, the one that has waited longest: on a trip that
   stops, in the street of its place, on the lane beside a parking lane, without a place, and still far enough from
   where it would begin to brake to 3 m/s at 2 m/s². It is asked again after 0.5 s. Take the free place nearest to
   where it was sent, within 30 m. Free: no car of the list, nobody else's vehicle (`Others`), no road user, and held
   by no other car.
4. **Coming in.** It drives as to a stop in its lane, to where it begins, at 3 m/s there. It begins in the first tick
   in which it is within 1 m of that and D3 allows. Then it is a `Change` of 9 m to the parking lane that ends where
   the place says, at 3 m/s at most. It claims no way through the junction ahead.
5. **Standing.** When its front is within 0.3 m of its place and it stands, it is on the parking lane only: no
   `change`, no `beside`. It counts as there after 1 s, as in its lane. No rule for lanes that end, for a gain or for
   a turn applies to it, and `at_end` never names it.
6. **Going out.** Once its time is up, or it was sent on. It looks as often as cars look for another lane. The ones
   behind on the car lane must be able to stay behind braking 2 m/s² at most, those in the junction keep the room they
   were promised (`leaves_promised_room`), and D3 holds. Then it is a `Change` of 9 m to the car lane, from its speed
   0. It is planned for from its lane there, by the rules of `may_draw_anew`.
7. **Rule 2 of D3** in `may_begin`, for every car that begins anything, and in `insert`, for one that comes alive: if
   it would be ahead of a car on its way in or out, on the car lane, there must stay as much road as that one needs to
   be over, and its distance.
8. **Shut in.** A car half way over that has stood for a road user for 20 s goes when it is unseen, as one too many
   does.
9. **Held spots.** `some_come` passes over spots that a car of the flow holds. It asks the flow; nothing is written
   down twice.
10. **The outer lane** (D6), from 300 m before the place, with the checks of a change for a turn.
11. **When lanes come and go.** A car whose parking lane goes loses its road like any other. One that has not begun
    gives its place up when the revision changes, and looks again.

**Tests.** In `tests/kerb.rs`, on `parked_grid`, unless said. `Watch` checks that no two touch, at real sizes, with
the parked cars of the list among them.

| Test | Shows | Control |
|---|---|---|
| `a_taxi_pulls_in_and_out` | One car, share 0, dwell 90 s: it stands within 30 m of the place, wholly in the parking lane, within 2 degrees of it, for 90 s to the tick. Another one drives by at the speed it has without it. `arrived` once. Sent on after 10 s it leaves then | |
| `the_way_in_and_out_is_free` | Cars of 4.5 m and 5.2 m in every place of a street, share 1 but for the three spots: the nearest any corner comes to a parked car, in and out. At least 0.1 m. Print it | *By hand*: a curve of 12 m. It touches going out |
| `one_that_begins_gets_over` | 2,000 random cases in and as many out, on one and two lanes: from when it begins until its back is over, the car ahead brakes at 8 m/s² at a random time and stands for good, others change lanes, pull out and come alive near it. Each time it is over within 10 s | *By hand*: rule 1 without the ones ahead; and rule 2 left out. Each leaves one half way |
| `nobody_waits_for_one_at_the_kerb` | A dense street, a car at the kerb whose time is up: those that pass drive as fast as without it. It gets out in the end; print how long it took | |
| `a_queue_beside_the_place` | A red light, the queue reaches past the place: it waits straight in its lane for 8 s in all, then gives the place up. At green all drive on | *By hand*: no limit of 8 s. It waits as long as the queue stands |
| `a_town_of_stops_never_locks` | 150 and 250 cars on `parked_grid(4, 4, 100.0)`, share 0.3, each sent on to a new stop of 5 to 40 s as it arrives, 20 min, with and without lights, 3 seeds: no touch, no stand in a car lane longer than `a_full_town_of_trips_keeps_moving` allows, nobody half way over for more than 15 s. Print stops at the kerb and in the lane | *By hand*: rule 2 left out. Say if it holds without it |
| `somebody_steps_in_between` | A person half way before one that pulls in, and before one that pulls out, for 15 s: it stands, nobody is touched, and it goes on. For good: it goes 20 s later once unseen, and its record is there | |
| `the_player_parks_in_front` | A vehicle put into the third spot while it stands: it stays, the traffic drives by. Taken away: it pulls out | |
| `the_list_and_the_traffic` | Hour from empty to full while cars stand at the kerb: no car of the list comes to a held spot, all come once it is free and unseen. The car crashes, is taken, goes back to a record: its spots fill again | *By hand*: do not ask the flow. Two in one place |
| `no_room_no_kerb` | Share 1; a lorry; a bike lane between; a place 10 m before the line; an edge of a cell: it stops in its lane, 60 s at most, as in POP-23 | |
| `at_the_kerb` | 200 stops each at shares 0, 0.2, 0.4 and 0.6: print how many got a place. At 0 at least 90 % of those whose place is not near a junction | |
| `towns_without_a_kerb_are_as_before` | The hashes of `the_same_with_workers` in `tests/trips.rs` and of the bench's town with trips, before and after, tick for tick (by hand). And `parked_grid` with trips that only pass | |
| `the_same_with_workers_at_the_kerb` | Two runs, 0 and 3 workers: the same flow, store and list | |
| `tests/traffic_alloc.rs` | A tick in which cars pull in, stand and pull out allocates no more than one in which they change lanes | |

Every test that is there passes unchanged.

**Bench.** No new entry. Print beside `bench_trips` the same 150 cars in a town with parking lanes where 20 stand at
the kerb at any time: what a tick takes more, and the worst tick. If it is more than 0.03 ms, send me the figures.
`bench_traffic_vehicles`, `bench_minimal_traffic`, `bench_trips` and `bench_parked_cars` within 5 %, measured in turns
with the old build. If one is over that by less than 0.002 ms, say so and go on.

**Settings.** None. The measures are constants beside the code. **Goldens, code pins, file formats.** None.

**The rest.**

- *Module spec, population*: "Cars that stop at the kerb" after POP-23's text, the limits below, and in POP-23's
  limits "It stops in the lane it is in" gets "where there is no place at the kerb".
- *Guide*, "Send a car somewhere": it pulls in within 30 m if three spots in a row are free, so keep `parked` low
  where taxis stop. Without `ParkedCars` it stops in its lane. In "What is not built yet": parked cars do not drive
  off (POP-31).
- *Example*: key 7's taxi pulls in, waits, and pulls out.
- *POP-26's outline* gets under "To settle": a client's own list must not draw a car where one of the traffic stands
  at the kerb.

**Limits to write down.**

- It only drives forwards, so it needs three free spots in a row. In a full street it stops in its lane.
- It stands up to 30 m from where it was sent. `MemberPose` says where.
- One that waits for a gap in dense traffic may stand for long. Nobody lets it out.
- One that comes in holds up those behind it for some 5 s, and up to 8 s more where a queue stands.
- Somebody who stands in front of it half way over holds up the lane until they go, or until nobody looks after 20 s.
- Within about 15 m of a junction, and at the edge of a cell, there are no places.
- It is a car of the traffic all the time: it counts among them, needs its record, and goes when it is far off. A
  record that dwells comes alive in the lane, driving, as before (POP-32).
- Lorries and buses stop in their lane.

**Not in it.** What POP-31 has. Reverse. Bus stops. Doors, and who gets in or out: the game's. Indicators: a game
reads `CarTrip::at_kerb`.

**Done when.** The tests pass and every control by hand fails as told; the hashes without a kerb are those from
before; the benches are as said; key 7 shows it; the usual gate passes.

**Review.** The Decision Maker, with the printed figures and pictures: eight from above and eight from the pavement,
one a second, of the taxi coming in and of it going out, with parked cars before and behind it and one car driving by.
Look for a car that slides sideways, steps, or cuts a corner of a parked one. Person check: `cargo run --release -p
euc_client --example traffic`, then 7.

**If it grows past an M**, stop after step 9 with the tests that belong to it, and tell me. Step 10 can follow by
itself.

### POP-26 Parked cars online

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | POP-17 | todo |

**Scope.** Outline, filed by `reviews/pop17-ruling.md`; expand before starting. The server has the bodies near each
player. A client works out the list itself, from the seed, its lanes, the profiles and the hour, and draws it. To
settle: how a client learns which spots are gone, and that a vehicle it gets is the one on its list (a mirror of the
`SpotKey`, on gameplay's side: population has no edge to replication); what two that differ do; that a client's
own list draws no car where one of the traffic stands at the kerb (POP-25); which spots a car left lately, and the
number of the car that came after it (POP-31).

### POP-27 Traffic sees what is in the road

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-15, POP-17 | review |

**Goal.** A traffic car stops for whatever is in its way: the player on foot or in a car, a person who crosses, a car
the game took, a parked car that was pushed into the road. It follows a player who drives slowly, goes round one who
stands where there is a lane beside, takes another street where one is blocked, and drives on when the way is free.

**Read first.** `reviews/next5-ruling.md`. In `euc_population`: `src/traffic.rs` (`step`, `decide_entries`, `fits`,
`gain`, `gap_beside`, `may_begin`, `next_speed`, `insert`), `src/traffic_vehicles.rs` (`step`, `come_on`),
`src/parked_cars.rs` (`Others`), `src/lane_change.rs`. In `euc_vehicles`: `src/place.rs`.

**Change.**

| File | What |
|---|---|
| `euc_vehicles` `src/place.rs`, `src/lib.rs` | `vehicle_velocity`, beside `vehicle_pose` |
| `euc_population` `src/road_users.rs` (new) | `RoadUser`, `RoadUsers`; the box in the way of a piece of road; finding the vehicles |
| `euc_population` `src/parked_cars.rs` | `Others` uses the box from there; says which bodies it has. Same answers |
| `euc_population` `src/traffic.rs` | What each car has in its way, and the six places that use it (steps 4 to 8) |
| `euc_population` `src/traffic_vehicles.rs` | Hands the road users to the flow each tick; the width of a new car |
| `euc_population` `src/lib.rs`, `AGENT.md` | Exports; one paragraph |
| `euc_population` `tests/road_users.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| other tests that build a `TrafficCar` | `width_m: 1.8` |
| `euc_client` `examples/traffic.rs` | Key 4: a person walks across a street and back; a car stands in another |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write` |

**API.**

```rust
// euc_vehicles
/// How fast a vehicle's chassis moves. None for what is not a vehicle.
pub fn vehicle_velocity(world: &World, vehicle: Entity) -> Option<Vec3>;

// euc_population
/// Something in the streets that traffic must not drive into: a box on the ground that moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadUser {
    /// Its middle, or its feet.
    pub pos: WorldPos,
    /// From its middle to its front, and to its side.
    pub ahead: Vec3,
    pub aside: Vec3,
    pub velocity_mps: Vec3,
}

impl RoadUser {
    /// Somebody on foot: 0.6 m wide and deep.
    pub fn person(pos: WorldPos, velocity_mps: Vec3) -> Self;
}

/// Those that are no vehicles: people, animals, a barrier. The game writes them before each tick; vehicles are found
/// without it. A resource, and the world need not have it.
#[derive(Clone, Debug, Default)]
pub struct RoadUsers(pub Vec<RoadUser>);

pub struct TrafficCar { /* as before */ pub width_m: f32 /* 0.5 to 3 m */ }

impl TrafficFlow {
    /// What is in the streets beside the cars, from now until the next call. Leaves out what is not a number.
    pub fn set_road_users(&mut self, users: &[RoadUser]);
    /// The cars that stand because a road user is in their way, and for how many seconds: for a horn. Ascending.
    pub fn blocked(&self) -> impl Iterator<Item = (AgentId, f32)> + '_;
}

pub struct TrafficStats { /* as before */ pub blocked: u32 }
```

**Steps.**

1. **The box.** Move `Footprint` to `src/road_users.rs`, and let `Others` use it. `SAME_ROAD_M` (3 m) goes with it.
2. **In the way of a piece of road.** For a straight piece from `a` to `b` with direction `d` along the ground, and a
   strip of half width `w`:
   - along and across are the box's middle from `a`, in the frame of `d`; its half sizes there are the sums of
     `|ahead · d| + |aside · d|`, and the same across, as `reaches_into` has them;
   - it is not in the way if it is 3 m or more above or below the road there;
   - stretch it across by the part of its velocity across `d` times 1 s, on the side it moves to;
   - it is in the way if the stretched box reaches into the strip, its far end is past `a` and its near end before `b`.
     The gap is its near end, not below 0. Its speed is `velocity · d`, not below 0.

   `w` is half the car's width and 0.3 m. Use `det` or plain arithmetic only. Unit tests here.
3. **In the way of a car.** Keep the users sorted by `x`. For each car, take those within its look of its front by
   plain distance, found by `x` first; with none there is nothing more to do. The look is twice `wants_m` to a
   standing car. Then walk the way from the front: the lane from `s_m` on, each connector ahead (points 2 m apart at
   most) and its lane, until the look is used up or a straight piece has a user in the way: the nearest on that piece
   is the one. For a car that changes lanes also walk its old lane, while `old_lane()` says that it still follows
   there. Keep the nearest as `{ gap_m, mps }`, once a tick, after `let_in` and before `decide_entries`.

   Write the walk along a lane as one function of a lane, a place on it, a half width and a length: steps 5, 6 and 7
   use it too.
4. **Following.** In `next_speed`: `a` is also at most `follow_mps2(gap_m, mps, CAR_COMFORT_MPS2)`. Nothing else there
   changes. A car never brakes harder than its 8 m/s², so somebody who jumps out is still hit.
5. **At a line.** In `decide_entries`, a car that is not in and has a user in its way with `gap_m + stopping_m(mps) <
   to_join_m + needs_m` is held there: `Hold::Blocked`, asked right after the signal. It makes no claim, and those
   behind it at the line are held as for any hold. If the user is past the line, 2 s of standing draw another way, as
   for `Hold::Room`; if it is before the line, do not draw again. In `fits`, the room also ends at a user on the lane
   or the pieces it runs on into: its near end and `stopping_m` of its speed.
6. **Changing lanes.** `ahead_on` is used for gap and speed only: let its callers take the nearer of the car and the
   user there, so that `gain`, `gap_beside` and `has_way_out` weigh both. `may_begin` also asks for the new lane:
   - ahead: as for a car ahead;
   - beside and behind: take the lane's direction where the car would be and look straight back, 60 m from its back. The
     nearest user with its front behind the car's front must leave `min_gap_m` and must not need more road to stop than
     the gap and the car's own `stopping_m`. One that reaches beside the car refuses the change.
7. **Coming.** `insert` refuses a place with `NoRoom` by the same two questions. `come_on` gives the width from
   `half_extents_m[0]`.
8. **Standing.** A car slower than 0.1 m/s with a user no further than `min_gap_m + CREEP_M` counts its seconds;
   another one is set to 0. `blocked()` and `TrafficStats::blocked` read that. Add the seconds to `state_hash` only
   where they are above 0, so that a town without road users keeps its hash.
9. **Finding them.** In `TrafficVehicles::step`, after `let_go` and before the flow's step: every `Vehicle` with a pose
   and a model, but not one whose entity is a live car of `runs`, nor a body `ParkedCars` has. Then those of
   `RoadUsers`. Reuse the buffer and the query.
10. **The bench**, the spec's row, `budgets-sync --write`, the example, the guide.

**Tests.** In `tests/road_users.rs` unless said. "Touch" is the overlap of the boxes, from the vehicles' transforms.

| Test | Shows | Control |
|---|---|---|
| `a_car_stops_for_a_person` | At 8, 14 and 25 m/s, a person stands in the lane 120 m on: the car stands 1 to 4 m before them, and never brakes harder than 4 m/s². They leave, and it drives on. | Without `RoadUsers` it drives over them. |
| `somebody_who_crosses` | One walks across at 1.4 m/s, 3 s before the car would be there: no touch, and the car goes on once they are off its strip. One who walks along the kerb 1 m outside the strip slows nobody. | *By hand*: stretch by 0 s, and the car begins to brake later. Print both ticks. |
| `it_follows_a_slow_player` | A `Vehicle` driven at 5 m/s ahead: the car follows at the model's distance for a minute, no touch. | |
| `one_close_behind_does_not_stop_it` | A vehicle 3 m behind a car at 14 m/s, and one that comes the other way through a bend: the car's speed is the same, bit for bit, as without. | *By hand*: stretch along the way too. |
| `a_player_across_the_road` | A vehicle stands across two lanes: cars both ways stop, no touch, `blocked` counts those in front only, and the seconds grow. | |
| `round_one_that_stands` | Two lanes one way, a vehicle stands in one: of 20 cars that come, 15 at least pass in five minutes, no touch. | One lane: none passes. |
| `no_change_into_a_player` | A player's car beside, just behind, and coming up fast on the other lane: no change begins that makes it brake harder than 3 m/s². | *By hand*: leave out the question behind. |
| `a_blocked_street_leaves_the_crossing_free` | A vehicle stands 3 m behind a junction in one street: nobody stands inside, the other streets pass as many cars as without within 20 %, and those bound there draw another way. | *By hand*: leave out step 5. |
| `one_in_the_middle_of_a_junction` | A vehicle stands in it for two minutes with 40 cars about, then goes: no touch, and a minute later every car has moved. With lights, without, and with every arm green. | |
| `a_pushed_parked_car` | One of `ParkedCars` pushed 2 m into the lane: cars stop. The ones still in their spots slow nobody: speeds are the same, bit for bit, as with an empty kerb. | |
| `a_car_the_game_took` | Taken in a street and left standing: those behind stop. Despawned: they go on. | |
| `nobody_comes_into_one` | Vehicles and people on hidden places of the lanes, `TrafficDensity` fills the town: no new car touches one, or makes a moving one brake harder than 3 m/s². | *By hand*: leave out step 7. |
| `over_and_under` | One on a bridge 5 m above the lane, and one with a place that is not a number, change nothing. | |
| `ten_minutes_with_a_wanderer` | 150 cars on 16 junctions; a player's car goes round at 10 m/s and stops now and then, 30 people cross at any place and wait at the kerb if a car is nearer than its road to stop and 5 m. No car drives into one that it could have stopped for at 6 m/s². No car stands more than three minutes with nobody in its way and no light against it. | The same without step 4 touches. |
| `the_same_town_without_them` | With no road users, `state_hash` after ten minutes is what it was before this package (write the number from `trees` into the test's comment, not into a golden). Two runs with them, at 0 and 3 workers, are the same. | |
| `tests/traffic_alloc.rs` | A warm tick with 64 road users allocates nothing. | |

In `ten_minutes_with_a_wanderer` the test itself says who could have stopped: at the tick a user came into a car's
strip, `v² / 12 + 0.5 m` was less than the gap. Count the others and print them.

**Bench.** `bench_road_users` in `tests/bench.rs`: the town of `bench_minimal_traffic` with 150 cars, and 64 road users
in its streets: 8 that drive in the lanes, 16 that cross, 40 on the pavement. Time `set_road_users` and the flow's step
together, less the step of a clone without them. Target 0.1 ms, limit 0.2 ms (estimate: 0.03 to 0.08). Print the
worst tick, and beside it what finding the vehicles costs with 50 parked bodies. `bench_minimal_traffic` and
`bench_traffic_vehicles` must stay within 5 % of the same machine's numbers from before.

**Settings.** None. The second, the 0.3 m and the 60 m are constants beside the code. **Goldens.** None.

**Limits to write down.**

- They give way to nobody who is not in their way yet: at a junction a player is not a car with a claim. They see one
  who crosses a second before.
- A street of one lane stays shut behind something that stands in it. Nobody turns round or drives over the kerb.
- A car that has closed up to 15 m cannot go round any more (POP-15), so the first ones behind the player wait.
- Behind a car that changes lanes, a road user in a bend is looked for along a straight line.
- Somebody who jumps out nearer than the car can stop at 8 m/s² is hit.
- A long vehicle across the road counts as a little longer than it is, up to half its width.

**Not in it.** Bodies (POP-28). Swerving, fleeing, anger, a horn's sound: the game has `blocked()`. Giving way to the
player at junctions, and zebra crossings (with POP-06 and POP-21). Emergency vehicles (POP-07). Live pedestrians of
population as road users: POP-06 adds them. Online: the server sees its players' vehicles by itself, and the game writes
its pawns; nothing else changes there.

**Done when.** The tests pass and every control by hand fails as told; the bench is under its target; the other two are
within 5 %; the usual gate passes with `check-server`, `check-code-pins`, `check-feature-tests` and `check-plan`.

**Review.** The Decision Maker, with eight pictures a second apart of key 4's view, from a street corner. Look for: a
car that stands before the person with a gap, the next one behind it, and both gone on afterwards.

**Built.** As written, with these differences:

- **The look reaches through every junction whose line is near.** Twice `wants_m` is about 4 m for a car that stands, so
  one at a line saw nobody in the junction, drove in at green and stood there. Now the look goes at least to the lane
  after each junction whose line lies within twice `wants_m`, and as far beyond as the car needs to be out.
- **Everybody behind counts, not the nearest.** Behind somebody who stands, one may still come up fast.
- **Two ahead are kept, not one**: the nearest, and the one that leaves the least road to stop in. One that drives ahead
  must not hide one that stands further on, nor one on a changing car's old lane one on its new lane. The search ends
  where nobody further on can count (review, M2).
- **A car that waits to be let in outlasts a player beside it.** The ten seconds after which it is given up run only while
  no road user keeps it from beginning (review, M1).
- **`blocked()` leaves out who would wait at a red or amber light anyway**, so a game sounds no horn at a player there
  (review, S1).
- With nobody else among the world's vehicles the search ends at their count. Each car first gathers those near it, and a
  connector that is straight is one piece.
- `a_car_stops_for_a_person` has its person 180 m on at 25 m/s: at 120 m the driver model itself brakes at 5.1 m/s², as it
  would for a car that stands there (at 150 m 3.2, at 180 m 2.2).
- The control "leave out step 5" must leave out both halves of it: `Hold::Blocked` alone or the room in `fits` alone
  keeps the crossing free in `a_blocked_street_leaves_the_crossing_free`. No test holds the room in `fits` alone. `one_in_the_middle_of_a_junction` fails without
  `Hold::Blocked`.
- `the_game_takes_a_car` (POP-13) now asks that the car behind one the game took stays behind it.

| Measured | |
|---|---|
| Stands before a person | 2.0 m, braking at 1.3 (8 m/s), 1.7 (14 m/s) and 2.2 m/s² (25 m/s, 180 m) |
| Somebody who crosses is seen | 1.4 m from the strip, a second before they are in it |
| Behind a player at 5 m/s | 6.95 m, where the model wants 7.03 |
| One stands in a street of two lanes | 18 of 20 cars go round it in five minutes |
| A blocked street | 1,574 cars through the other streets in ten minutes, 1,610 without; none into it; nobody inside the crossing |
| One in the middle of a junction, 2 minutes | nobody stands inside; 22 (lights) and 30 (none, all green) of 40 cars went past it |
| Cars that came where 60 road users are | 14,400, none in one, none makes one behind it brake harder than 3 m/s² |
| Ten minutes with a wanderer | 388 crossings, nobody hit; the longest stand is 58 s. In a town with two lanes each way: 248, nobody, 125 s. Without step 4: 64 hit that need not have been |
| `state_hash` without road users | as before the package |
| `bench_road_users` | 0.093 ms; worst tick 0.31 to 0.64. Finding them among 35 parked cars: 0.013 to 0.017 ms |
| The other two benches | By the clock `bench_minimal_traffic` is the same, and `bench_traffic_vehicles` takes 0.115 to 0.117 ms instead of 0.110, accepted once by the Decision Maker; the next package compares with 0.117. Each takes 1.8 % more instructions (callgrind, the whole bench program against the one before the package) |

### POP-28 Cars near the player are solid

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-27 | review |

**Goal.** Nobody walks, drives or shoots through a traffic car near a player, on the server as on the clients. The
traffic itself runs as before, to the bit, and nothing is seen to change when a body comes or goes.

**Read first.** `reviews/next6-ruling.md`. In `euc_vehicles`: `src/plugin.rs` (`ChassisSystem`), `src/follow.rs`
(`FollowSystem::step`), `src/lod.rs` (`stand`), `src/external.rs`. In `euc_population`: `src/traffic_vehicles.rs`
(`step`, `let_go`), `src/parked_cars.rs` (`bodies_come`, `Round`). In `euc_physics`: the head of `src/tick_interp.rs`.

**Change.**

| File | What |
|---|---|
| `euc_vehicles` `src/path_body.rs` (new), `src/lib.rs` | The mark and three functions |
| `euc_vehicles` `src/plugin.rs` | Registers the mark; `ChassisSystem` gives such a vehicle its followed body |
| `euc_vehicles` `src/follow.rs` | Tracks a vehicle for drawing when it is first put on its path (D4) |
| `euc_population` `src/traffic_vehicles.rs` | Who has a body: step 4 |
| `euc_population` `src/parked_cars.rs` | `BODY_M`, `BODY_GOES_M`, `NEARER_M`, `ground_m` become `pub(crate)`, for one set of numbers |
| `euc_population` `src/plugin.rs`, `AGENT.md` | Hands the sources over; one paragraph |
| Tests: `euc_vehicles` `tests/path_body.rs` (new); `euc_population` `tests/traffic_bodies.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs`; `euc_gameplay_net` `tests/vehicle_world.rs`, `tests/vehicle_shots.rs` | Below |
| `euc_client` `examples/traffic.rs` | Key 5: a street corner with loose crates and a person who does not look; a car with a body has another tint |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write` |

`euc_gameplay_net` changes in its tests only. As I read them its sources need nothing; if you find that they do, stop
and tell me.

**API.**

```rust
// euc_vehicles
/// Gives a Kinematic vehicle a chassis body that goes where its path takes it, from this tick on. What is dynamic is
/// pushed by it, and it is pushed by nothing. Call it before [`VehicleSet::PREPARE`]. Refuses one that is not
/// Kinematic, that a network moves, or whose model is not loaded, and a place where something that moves stands.
/// Nothing happens to one that has it already.
pub fn give_path_body(world: &mut World, vehicle: Entity) -> Result<(), VehicleError>;
/// Takes it away again.
pub fn take_path_body(world: &mut World, vehicle: Entity);
pub fn has_path_body(world: &World, vehicle: Entity) -> bool;

// euc_population
impl TrafficVehicles {
    /// The most cars with a body, round all sources together: 64 unless you say otherwise. 0 for none.
    pub max_bodies: u32;   // a public field
    /// How many have one now.
    pub fn bodies(&self) -> u32;
}
```

**Steps.**

1. **The mark.** `PathBody`, a private component without fields, registered with `register_reflected` like the others,
   so that a saved or copied world keeps it. `give_path_body` asks for room as `stand` does, with the kept or the
   model's collider at the vehicle's `WorldTransform`, and drops the hits whose body is `BodyKind::Static`, sensors,
   and its own. Its refusal is `VehicleError::CannotPlace` with a reason.
2. **The chassis system.** Read the mark in the same query. A Kinematic vehicle with it and with a loaded model gets
   `followed_body()`, its collider and no `Wheels`; without it, `NoBody` as now. "Followed" is now asked in two
   places, for `new_rigid` and again in `Change::Body`: make it one function of both, or the second gives the wrong
   body. Such a body must not be in `started`. On a vehicle of another fidelity the mark says nothing.
3. **Drawing.** Where `FollowSystem::step` inserts `Follow`, after it wrote the new `WorldTransform`: if the world has
   a `TickAlpha`, `PreviousTransform::track`. Not before that write, or the first frame is drawn from where the car
   was spawned. A server has no `TickAlpha` and does nothing.
4. **Who has one.** `let_go` takes the mark off whatever it lets go of. At the end of `TrafficVehicles::step`, from
   the places of the sources as `ParkedCars` takes them, and each car's `MemberPose`, with the buffers reused:
   - one further than 96 m loses its body;
   - of those within 80 m without one, the two nearest ask for it. At the cap, the furthest gives way to one that is
     16 m nearer, and only once the new one was not refused;
   - one that is refused waits half a second, kept in its `Run`, so that it does not stand in the way of others;
   - without sources nobody comes. Without lanes the bodies stay as they are, and the cars stand.
5. **The bench**, the spec's row, `budgets-sync --write`, the example, the guide.

**Tests.** "Overlap" is how far a capsule or a box reaches into the car's box, from the transforms after the tick.

| Test | Shows | Control |
|---|---|---|
| **`euc_vehicles` `tests/path_body.rs`** | | |
| `a_body_goes_with_its_path` | Straight, round a bend of 8 m and up a slope at 14 m/s: after each tick the body is where the vehicle is, within 1 mm. The vehicle is where one without a body is, within 1 mm. `Velocity` is the same within 0.01 m/s. | *By hand*: a dynamic body in `Change::Body`. |
| `it_comes_and_goes` | Given and taken 20 times on the way: one body or none, never two, no `Wheels`, and the material and layer that a game set on the collider are still there. | |
| `not_into_somebody` | Refused with a person's capsule or a crate inside, granted once they are out, and granted on a kerb and on a ramp. | *By hand*: count static hits too, and the kerb refuses. |
| `a_crate_in_the_road` | A crate of 20 kg and 0.5 m before a car at 14 m/s: it is thrown ahead, always finite, never faster than 28 m/s. On the backend's step only a crate that is awake is thrown (PHYS-87). A lorry over a crate of 0.7 m, and one of 0.8 m: the same. A player's car between a lorry at 3 m/s and a wall: finite, never faster than 10 m/s. The path's vehicle is, bit for bit, where it is without them. | |
| `it_can_become_a_real_one` | Made `Reduced`, path removed, at 14 m/s: the next tick it has a dynamic body at 14 m/s within 0.2 and its place within 5 cm. | |
| `drawn_as_before` | With a `TickRecorder` and three frames a tick at 14 m/s: from frame to frame the drawn car goes 7.8 cm, within 1 cm, while the body comes and goes. | *By hand*: leave out step 3. It must stand still for a tick. |
| **`euc_population` `tests/traffic_bodies.rs`** | | |
| `the_flow_does_not_notice` | 150 cars, ten minutes, one source that drives about, `max_bodies` 64 and 0: `state_hash` the same on every tick, every vehicle within 1 mm. The same at 0 and 3 workers, to the bit. | |
| `those_near_have_one` | On every tick: nobody beyond 96 m has one, nobody within 80 m has gone without for more than 2 s, not more than `max_bodies`. With `max_bodies` 8, once the source has stood for 10 s they are the nearest eight, up to 16 m. | |
| `a_person_is_pushed_not_passed` | Somebody who stands in the lane and is not in `RoadUsers`, at 8 and 14 m/s: after their own move they never overlap by more than 2 cm and go ahead at the car's speed. Print the same at 20 and 25 m/s. | `max_bodies` 0: the car goes through them. |
| `beside_a_wall` | A wall 0.4 m from the car's side, somebody of 0.7 m between, cars at 14 m/s: never behind the wall, never pushed into it by more than 2 cm at the end of a tick, and once the cars are gone they walk 1 m away. | |
| `on_the_roof` | Put on the roof of a car that stands at a light: they stand there; it drives off, they come down behind it, and the next car stops for them (they are in `RoadUsers`). | |
| `the_parked_cars_stay_parked` | Cars and lorries, parked cars on both sides, ten minutes: `ParkedStats::gone` is 0. | |
| `the_game_takes_one_with_a_body` | By each of the three ways in the guide: no mark, no kinematic body, one dynamic body or none, and the car behind stops. | |
| `tests/traffic_alloc.rs` | A warm tick in which nobody comes or goes allocates nothing. | |
| **`euc_gameplay_net`** | | |
| `vehicle_world.rs`: `a_driver_stops_at_a_car_of_the_traffic` | At 50 ms, a player drives at 5 m/s against a networked car that stands on its path with a body, and holds the throttle for 3 s: both sides have it stopped, no overlap over 5 cm, not more than 3 corrections over 5 cm after the first half second. | The same without the body: corrections go on for as long as they push. Print both counts. |
| `vehicle_shots.rs`: `a_shot_stops_at_a_car_of_the_traffic` | A networked car on its path passes at 14 m/s before a target: the server and the shooter agree that the car was hit, at 0 and 100 ms. | Without the body the server hits the target. |

If the harness has pawns on foot beside vehicles (`common/rides.rs`), do the first of the two with somebody who walks
as well.

**Bench.** `bench_traffic_bodies` in `tests/bench.rs`: the town of `bench_traffic_vehicles` twice, side by side, with
`max_bodies` 64 and with 0, the source where about 32 cars have a body. Time population's tick and the world's schedule
together, and record the difference. Target 0.06 ms, limit 0.12 ms (`reviews/pop28-bench-ruling.md`). Print the number
of bodies, the cost of one, and the worst tick. `bench_traffic_vehicles` stays within 5 % of **0.117 ms**, not of 0.110,
and `bench_parked_cars` and `bench_road_users` within 5 % of the same machine's numbers from before.
`bench_car_kinematic` stays under its target.

**Settings.** None. **Goldens.** None.

**Limits to write down.**

- A car on its path cannot be pushed, and pushes as hard as it takes. Until POP-29 a player's car stops dead at it,
  and is thrown by one that drives into it.
- Nobody is hurt by it. `CharacterMovement::pushed_by_mover` says that something moved into a pawn; which car, and how
  fast, the game asks.
- At 20 m/s somebody in the way is pushed; at 25 m/s the car goes through them. It concerns only those whom the game does
  not name in `RoadUsers`, or who come too late for the car to brake.
- Somebody between two cars that both have a body can be pressed some centimetres into one: 6 cm in the example.
- Somebody on the roof is not carried, nor is a car on a lorry's bed.
- Beyond 80 m cars have no body on the server. A shot from further off passes through there, though the shooter's own
  client shows a hit.
- Somebody who is no source, more than 80 m from everybody who is, passes through as before.
- A car whose place is taken when its body should come stays a ghost until the place is free.

**Not in it.** Crashes, wrecks and damaged cars (POP-29). Swerving, driving on after a crash, chasing (POP-14). Damage
to people: the game's. A body on parked cars further off. Being carried on a roof.

**Done when.** The tests pass and every control by hand fails as told; the bench is under its target and the others
hold; the usual gate passes with `check-server`, `check-code-pins`, `check-feature-tests` and `check-plan`.

**Review.** The Decision Maker, with eight pictures half a second apart of key 5's view. Look for: tinted cars near
the camera and plain ones far off; crates before a bumper and none inside a car; the person ahead of or beside the
car, never in it; no car out of its lane.

**Built, and what differs.**

- **A followed body has the vehicle's centre of mass.** Without it the `Velocity` that physics writes back was up to
  0.53 m/s off the path's in a bend, for the velocity is the one of another point. It is the same body that a network
  client gives to somebody else's vehicle, so that one changed too, and rightly: the server sends the velocity of the
  centre of mass (Decision Maker).
- **The sources are read from the world**, as `ParkedCars` does it, so `src/plugin.rs` did not change.
- **Which cars are near is looked at every second tick.** At every fourth a town full of cars gives its first bodies too
  slowly, and one within 80 m went over 2 s without.
- **`bench_traffic_vehicles` runs with `max_bodies` 0**, so that it goes on measuring what it did, and
  `bench_traffic_bodies` has tighter limits than planned (`reviews/pop28-bench-ruling.md`). It has two sources, at
  (90, 90) and (210, 210): one in the middle has only about 20 cars with a body.
- **The network tests have 50 ms each way**, 100 there and back. With 100 each way, and players drawn 80 ms late as in
  those tests, every claim is refused as too old, with traffic or without.
- A crate of 0.5 m is thrown ahead by a car, and one of 0.8 m by a lorry. On the backend's step only a crate that is
  awake is thrown (PHYS-87). Smaller ones lie untouched under the box.
- The example's street is key 5, with cars orange that have a body: six crates, and somebody who walks to and fro without
  looking and is not in `RoadUsers`. Pictures were looked at in the review and are not in the repository.

| Measured | |
|---|---|
| Velocity of the body against the path's | 0.0003 m/s apart at most |
| A crate of 20 kg struck at 14 m/s, 0.5 m by a car, 0.8 m by a lorry | 14.1 and 14.2 m/s at most |
| A player's car between a lorry at 3 m/s and a wall | 5.1 m/s at most |
| 150 cars, ten minutes, a source that drives about | up to 45 bodies; `state_hash` the same on every tick as with none, and at 0 and 3 workers |
| Somebody who stands in the lane, 8, 14 and 20 m/s | overlap 0, goes ahead at the car's speed. At 25 m/s the car goes through them |
| Beside a wall 0.4 m from the car | never into the wall, and they walk away |
| On the roof of a car that waits | come down behind it; the next car stops 2.3 m off |
| Parked cars and lorries beside the traffic, ten minutes | none pushed; 64 parked and 27 driving bodies at once |
| Online, a car at 5.6 m/s against one that stands | 1 mm deep, no correction over 5 cm after half a second; without the body 36 |
| Online, on foot | not into it, no correction; without the body 17 |
| Online, 24 shots through a line of cars, 0 and 50 ms each way | all agreed, 12 and 15 at cars; without bodies 12 and 9 agreed, none at a car |
| `bench_traffic_bodies` | 0.035 ms for 29 bodies, 0.0012 ms each |
| `bench_traffic_vehicles` | 0.114 to 0.116 ms, before 0.114 to 0.118. With 64 bodies allowed 0.122 to 0.129, for 0.75 % more instructions; that the rest is the memory cache, for physics runs between two ticks of population, is inferred and not measured |
| `bench_parked_cars`, `bench_road_users` | as before |

Each control by hand fails as told: a dynamic body in `Change::Body` breaks four tests, counting static things as in the
way breaks `not_into_somebody`, and leaving out the tracking breaks `drawn_as_before`.

### POP-29 A crash takes a car out of the traffic

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-28 | review |

**Goal.** A player who drives into a traffic car meets a car, not a wall: both are thrown as their weights say, the
struck one brakes and stands, the traffic treats it as something in the road, and it is gone when the player comes
back.

**Read first.** `reviews/next6-ruling.md`, D5 and D6, and POP-28 as it was built. In `euc_vehicles`: `src/lod.rs`
(`promote`, `stand`), `src/external.rs` (`rolling_wheels`), `DamageEffects::is_crippled`. In `euc_population`:
`src/road_users.rs`, `src/tiers.rs` (`plan_with_traffic`: `leaving`).

**Change.**

| File | What |
|---|---|
| `euc_vehicles` `src/path_body.rs`, `src/lib.rs` | `leave_path`, `can_follow_path` |
| `euc_population` `src/crashes.rs` (new, private) | Whether two boxes meet, how fast, and how hard. Pure functions with unit tests |
| `euc_population` `src/traffic_vehicles.rs` | Finds crashes, keeps the wrecks, says when they leave |
| `euc_population` `src/member.rs`, `src/plugin.rs` | The hook `crashed` |
| Tests: `tests/crashes.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs`; `euc_vehicles` `tests/path_body.rs`; `euc_gameplay_net` `tests/vehicle_world.rs` | Below |
| `euc_client` `examples/traffic.rs` | Key 6: a car that is driven into a queue |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write` |

**API.**

```rust
// euc_vehicles
/// Lets a vehicle go from its path: Reduced, with a dynamic body that goes on as it went, its wheels rolling and
/// `input` in place of whatever it had. Call it before [`VehicleSet::PREPARE`]. Refuses one that is not Kinematic or
/// that a network moves, and one without ground under a wheel; then nothing has changed.
pub fn leave_path(world: &mut World, vehicle: Entity, input: VehicleInput) -> Result<(), VehicleError>;
/// Whether it is whole enough to follow a path: not with a burst tyre, a lost wheel or a dead engine, nor exploded.
pub fn can_follow_path(world: &World, vehicle: Entity) -> bool;

// euc_population
pub trait MemberHooks {
    /// A car of the traffic was struck, or is too damaged to drive on. It has its body, brakes, and is traffic no more.
    /// Population takes it away when it has stood for a while and nobody looks. Remove its [`PopulationMember`] to
    /// keep it.
    fn crashed(&self, world: &mut World, entity: Entity, member: &PopulationMember) { /* nothing */ }
}
```

**Steps.**

1. **`leave_path`.** As `promote` does without its easing: `stand` without the question for room (the other car is
   there), wheels from `Wheels::rolling`, `Reduced`, the path and the mark removed, `Velocity` kept, the input written
   whole. `vehicles.chassis` does the rest in the same tick.
2. **Who can strike.** In `find_road_users`, beside the box of each vehicle: whether it is a dynamic one (not
   Kinematic), and its mass. A parked car still in its spot is none, or a lorry that brushes one with its tail would
   count as struck.
3. **Whether.** Between `let_go` and the flow's step, for each car with a body and each striker whose middle is within
   20 m and 3 m of height, in id order (a striker may hit two cars):
   - both boxes on the ground, as POP-27 has them, at the end of this tick and of the next, by their velocities, each
     5 cm wider all round. No overlap at either: nothing;
   - the normal is the box axis, of the four, that has them furthest apart now, or overlaps least;
   - closing is the relative velocity along it. The car's own change of speed is `closing · m_other / (m_own +
     m_other)`. From 1 m/s (`CRASH_MPS`) on, it is a crash: `leave_path` with the brake full on and nothing else,
     `forget` the car, and count it among this tick's road users. If `leave_path` refuses, the car stays as it is.
4. **Too damaged.** On one tick in 30 for each car with a body: one that `can_follow_path` denies leaves in the same
   way. A game that breaks a car further off takes it, as now.
5. **Wrecks.** Keep each wreck's id and the tick of its crash. Each tick, while its entity has `PopulationMember` and
   no path: `MemberPose` follows `vehicle_pose`, and its tail is kept. After 60 s (`WRECK_S`) it is in `leaving()`, so
   it goes under the rule for a car at the end of its road: both ends unseen and `min_spawn_m` off. Its record goes on
   as if the car had been driven away; one that population made goes for good. If the game removes `PopulationMember`,
   or puts the vehicle on a path, population forgets it.
6. **The hook.** `step` has no hooks: it lists who crashed, and the plugin calls `crashed` after it, before the
   members are planned.

**Tests.** In `tests/crashes.rs` unless said.

| Test | Shows | Control |
|---|---|---|
| `two_equal_cars` | A player's hatchback at 14 m/s into the back of a standing one, head on into one at 8 m/s, and into a side: 0.1 s later the momentum of both is within 15 % of before, the struck car moves away from the blow, and the damage of the two is within a factor of 2. Boxes never overlap by more than 20 cm. | *By hand*: `CRASH_MPS` 1000. The player stands dead, the other has not moved. |
| `a_nudge_is_a_wall` | At 1.5 m/s into a hatchback, and a motorbike of 200 kg at 5 m/s into a lorry: nothing leaves the traffic. At 2.5 m/s it does. | |
| `a_near_miss_is_none` | A player passes 100 cars at 20 m/s, 0.3 m from their sides, in both directions: none leaves the traffic. | *By hand*: look 15 ticks ahead with a box 0.5 m wider. |
| `the_others_stop_behind_it` | A crash in a full street: those behind stop without touching, `blocked()` counts them, and where there is a second lane they go round. | |
| `one_after_another` | A player at 30 m/s into the last of a queue of five: each that is struck leaves in its turn, every number is finite, none is faster than 30 m/s. | |
| `a_wreck_goes_unseen` | It is there for as long as a source looks, however long; there for 60 s though nobody looks; then gone, both ends unseen and 25 m off, and the street flows. Its record is there again and gets a new car later. | *By hand*: leave out the tail. A lorry goes in view. |
| `a_wreck_that_is_taken` | The game removes `PopulationMember` and drives off: population never takes it away. | |
| `a_broken_car_stops` | A tyre burst or an engine killed by `damage_vehicle` on a car with a body: it brakes and stands within half a second plus its road to stop. | |
| `ten_minutes_of_a_bad_driver` | 150 cars, a player at 20 m/s who brakes for nobody, the source follows them: finite, no two boxes of the traffic overlap, never more than 64 bodies on paths, and two minutes after the player left the town every wreck is gone and every car has moved. The same at 0 and 3 workers. | |
| `the_same_town_without_a_crash` | A player who drives as in POP-27's test and strikes nobody: `state_hash` as with POP-28. | |
| `euc_vehicles`: `a_vehicle_leaves_its_path` | At 14 m/s, straight, in a bend and on a slope: the next tick it is within 5 cm of its path's place and within 0.3 m/s of its speed; with full brakes it stands within 15 % of the road that the same car takes when it was Reduced all along. | |
| `vehicle_world.rs`: `a_driver_who_strikes_traffic_agrees_again` | At 50 and 100 ms, 14 m/s into a standing car: a second after the blow the driver's car is within 5 cm of the server's, and stays there. | |
| `tests/traffic_alloc.rs` | A warm tick with 8 strikers among 64 bodies allocates nothing. | |

**Bench.** `bench_crash_watch`: 64 cars with a body, 16 strikers that pass close by; what steps 2 and 3 take in
population's tick. Target 0.015 ms, limit 0.03 ms (0.01 at first, from an
estimate of 0.002 to 0.008 that was wrong; the Decision Maker changed it to fit what was measured). Print what a tick with a crash costs.
`bench_traffic_bodies` and `bench_traffic_vehicles` within 5 % of POP-28's.

**Settings.** None. **Goldens.** None.

**Limits to write down.**

- Below the threshold a traffic car is a wall, and a player at its bumper cannot shove it, however long they push.
- A struck car does not drive on. In a street of one lane the others wait behind it until it goes, and it does not go
  while somebody looks or stands near.
- A car is let go up to two ticks before the blow. Once in a long while the two then miss each other by a few
  centimetres, and it brakes and stands for nothing.
- A struck car has no driver to get out. The game puts one there in `crashed`.
- On the driver's client the struck car is a wall until the server's answer comes, as with another player's car
  (VEH-17).
- A blast or a shot that breaks nothing does not move a car. A game that wants it to calls `leave_path` itself, or
  takes the car.

**Not in it.** Steering of any kind (POP-14). Anger, horns, police (POP-07). Damage to people. Broken parts to look at.

**Done when.** As for POP-28.

**Review.** The Decision Maker, with two rows of eight pictures: key 6 at a tenth of a second from the last tick
before the blow, and a second apart from there. Look for: both cars moved by the blow, on their wheels or thrown
believably, not one inside another; the queue behind stopped with gaps.

**Built, and what differs.**

- **The world is read first and changed after.** Who is struck is found over all cars, then each leaves its path.
- **Near is by reach, not 20 m.** A striker is looked at more closely if the circle it can fill in two ticks meets the
  car's. It is the same answer sooner: with 20 m the watch took 0.030 ms.
- **The wreck's minute counts from the tick of the crash**, that tick included.
- **`two_equal_cars` measures the blow too.** Behind and head on, the damage of the two is within a factor of 2. Into a
  side it is 0.40 against 0.99, for a car has fewer parts at its side than at its front; there the test asks that both
  feel the same impulse, which they do to the last newton second, and that the damage is within a factor of 4. Momentum is taken along the ground: a blow head on
  lifts both cars.
- **The network test has 25 and 50 ms each way**, 50 and 100 there and back. The driver who brakes 0.2 s after the blow is
  within 1 mm a second later. One who keeps the throttle down and pushes the wreck on is 4 and 7 cm off for as long as
  they push, and within 2.2 cm once it stands: the client sees the wreck where it was a moment ago.
- **`a_near_miss_is_none` passes 85 and 86 cars**, 171 in all: a queue of 100 does not come alive in one street.
- **`the_same_town_without_a_crash` compares with a town without bodies**, in which nobody can crash, rather than with a
  number from POP-28, which proved the two equal.
- **A path that is not on the ground** (found in review). A car is lifted to where it stands as it leaves a path that
  runs below the ground: 0.25 m below, its springs threw it up at 2.8 m/s, and now not at all. From 0.25 m above it drops,
  and is settled after 59 ticks (`a_vehicle_leaves_a_path_that_is_not_on_the_ground`).
- **A wreck that falls** more than 10 m is old at once and its record stays where it last was, or the record would never
  have a car again (found in review). When its ground is taken away it is gone after 89 ticks (`a_wreck_that_falls`).
- The example's key 6 sends no car into a lorry. A hatchback at 14 m/s changes the speed of 18 t by 0.8 m/s: a wall.

| Measured | |
|---|---|
| A vehicle that leaves its path at 14 m/s: straight, in a bend, up and down 8 % | 1.2 mm and at most 0.017 m/s off after a tick; its road to stop is at most 3.4 % longer than a Reduced car's |
| Two hatchbacks, 14 m/s: into the back, head on against 8 m/s, into the side | momentum lost 4.5, 6.9 and 6.9 %; thrown at 6.7, 11.0 and 6.6 m/s; 8.1, 14.0 and 8.4 kN s; never in each other |
| 1.5 m/s into a hatchback, a motorbike at 5 m/s into a lorry; 2.5 m/s | none; a crash |
| 30 m/s into a queue of five | four leave, one after another; nobody over 30 m/s |
| A car broken at 16 m/s: front tyre, rear tyre, engine | stands after 17.7, 14.4 and 14.0 m |
| Twenty cars that come upon a wreck in three minutes | one lane: none passes. Two: all twenty |
| Ten minutes of a player who brakes for nobody, 150 cars | 113 crashes, no two cars of the traffic in each other, at most 64 bodies on paths; two minutes after they left every wreck is gone and all 141 cars that drove have moved; the same at 0 and 3 workers |
| `bench_crash_watch` | 0.0097 to 0.0121 ms over nine runs for 64 bodies and 16 who pass at 0.4 m; population's whole tick with a crash 0.37 ms |
| `bench_traffic_bodies`, `bench_traffic_vehicles` | 0.035 to 0.038 and 0.116 to 0.120 ms; POP-28's build on the same machine in turn 0.037 to 0.039 and 0.117 to 0.120 |

Each control by hand fails as told: with `CRASH_MPS` 1000 the player loses all momentum at the first car; without the
tail the lorry goes in view; and looking 15 ticks ahead with a box half a metre wider, 86 of 100 cars crash at a player
who passes them.

**Review.** The Decision Maker asked for changes on 2026-12-29 and approved the package with them, the pictures and the
points above included: [reviews/pop29-review.md](../../../../reviews/pop29-review.md).

### POP-30 Virtual trips get their routes in parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-03, NAV-27 | review |

**Goal.** The virtual simulation keeps to its budget when a crowd sets out at once in a large town. A long trip gets
its route a few ticks later.

**Read first.** `reviews/nav27-ruling.md`. `src/virtual_sim.rs` (`step`, `route_trip`), `src/route.rs`,
`src/lane_router.rs`, `src/store.rs` (`apply`, `send`, `promote`, `demote`), `population_tick_on_lanes` in
`src/plugin.rs`.

**Change.**

| File | What |
|---|---|
| `src/route.rs` | `CoarseRouter::route_part` with its default, `RoutePart`; a finished route put into the cache |
| `src/lane_router.rs` | `LaneRoutes`, `LaneRouter::kept` |
| `src/virtual_sim.rs` | The queue, the nodes, `waiting` |
| `src/plugin.rs` | Keeps `LaneRoutes` in the world and hands it to the router |
| `src/agent_surface.rs` | `waiting` beside `routed` |
| `tests/virtual_sim.rs`, `tests/virtual_alloc.rs`, `tests/bench.rs` | Below |
| Both specs, `AGENT.md`, `progress.md` | Below |
| `verify/baselines/reference/euc_population.json` (protected) | One entry |

**API.**

```rust
/// How far a route is that is searched in parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutePart {
    There,
    NoWay,
    /// Ask again with the same trip in the next tick.
    GoesOn,
}

pub trait CoarseRouter {
    fn route(/* as before */) -> bool;

    /// As [`Self::route`], but may stop once `nodes` is used up; it takes from `nodes` what it used. The default does
    /// the whole route and leaves `nodes` alone.
    fn route_part(&mut self, kind: AgentKind, from: WorldPos, to: WorldPos, nodes: &mut u32, out: &mut Vec<CoarsePoint>)
        -> RoutePart { /* route() */ }
}

/// What a [`LaneRouter`] keeps from tick to tick: a planner, and the trip it searches for.
#[derive(Clone, Debug, Default)]
pub struct LaneRoutes { /* private */ }

impl<'a> LaneRouter<'a> {
    /// As [`Self::new`], and long routes are searched in parts, tick after tick.
    pub fn kept(graph: &'a LaneGraph, routes: &'a mut LaneRoutes) -> Self;
}

pub struct VirtualSimConfig {
    /* as before, and */
    /// Most nodes of the router's graph searched in one step. A route that needs more goes on in the next one, and its
    /// trip goes direct until it is there.
    pub route_nodes_per_tick: u32, // 600; at least 1
}

pub struct VirtualStats {
    /* as before, and */
    /// Trips that wait for a route, after the step.
    pub waiting: u32,
}
```

**Steps.**

1. **The router.** A router made with `kept` begins a search when it is asked for another trip than the one it
   searches for (kind and both ends, to the bit), and goes on otherwise. `LanesChanged` is `NoWay`. A router made with
   `new` or `with_costs` keeps nothing and does whole routes, as now.
2. **The queue.** At the beginning of a step, before the parallel part, the queue is worked off from its head until
   the nodes are used up or it is empty. For each: is it still the same trip (D6)? Is its route in the cache by now?
   Else `route_part`. With `There` the route goes into the cache and the trip on it; with `NoWay` the trip stays
   direct; with `GoesOn` it stays the head. Doing this first means that the parallel part sees the new records.
3. **New trips**, in id order, as now: from the cache; else, while `routes_per_tick` allows, `route_part` with what is
   left of the nodes, if nobody waits. With `GoesOn`, or if somebody waits or no nodes are left, it goes to the end of
   the queue, if fewer than 32 are there. It counts as `direct` in that step, and as `routed` in the one in which its
   route comes.
4. **The plugin** takes `LaneRoutes` out of the world for the tick and puts it back, and makes one if there is none.

**Tests.** In `tests/virtual_sim.rs` unless said; those with a `LaneRouter` on `grid(12)`.

| Test | Shows | Control |
|---|---|---|
| `a_long_route_comes_later` | One trip that needs over 600 nodes: direct for as many ticks as nodes / 600, then on its route, with `arrive_tick` and points as from `LaneRouter::new` at once. A short one has its route in its first tick | |
| `never_more_than_its_nodes` | 5,000 wake within a second, trips of 1 km: a router that counts sees at most 600 nodes in any tick, and never more than 32 wait | *By hand*: give each trip its own 600. Over |
| `a_trip_that_changed_gets_no_route` | While it waits a trip is sent elsewhere, comes alive, comes alive and goes back, is removed and its slot used again, or arrives: the route is not put on it, and no route is left in the cache without a user | *By hand*: check the slot only |
| `two_wait_for_one_route` | Two trips between the same tiles: one search | |
| `a_chunk_ends_the_search` | A chunk comes while one waits: it stays direct, and the next one in the queue gets its route | |
| `streaming_all_the_time` | A chunk comes or goes in each tick for 10 s: nobody waits longer than the queue is long, short routes are still found | *By hand*: begin the search again. The queue stands |
| `a_games_router_is_as_before` | A router with `route` only: the state hash of `run_city` is as before the change, for all worker counts | |
| `the_same_with_workers_in_parts` | 10,000 ticks with a `LaneRouter` that keeps: the same hashes with 0, 2 and 5 workers and shuffled | |
| `tests/virtual_alloc.rs` | A warm tick in which a search goes on and does not end allocates nothing | |

Every test that is there passes unchanged.

**Bench.** `bench_virtual_routes` in `tests/bench.rs`: your crowd. 5,000 vehicles near one source in the town of 45 by
45, trips of 2 km, all set out within 60 ticks; measured are the ticks in which somebody waits. Today 4.6 ms, 6.0 at
worst. Target 0.5 ms, limit 0.8 ms (estimate: 0.3), as the module's row for the virtual simulation. Print the same for
800 m, the worst tick, how many of the 5,000 got a route and how long the longest waited. If the worst tick is over
0.8 ms on a quiet machine, send me the figures: then 600 is too much, or the end of a route costs more than I think.

**Settings.** None. **Goldens.** None.

**Limits to write down.**

- A trip that waits is where a direct trip would be, and jumps to its route when that is there: some 25 m for each
  second it waited. Only records do so.
- 32 trips wait at most. When a crowd sets out at once in a large town most of it goes direct, as before.
- 600 nodes a tick are about 13 trips of 2 km a second. A town with more has the rest go direct, or shares routes.
- A chunk that comes or goes ends the search under way, and that trip stays direct.
- `VirtualStats::routed` counts a trip in the step in which its route came, so in a step it can be more than
  `errands`.
- A game that calls `population_tick` with `LaneRouter::new` has whole routes, as before. `LaneRouter::kept` is the
  better one.

**Not in it.** Routes for trips that a game sent and that no car drives. Saving the queue. Better routes for walkers.

**Done when.** The tests pass and the controls by hand fail as told; the bench is under its target; `bench_trips` and
the others are within 5 %; the usual gate passes.

**Review.** The Decision Maker, with the bench figures. No pictures.

**Built, and what differs.**

- The tests with lanes are in a file of their own, `tests/virtual_routes.rs`. `a_trip_that_changed_gets_no_route` is a
  unit test in `src/virtual_sim.rs`, as sending an agent on is not public there.
- A trip is the same one only if its whole motion is, not just that it travels without a route: a trip that came alive
  and went back has another beginning. A direct trip whose time is up counts as arrived.
- Going into the queue takes one of `routes_per_tick`, as a route does. So with 0 nobody waits, and at most four a tick
  do. With a router that has whole routes only, nothing changes: the hashes of `run_city` are those from before.
- `LaneRouter` is no longer `Clone` and `Copy`, since it may hold its `LaneRoutes`. `MAX_WAITING` (32) is public.

Measured, in the town of 2,025 junctions, 5,000 cars that set out in the same second, one core of the build container,
in the ticks in which somebody waits:

| Trips of | Median | p95 | Worst | Got a route | The last after |
|---|---|---|---|---|---|
| 800 m | 0.20 ms | 0.24 | 0.53 | 107 | 1.4 s |
| 2 km (`bench_virtual_routes`) | 0.20 ms | 0.25 | 0.50 | 43 | 3.3 s |

### POP-31 Parked cars drive off

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-25 | review |

**Goal.** Now and then a parked car starts, pulls out when there is a gap, and drives away in the traffic. It is the
same car: nothing about it jumps, changes colour or is lost. The streets stay as full as the hour wants. A world whose
profiles do not ask for it runs as before, to the bit.

**Read first.** `reviews/pop31-ruling.md`, `reviews/pop25-ruling.md`, `reviews/pop25-review.md`. In `euc_population`:
`src/parked_cars.rs` (`step`, `some_go`, `some_come`, `take_body`), `src/kerb.rs`, `src/traffic.rs` (`insert`,
`pulls_out`, `may_pull_out`, `change_road`, `on_lane`), `src/traffic_vehicles.rs` (`come_on`, `path_of`),
`src/plugin.rs` (how a member comes). In `euc_vehicles`: `src/path_body.rs`, `src/follow.rs` (`taking_over`),
`src/lod.rs` (`may_leave`).

**Change.**

| File | What |
|---|---|
| `euc_vehicles` `src/path_body.rs`, `src/lib.rs`, `tests/` | `take_path` |
| `src/profile.rs` | `parked_leave_per_h` |
| `src/leaving.rs` (new, private) | Who wishes to leave and for how long; the road ahead; how many a lane keeps. Pure functions with unit tests |
| `src/parked_cars.rs` | The wishes, the tries, the change-over, the memory of spots that a car left |
| `src/parking.rs` | The dice of another car in the same spot |
| `src/kerb.rs`, `src/traffic.rs` | A car that begins at the kerb, beside the middle of the lane |
| `src/traffic_vehicles.rs` | A `Run` and a path for it, with the body if it had one |
| `src/traffic_density.rs` | Whether a district may have one more, its id, and its place in the count |
| `src/plugin.rs`, `src/member.rs`, `src/lib.rs`, `AGENT.md` | A member from a car of the list; the hook |
| `tests/leaving.rs` (new), `tests/parked_alloc.rs`, `tests/bench.rs` | Below |
| `euc_client` `examples/traffic.rs` | A rate of 4 in its town |
| Module spec, `docs/guide/traffic.md`, `progress.md`, POP-26's and POP-32's outlines | Below |

**API.**

    // euc_vehicles
    /// Lets a vehicle with a body of its own go along a path: it is Kinematic from this tick on, with a body
    /// that its path moves, as after `give_path_body`. It goes on from where it is; what it is off the path
    /// fades. Call it before `VehicleSet::PREPARE`.
    ///
    /// Refuses one that is Kinematic, that a network moves, that is too broken to follow a path, that does not
    /// stand or roll upright on its wheels or stands on something that moves, that is too far off the path, and a
    /// place where something that moves, or may, is in the way. Then nothing has changed.
    pub fn take_path(world: &mut World, vehicle: Entity, path: KinematicPath) -> Result<(), VehicleError>;

    // euc_population
    pub struct PopulationProfile {
        // ... after parked:
        /// How often a parked car that can get out drives off, a real hour: 0 to 12, 0 for never. 1 is a busy
        /// street. The world clock's speed does not change it.
        #[serde(default)]
        pub parked_leave_per_h: f32,
    }
    pub struct ParkedStats {
        // ...
        /// Cars that drove off since the resource was made.
        pub drove_off: u32,
    }
    pub trait MemberHooks {
        // ...
        /// A parked car drives off: the vehicle on `entity` is a car of the traffic from now on, `member`. It is the
        /// same entity if the parked car had one. Else it is new, and `was_parked` is false. If you do not say
        /// otherwise this is `unparked`, for one that had an entity, and then `spawned`.
        fn drives_off(&self, world: &mut World, entity: Entity, car: &ParkedCar, member: &PopulationMember,
            was_parked: bool) { ... }
    }

**Steps.**
1. **The wish.** In `some_go`, for each car it looks at that stays: with a rate above 0, a number from 0 to 1 from the
   world's seed, the spot and which half second it is. Below `rate * 0.5 s / 3600 s` it wishes to leave. Keep at most
   four wishes, each for 20 s; with four there, or a second one in the same tick, the new one is dropped. A wish goes
   when its car goes from the list.
2. **A try.** One wish a tick at most, in turn, each no more than 10 times a second. First what is cheap: the archetype
   is in `TrafficVehicles` with the same vehicle; the car is `ours`, `is_whole`, settled and within 5 cm and 1 degree of
   its list place, or has no entity and is further than `BODY_M`; its lane has a `car_lane` that `goes_on`.
3. **The road ahead.** Along the parking lane from its front to the rear of the next car of the list, both from where
   they stand: at least `sweeps_m`. On the car lane the curve, its length and the way out's end (`out_m`) fit before the
   lane ends.
4. **Nobody near.** No road user of this tick (a person, or a vehicle that is not population's) with a point within
   1.5 m of its box, over the ground and within 3 m of height.
5. **The street keeps its cars.** Of the spots of its piece of lane, those whose dice say taken at this hour are what it
   wants. After it, the piece has at least `floor(0.75 * wanted)`.
6. **The count.** `TrafficDensity` says whether the district at its place may have one more: `live + 1` is no more than
   `ceil(1.1 * target)`. If the car goes, it counts there at once.
7. **The flow.** The car stands on the parking lane, its front where it is, `aside_m` to the right of the lane's line
   (its middle, measured at the lane), and pulls out: `pulls_out`, `may_pull_out`. It holds its spot and the next two
   the way it goes, until it is out. `change_road` and `on_lane` move the lane it leaves by `aside_m`, so that the
   offset shrinks with the change. There is no way in to draw (`came_m`).
8. **The change-over**, all or nothing. The path is made from the flow's road, at speed 0. With an entity: only if one
   more body is allowed (`TrafficVehicles::max_bodies`); `take_path`; `ParkedCar` goes, `VehicleInput` is the default,
   `Body` goes from the list's. Without: a new entity with the vehicle at the path's place, as a member that comes has.
   Then the record (`MADE`, the seed is `appearance_seed`, the next free id), its tier by distance, `LiveMembers`,
   `MemberPose`, `Run`. The car goes from `shown`, and `revision` goes up. `PopulationStats::made` counts it. Last the
   hook. If the path, the flow or the body refuses, take back what was put in: the wish stays.
9. **The spot.** Remember it with how often a car has left it. For 2 minutes nobody comes. After that `some_come` throws
   the dice for the model, the place and the seed with that number mixed in; `taken` stays. 256 spots; the oldest goes
   first. One further off than where cars go from the list is forgotten.
10. **Without lanes, sources, `TrafficVehicles` or `TrafficDensity`** nobody wishes.

**Tests.** `tests/leaving.rs`, on `parked_grid` or one street, unless said. `Watch` and the real boxes of all cars, also
those of the list. A test may set the rate to 12, and wait: a given car then wishes once in 5 minutes on average, so
choose the seed.

| Test | Shows | By hand, must fail |
|---|---|---|
| `a_parked_car_drives_off` | A viewer 10 m off. In the tick it goes: the same entity, colour seed, model; its chassis is within 1 mm of the tick before, and over the next 60 ticks no step sideways of more than 2 mm more than its speed explains. `drives_off` once. It is a car of the flow, and later in the car lane | The path without `aside_m`: it steps or slides |
| `a_far_one_too` | 120 m off: the list has it in one tick and an entity in the next, within 5 cm and 1 degree, never both, never none, seen or not | |
| `the_way_out_is_free` | Every pair of the two lengths 3.9 to 5.2 m and both edges of their places, lanes of 3.0 and 3.5 m, and a bend of 60 m: a car with exactly the road that step 3 asks: no corner nearer than 0.05 m to the next car. Print the least, and how far the tail goes over the parking lane's outer edge | `sweeps_m` less 1.5 m: it touches |
| `one_that_begins_gets_over_from_the_list` | 2,000 random cases like POP-25's: parked cars at random, others brake hard and stand, change lanes, pull in to places ahead of it and come alive. Each is over within 8 s | Hold only its own spot: a car pulls in, or one of the list comes, on its way |
| `who_does_not_leave` | One case each: a person 1 m from the door, on the roof, or in front; the car boxed in; nudged by 10 cm; damaged; taken (`Full`) in the same tick; without its model in the traffic; the player's car parked in the row; a district with target 0; no `TrafficDensity`. None leaves in 5 minutes at 12, and in the same run without the reason the car does. Once the person has gone, it does too | Without step 4: it goes from under them |
| `somebody_gets_in_its_way` | A person steps before it half way out: it stops, nobody is touched, and it goes on. The player gets in, hits it and shoots it (crippled) in the tick after it left: it is the game's or a wreck as any car of the traffic, once, and its spot stays empty | |
| `a_spot_has_one_holder` | A town at 0.6 and 12, 150 cars with stops at the kerb, 10 minutes, each tick: no spot is on the list and held by the flow, no two boxes touch, no spot of a car that left is taken within 2 minutes, none is taken in view. As many entities as cars | Do not take it from the list until the next tick |
| `the_share_holds` | An hour (10 minutes unoptimised) at 0.3 and 0.6, rate 4, nobody looks: the cars on the list are at least 0.85 of those at rate 0, at every minute. And somebody who sees a whole street for an hour: each piece of lane has at least the three quarters. Print how many left | Without step 5: the seen street empties |
| `the_traffic_keeps_its_count` | The same hour with a traffic target: the live cars are never more than `ceil(1.1 * target)` because of it; print the density error with rate 0 and 4 | Without step 6 |
| `another_car_comes` | The spot of one that left has another model, place or seed later. Away 1,650 m and back: the first car again | |
| `none_leaves_unasked` | Rate 0: list, flow and store tick for tick as in a world without the wish at all, on the town of stops. A profile without the field reads as 0; -1, 12.1 and not a number are refused | |
| `the_same_with_workers_when_they_leave` | 0 and 3 workers: the same flow, store and list | |
| `euc_vehicles`, `a_standing_vehicle_takes_a_path` | From its springs to a path 4 cm and 0.8 degrees off: no step over 1 mm in a tick, off by less than 1 mm after 10 s; it has a body in every tick. And each refusal leaves it as it was | |
| `tests/parked_alloc.rs` | A tick in which cars wish and are refused allocates nothing | |

Every test that is there passes unchanged. By hand: the flow's hashes of `the_same_with_workers` (`tests/trips.rs`) and
of `the_same_with_workers_at_the_kerb`, before and after.

**Bench.** No entry. Print beside `bench_parked_cars` the same town with rate 0 and with 12, four wishes that are all
refused: what a tick takes more. More than 0.03 ms: send me the figures. `bench_parked_cars`, `bench_trips` and
`bench_traffic_vehicles` at rate 0 within 5 %, or 0.002 ms.

**Settings.** None. **Goldens, file formats, crate edges.** None.

**The rest.**
- *Guide*, "Parked cars": the rate and what to choose (1 for a city, 4 to see it often); it needs `TrafficDensity`, and
  the same archetypes in `TrafficVehicles` with the same vehicles; `RoadUsers` keeps a car from leaving while somebody
  stands at it, so name the player there; remove `ParkedCar` to keep one for good; `drives_off`. "The same car stands in
  a spot every day" gets "unless it drove off while you were near". "What is not built yet": traffic does not park for
  good (POP-32).
- *Module spec*: "Parked cars that drive off" after POP-25's text, with the limits. *Example*: rate 4.

**Limits to write down.**
- Nobody gets in: an empty car starts (POP-06). No lights or engine before it moves; a game can add them in
  `drives_off`, which runs in the tick before.
- It only drives forwards. One that is boxed in stays: at a share of 0.6 some 7 in 10, so the number of cars that leave
  is lower there than the rate says.
- In view a street loses up to a quarter of its cars and gets none back (POP-32). A piece of lane with one car may lose
  it, and one with two or three keeps all but one.
- A car longer than 4.7 m that stands at the kerb's edge goes up to some 0.25 m over it with its tail as it leaves.
- Those that leave come on top of the traffic, up to 1.1 times the target.
- Where the traffic is full, one that wants to leave waits until a made car that nobody sees has gone. If somebody sees
  them all, it stays.
- At most four cars wish at a time, for 20 s each. That is 12 a minute at worst for all that are in reach, boxed-in ones
  too, so where many hundreds are parked fewer leave than the rate says.
- It starts without a sign, also for somebody 2 m beside it.
- After it has left, a car is as any made one: it wanders, and goes unseen.
- 256 spots are remembered. With more the first car may stand there again.
- Not for online games (POP-26). Nothing is saved.

**Not in it.** POP-32. Reverse. A car that leaves because the hour wants fewer: those still go unseen.

**Done when.** The tests pass and every change by hand fails as told; the hashes at rate 0 are those from before; the
bench is as said; the example shows it; the usual gate passes.

**Review.** The Decision Maker, with the printed figures and eight pictures, two a second, from the pavement beside a
car that leaves, with one parked ahead of it. Look for a slide or a step in the first second. Person check:
`cargo run --release -p euc_client --example traffic`, then 3, and stand still for a minute.

**If it grows past an M**, leave the cars without an entity (step 8) for last. If that is what is too much, say so: cars
within 80 m only are still worth having.

**Built, and what differs.**

- A car also stays if a car of the traffic holds one of the next two spots, or if the way out would end too near the end
  of the car lane for a change of lanes there. The spots it holds end at the first one with a car of the list in it.
- `take_path` refuses one that rolls as a Reduced vehicle between two of its half steps, so there it takes a tick more.
  Parked cars stand, so it does not matter to them. In the tick in which a body turns from dynamic to one that its path
  moves, physics tells the velocity 0; `give_path_body` does the same.
- Without `aside_m` nothing slides, as the path begins where the car is. But then the flow has the car up to 0.17 m
  beside where it stands. The test looks at that.
- `a_spot_has_one_holder` looks at the list, the boxes and the entities. Which spots the flow holds is not public:
  `one_that_begins_gets_over_from_the_list` shows that they are kept. It has three towns of 150 cars with stops, from
  which 73 parked cars left in 10 minutes at a rate of 12.
- A parked car that only the count of its district keeps back asks for room, and then made cars that nobody sees go, down
  to the target (`reviews/pop31-review.md`). Before that, 5 left in an hour in a town that no car drives out of, and then
  none.
- The town of stops that `tests/kerb.rs` had is in `tests/support/stops.rs` now, for both. Its tests are as they were.
- Each change by hand makes its test fail.

Measured:

| What | |
|---|---|
| In the tick in which it leaves, and sideways in the second after | under 0.001 mm off, under 0.001 mm a tick |
| Nearest corner to the next car, all lengths, places, lanes and bends | 0.08 m; 0.10 m for a car of 5.2 m |
| Over the outer edge of the parking lane with the tail | 0.17, 0.21 and 0.18 m for 3.9, 4.5 and 5.2 m |
| 2,000 random streets | 4,200 left, each out within 6.2 s |
| A street of 480 m for an hour, rate 4, nobody looks | 70 left at a share of 0.3, 42 at 0.6; at least 0.90 and 0.97 of the cars there |
| The same while somebody sees all of it | 11 and 18 left; 37 of 48 and 84 of 102 there |
| 47 cars wanted in a town that no car drives out of, an hour | 145 left at rate 4, 184 at 12; at most 52 cars. How far the count is off its target: 0.007 at rate 0, 0.075 at 4, 0.068 at 12 |
| The same while somebody looks down a street, rate 4 | 109 left, 32 of them in the last quarter of an hour; no car went in view |
| The example's town, on the walk, rate 4 | 8 left in ten minutes, 24 in thirty. From above, where every car is seen, 6 and then none |
| Four cars that wish all the time and are refused | 0.02 ms a tick more, with 4,100 people in the road |
| `bench_parked_cars`, `bench_trips`, `bench_traffic_vehicles` | as before |

### POP-32 Traffic parks for good

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-31 | todo |

**Scope.** Outline, filed by `reviews/pop31-ruling.md`; expand before starting. A car of the traffic pulls in, stays,
and is on the list of parked cars. To settle:
- *The hand-over*: the same entity, by `leave_path`, on its brakes. It stands up to 2 degrees askew, and the list takes
  the place it has, not that of the dice. Only one that is whole.
- *Who*: made cars that wander, as many as leave (`parked_leave_per_h`), where the street has fewer than the hour wants.
  A game's own by an errand.
- *Where*: two free spots in a row are enough, in over the first, and its front near the end of the second. By dice
  alone there is such a pair within 30 m at a share of 0.4 nearly always, at 0.6 in 8 of 10 cases and at 0.8 in 3 of 10
  (three in a row: 8, 4 and under 1 in 10). In towns it is less; count them there before choosing.
- *What the list remembers*: a car the dice do not know, as long as it is in reach. `some_go` must not take it for one
  that nobody wants while it is seen. What stands in its spot afterwards.
- *The share*: with this, a street in view can get back what it lost, and POP-31's three quarters can be looked at anew.
- *Who holds the spot*: the flow until the list has it, in the same tick. It leaves the count of its district.
- *Records*: a member that parks for good is `PARKED` in that spot, and the drawn car gives way to it. A made one's
  record goes. A member that dwells comes alive at the kerb and not in the lane.
- *Owners*: a record with a home has its car near it. Nobody walks to it before POP-06.

### POP-33 A car's plan in parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-28 | review |

**Goal.** No car's plan takes more than about 0.6 ms of a tick, also to a place that no way leads to. Today that is
6.3 ms, six times for each such trip. Towns whose plans are short run as before, to the bit.

**Read first.** `reviews/pop33-24-ruling.md`. `src/trips.rs` (`plan`, `plan_beside`, `Trip::plan`, `note`, `IN_VAIN`),
`src/traffic.rs` (`plan_ways`, `set_trip`, `may_draw_anew`, `state_hash`), `src/lane_router.rs` (the same for virtual
trips), `LanePlanner::begin` and `go_on` in `euc_nav`.

**Change.**

| File | What |
|---|---|
| `src/trips.rs` | `plan` in two: what is searched for, and what is made of the route |
| `src/traffic.rs` | The search under way; `plan_ways` begins it and goes on with it; the hash |
| `tests/trips.rs`, `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| Module spec, `docs/guide/traffic.md`, `progress.md` | Below |

**API.** None. `TrafficStats` stays.

**Steps.**

1. **Count first.** For each plan, the nodes it takes: in the towns of TRIPHASH and CITYHASH, in `bench_trips`, and
   for 300 random places 800 m off in `grid(45)`. Print median and most. If the most is over 2,000, take the next full
   thousand above it, up to 4,000. If that is not enough, send the figures before going on.
2. **A search under way.** The flow keeps, beside its planner: the car's id, the place it goes to, the number of the
   street it was in, where on the lane it began, the end of this part of the way and whether it is the last. One at
   most.
3. **Beginning.** As now: one tick in three, the car that has waited longest. `plan_beside` and what fails at once stay
   in that tick. Then the search gets the tick's nodes; if it is done, everything is as today.
4. **Going on.** In each tick after that, at the same place in the step, with the same number of nodes. Nobody else
   begins. `asked` of the car stays until its plan is taken, so it keeps its place in the order.
5. **The end.** The car is looked up by its id. It gets the plan, or the one in vain, if it has the same place to go
   to, is in the same street and in no junction, is not at the kerb, and `may_draw_anew`. Otherwise the search is
   dropped and nothing is counted. How near it came (`nearest_m`) is reckoned from where the search began.
6. **Dropped at once** when the car gets another trip or is taken out, and when `go_on` says `LanesChanged`.
7. **The hash** gets the search while there is one: the id, the street, where it began, and in which tick.

**Tests.** `tests/trips.rs`, unless said.

| Test | Shows | By hand, must fail |
|---|---|---|
| `a_place_that_no_way_leads_to` | `grid(20)` and a street apart from it, one car sent there: the search runs over more ticks than one, the trip ends as given up after six plans, and the car drives on all the while | |
| `a_long_way_round_is_found` | A place 300 m off across a gap, and the only way there several kilometres long: found, and it arrives. With 50 nodes a tick, by a constant for tests, too | Give up after the first tick's nodes |
| `parts_do_not_change_the_way` (unit test) | 100 random trips in `grid(12)`, a car that stands: the plan with 20 nodes a tick is the one in one go | |
| `a_plan_for_a_street_that_is_behind` (unit test) | The car passes its line while the search runs: dropped, nothing counted, and it plans in the next street. The same with a new trip, with the car taken out, and with a chunk that goes | Take the plan whatever the car did |
| `others_plan_meanwhile` | 100 cars on trips and 20 more sent to the street apart: everybody gets a plan in the end. Print the longest wait for one; at most 60 s | |
| The same twice, with one such search under way | Cars put in forwards and backwards: the same hash in each tick | |
| `tests/traffic_alloc.rs` | A tick in which a search only goes on allocates nothing once warm | |

TOURHASH, TRIPHASH and CITYHASH stay. If one moves, a usual plan took more than a tick: see step 1.

**Bench.** No entry. `bench_trips` within 5 %. Printed beside it: in `grid(45)`, one car sent to a street that no way
leads to, the worst tick against the one before this change, with the median of the ticks of the search; at most 1 ms,
0.6 is what I expect.

**Settings, goldens, file formats, crate edges.** None.

**The rest.** *Guide*: the limit about places that cannot be reached, if there is one, gets "takes up to a few seconds
until `GaveUp`, and costs no hitch". *Module spec*: a line in "Built" under POP-23 and the limit below.
*`navigation.md`* line on 6.3 ms: "in parts since POP-33".

**Limits to write down.** While one car searches far, the others wait for theirs, about 0.2 s among 15,000 lanes; many
that are sent where no way leads hold up the rest by six times that each. Congestion counts as it is when the search
comes to a lane.

**Not in it.** Remembering places that cannot be reached. Two searches at once. Virtual trips (they have it since
POP-30). A budget shared by both: together they are at most 2,600 nodes, about 0.8 ms.

**Done when.** The tests pass and the changes by hand fail as told; the three hashes are those from before; the bench
is as said; the usual gate passes.

**Review.** The Decision Maker, with the counts of step 1, the bench and the longest wait. No pictures.

**Built.** `WaySearch` in `src/trips.rs`: `begin` finds what needs no search, `go_on` gives the planner 2,000 nodes a
tick, and `Trip::take` counts. `plan_ways` in `src/traffic.rs` holds the search under way.

Step 1, in nodes for each plan:

| Where | Plans | Median | 99 of 100 | Most |
|---|---|---|---|---|
| The towns of TOURHASH and TRIPHASH | 2,379 | 25 | 687 | 991 |
| `bench_trips` | 539 | 288 | 976 | 1,039 |
| 300 random places 800 m off in `grid(45)` | 300 | 465 | 914 | 1,036 |

No car plans in the town of CITYHASH. So 2,000 it is, with twice the room, and TOURHASH, TRIPHASH and CITYHASH stay.

`bench_trips` prints what a place costs that no way leads to in `grid(45)`, the best of five for each tick: 32 ticks of
searching within the minute that is measured, 0.49 ms in the median and 0.51 at worst. All in one tick it was 5.37.
`bench_trips` itself, eight runs in turn: 0.0113 ms in the median (0.0099 to 0.0122), 0.0110 before (0.0097 to 0.0126).

The longest wait for a plan of the 100 cars on usual trips is 27.2 s, and the same with the whole search
in one tick: it comes from cars that stand too near their line to plan. The 20 sent to the street apart never get a plan
all the way, and drive about for 98 s at the longest until they give up.

*Differs*:

- The search is dropped as soon as it is for nothing (another trip, another street, no plan wanted any more), not only at
  its end, so the next car waits less.
- A car whose search is dropped goes behind the others that wait (the review's S1). Else one long search that begins again
  with each chunk would keep the whole town from planning. Test: `a_dropped_search_goes_behind_the_others`.
- `a_place_that_no_way_leads_to` and `a_long_way_round_is_found` are unit tests in `src/traffic.rs`, with a flow and no
  vehicles: they look at the search. "The same twice" is in `others_plan_meanwhile`: ten minutes with the cars put in
  forwards and backwards, by the hash of each tick.
- In `tests/traffic_alloc.rs` a plan that is found still allocates its list of streets, as before.
- By hand each of these makes a test fail: the plan is taken whatever the car did, or without `may_draw_anew`; given up
  after the first tick's nodes; a new trip or a car taken out does not stop the search; a chunk that goes counts as one
  in vain; a dropped search keeps its place; the hash leaves the search out.

Review: `reviews/pop33-review.md`, approved.

## Module rules for implementers

1. Population is deterministic from seed and clock.
2. Spawns never pop in view.
3. The CPU budget stays fixed as counts grow.
