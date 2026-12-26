# Population build spec (`euc_population`)

| | |
|---|---|
| Module spec | [game-ai/population.md](../../modules/game-ai/population.md) |
| Crates | `euc_population` (L3) |
| Level now | profiles, districts and density (POP-01, review); virtual store (POP-03, done); tiers (POP-04, done); agent surface (POP-05, done) |
| Next level | v1 traffic (P4), v2 pedestrians (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

`euc_population` holds the data model (POP-01, review): profiles, district rules and tables, the
district map over world partition's leaf cells, spawn-tile capacity and the density field.
Cooked district and capacity payloads stream with world
partition's cells (POP-10, done): `"district"` and `"spawn_capacity"` payload kinds fill the
`DistrictMap` and `CapacityMap`. The virtual store and its coarse simulation are POP-03
(review): records for every member without an entity, stepped at 1 Hz near a source and
0.1 Hz beyond, routed on the lane graph. Tiers are POP-04 (done): virtual agents come
alive near a source out of view and go back when it leaves, with a 20 % band and a 2 s
dwell, through `PopulationPlugin`. New agents to meet the density field are POP-11. View cones and `pop_spawn` are on `det` (POP-12, done). The `pop_*` agent surface is POP-05 (done): a generated city in a
headless session, density per tile and heatmaps. The other
WPs are outlines. Settings: 18 keys, 9 live.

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
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch27-ruling-B.md A2. The architect's approval for the `engine/layers.ron` rows (the crate at L3 and
  the peer edges to `euc_world` and `euc_weather`), a protected area.
- Person check (delegated, Decision Maker, 2026-11-28): accepted, reviews/done-sweep/batch27-ruling-B.md P-POP-01b. The choices above, chiefly densities as base × multiplier and weather by kind
  only.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #586 retro-reviewed and clear (`reviews/done-sweep/retro-POP-01.md`), its `engine/layers.ron` rows approved (A2) and its choices accepted (P-POP-01b); carry: the budget table to POP-02; record `reviews/done-sweep/POP-01.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### POP-02 Traffic

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | POP-01, NAV-06, VEH-09 | todo |

**Scope.** 150 vehicles with IDM car following, MOBIL lane changes, signals and parking, within 1 ms.

**Budgets.** Its benches need the population budget table (the "P5 target" and "P7 target" columns) in a form `budgets-sync` reads, or the sync taught two target columns (`reviews/done-sweep/batch27-ruling-B.md`, POP-01; `reviews/done-sweep/retro-POP-01.md` N1).

**Spec.** Task slicing step 2.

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
- Not built: per-lane congestion aggregates from virtual traffic (POP-02), schedules, places and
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

**Scope.** 1,000 pedestrians at P5 caps wired to behaviour LOD. Gate: P5 soak.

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
sketch names them; narrative's scene overrides bind to them in NARR-22.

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
| P4 | M | POP-04, POP-02 | todo |

**Scope.** Split from POP-04. Compare the density field's target with the agents per spawn tile
and fill deficits with new agents at spawn points (lane slots for vehicles, sidewalk nodes for
pedestrians once POP-06 has them) out of view and past `pop.min_spawn_dist_m` (ahead of fast
sources by their look-ahead), and retire surpluses out of view; `pop.density_scale` and the
`pop.density_error` metric. Gate: density error within the P5 row on a scripted drive.

**Spec.** What to build items 4 and 5; "Density and spawning".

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

## Module rules for implementers

1. Population is deterministic from seed and clock.
2. Spawns never pop in view.
3. The CPU budget stays fixed as counts grow.
