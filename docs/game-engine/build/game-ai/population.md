# Population build spec (`euc_population`)

| | |
|---|---|
| Module spec | [game-ai/population.md](../../modules/game-ai/population.md) |
| Crates | `euc_population` (L3) |
| Level now | profiles, districts and density (POP-01, review); virtual store (POP-03, review) |
| Next level | v1 traffic (P4), v2 pedestrians (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

`euc_population` holds the data model (POP-01, review): profiles, district rules and tables, the
district map over world partition's leaf cells, spawn-tile capacity and the density field.
Cooked district and capacity payloads stream with world
partition's cells (POP-10, review): `"district"` and `"spawn_capacity"` payload kinds fill the
`DistrictMap` and `CapacityMap`. The virtual store and its coarse simulation are POP-03
(review): records for every member without an entity, stepped at 1 Hz near a source and
0.1 Hz beyond, routed on the lane graph. Nothing spawns yet. The other WPs are outlines.
Settings: 18 keys, none live.

## Work packages

### POP-01 Profiles, districts and density

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-01 | review |

**Goal.** The crate exists. A game describes who lives where as data: population profiles
(archetype mixes, densities over the day, weekday and weather modifiers), district rules (which
profile, a density scale, driver parameters, police presence, a response ETA floor), and a
district map over world partition's leaf cells (a 16 m raster per cell plus polygon overrides).
A density field turns those, the world clock and the weather into a target count of pedestrians
and vehicles for every 32 m spawn tile within range of a set of sources, in a fixed order and
without allocating once warm. Nothing spawns: spawning is POP-04, traffic POP-02.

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
- Person check: the architect's approval for the `engine/layers.ron` rows (the crate at L3 and
  the peer edges to `euc_world` and `euc_weather`), a protected area.
- Person check: the choices above, chiefly densities as base × multiplier and weather by kind
  only.

### POP-02 Traffic

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | POP-01, NAV-06, VEH-09 | todo |

**Scope.** 150 vehicles with IDM car following, MOBIL lane changes, signals and parking, within 1 ms.

**Spec.** Task slicing step 2.

### POP-03 Virtual store and coarse simulation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-01, NAV-06 | review |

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
- Person check: the architect's approval for the `engine/layers.ron` peer edge
  `("euc_population", "euc_nav")`, a protected area.
- Person check: the choices above, chiefly routes cached by tile pair with agents snapping to
  their ends, far agents moving on a straight line between checks, and the direct-trip speeds.
- Not built: per-lane congestion aggregates from virtual traffic (POP-02), schedules, places and
  home/work (POP-08), notable-agent memory (POP-08), the 64-byte SoA record (POP-09; a record is
  about 180 bytes with its indexes now), re-routing a near trip that started direct, and a plugin that runs the
  sim and reads `pop.virtual_hz_near`, `pop.virtual_hz_far` and
  `pop.tier_distances_m.virtual_near` (POP-04).
- The eucalyptus MCP server did not connect in this container, so the board was not updated.
  cargo-deny and Miri are not installed there; the gate ran with `--allow-missing deny`.

**Spec.** Task slicing step 3.

### POP-04 Spawning, tiers and hysteresis

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-03 | todo |

**Scope.** Promote and demote between virtual and live tiers without popping. Gate: integration test.

**Spec.** Task slicing step 4.

### POP-05 Agent surface and heatmaps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-04 | todo |

**Scope.** `population.*` tools and density heatmaps.

**Spec.** Task slicing step 9.

### POP-06 Pedestrians

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | POP-04, BEH-14, NAV-09 | todo |

**Scope.** 1,000 pedestrians at P5 caps wired to behaviour LOD. Gate: P5 soak.

**Spec.** Task slicing step 5.

### POP-07 Dispatcher and wanted hooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-06 | todo |

**Scope.** Police and service dispatch, hooks a game's wanted system calls. Gate: the drill.

**Spec.** Task slicing step 6.

### POP-08 Schedules, persistence and overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-06, WPART-13 | todo |

**Scope.** Daily schedules, saved state, designer overrides. Gate: save round trip.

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
| P4 | M | POP-01, WPART-06, NAV-06 | review |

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

## Module rules for implementers

1. Population is deterministic from seed and clock.
2. Spawns never pop in view.
3. The CPU budget stays fixed as counts grow.
