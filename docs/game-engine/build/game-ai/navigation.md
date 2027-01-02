# Navigation build spec (`euc_nav`)

| | |
|---|---|
| Module spec | [game-ai/navigation.md](../../modules/game-ai/navigation.md) |
| Crates | `euc_nav` (runtime), `euc_nav_build` (generator), `euc_nav_world` (world partition adapter) |
| Level now | v1 in Rust (no Recast wrapper), further along than the module spec's status says |
| Next level | determinism fix (M0), status, geometry sources and settings (M1), links and dynamic obstacles for the slice's bots (P3a), lane graphs (P4), v2 (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `euc_nav` (5,557 lines, 13 tests): tiles with BV-trees, `NavMesh` queries (`nearest_poly`,
  `find_path` with funnel, `raycast`, `random_point`, `may_reach`, `area_at`), `PathRequests` with
  priorities and budgets, `Crowd` with ORCA and LOD, links, debug lines, `.mnav` format.
- Grid paths (NAV-14, done): `grid.rs` has `find_grid_path`, A* over 2D cells with costs from a
  closure and an expansion budget, and `smooth_grid_path` over the caller's sight test.
- `euc_nav_build` (3,469 lines, 12 tests): rasterise, regions, contours, poly mesh, detail mesh,
  auto links, `TileCache` with obstacles, test maps.
- The module spec's status still says the crate split, regions, contours, detail mesh, BV-tree,
  links, raycasts, sliced queries and crowds are not built. They are (BUILD-03 refreshes it).
- Determinism hazards (RFC-002): `HashMap`/`HashSet` in `crowd.rs`, `mesh.rs`, `path.rs`,
  `query.rs` and `euc_nav_build/src/polymesh.rs`; `Instant::now` in `requests.rs` for the time budget.
- Geometry sources: `NavGeometrySource`, `NavInput::gather` and `PhysicsSource` over physics
  colliders, behind the default `physics` feature (NAV-02, done).
  `HeightGrid` is a source over a plain grid of heights with an area per quad, which terrain's
  nav export fills (TERR-11, done).
- Settings and agent surface (NAV-03, done): `NavSettings::from_values` reads the build, query and
  crowd keys, `Crowd::assign_lods` sets each agent's LOD from `nav.crowd_lod_distances` and runs
  reduced and separation-only avoidance at a lower cadence, and `euc_engine_mcp` has `nav_bake`,
  `nav_find_path`, `nav_dump_tiles` and `nav_validate` over a session's physics colliders.
- Links (NAV-04, done): auto mantles beside drops and jumps (`links.rs`), ladders from
  `NavLadder`s and tagged colliders (`ladders.rs`), gated doors, and per-kind `LinkCosts` from the
  agent profile that the search and the crowd's link timing read; tests in
  `euc_nav_build/tests/links.rs`.
- Dynamic obstacles and area marking (NAV-05, done): `move_obstacle`, `add_area`, budgeted
  `TileCache::rebuild` on jobs with whole-batch swaps, `PathCorridor::repair` and in-place crowd
  repair; tests in `euc_nav_build/tests/dynamic.rs`.
- Bounded path cost (NAV-12, done): `PathCostQuery` with node and cost limits, an exact
  expansion count and reused buffers, for behaviour's position queries.
- Streamed tiles (NAV-07, done): `euc_nav_world` has the `"nav"` cell payload kind, which puts
  a cell's cooked tiles into the world's `StreamedNavMesh` as the cell activates, stitched to
  the neighbouring cells' tiles, with data layers overriding tiles by priority;
  `NavMesh::swap_tiles` and `bake_block` serve it. Tests in `euc_nav_world/tests/streaming.rs`.
- Lane graphs (NAV-06, review): `lane.rs`, `lane_follow.rs` and `lane_format.rs` in `euc_nav`
  (`LaneGraph` from per-cell `.mlane` chunks, routes, the pure-pursuit follower) and `lanes.rs`
  in `euc_nav_build` (`cook_lane_chunks`). Tests in `euc_nav_build/tests/lanes.rs`.
- Streamed lanes (NAV-16, done): `euc_nav_world`'s `"lane"` payload kind (`LaneChunkKind`,
  `StreamedLaneGraph`, `LaneCellLayout`) and the per-cell cook `cook_lane_cell`. Tests in
  `euc_nav_world/tests/lanes.rs`.
- Flow fields and the crowd on jobs (NAV-24, review): `flow.rs` in `euc_nav` (`FlowField`), and
  `crowd.rs` groups agents by goal, follows fields and steps on a `JobSystem`
  (`Crowd::update_with`). Tests in `euc_nav_build/tests/flow.rs` and `euc_nav/tests/flow_alloc.rs`.
- Hierarchical paths (NAV-08, review): `hierarchy.rs` in `euc_nav` (`NavHierarchy` with level-1
  and level-2 cluster graphs over the loaded tiles, `sync` after mesh changes,
  `HierarchicalQuery` with windowed refinement). Tests in `euc_nav_build/tests/hierarchy.rs`.
- Climbs (NAV-25, review): the auto link pass's climbs (`links.rs`), `travel.rs` in `euc_nav` (legs
  and falls), `Crowd::set_climb_speed` and `knock_off_link`. Tests in `euc_nav_build/tests/climb.rs`.
- Flying agents (NAV-26, review): `flight.rs`, `flight_path.rs`, `flight_crowd.rs` and `orca3.rs` in
  `euc_nav`, `bake_flight` in `euc_nav_build`. Tests in `euc_nav_build/tests/flight.rs` and
  `euc_nav/tests/flight_alloc.rs`.
- Lane routes in a large town (NAV-27, review): `lane_route.rs` in `euc_nav` (`LanePlanner`, which keeps its lists and
  can search in parts), and `nearest_lane` by chunks. Tests in `euc_nav_build/tests/lane_routes.rs` and
  `euc_nav/tests/lane_alloc.rs`.
- **Missing:** level-2 summaries of unloaded cells (NAV-21), hierarchical paths in
  `PathRequests` (NAV-22), an incremental mesh refresh (NAV-23), sidewalk graphs,
  streamed flight volumes, water, a renderer path for the debug draws. Settings: 34 keys, 26
  live (the debug draws are not).

## Work packages

### NAV-01 Deterministic containers and budgets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | S | — | done |

**Goal.** Navigation gives the same paths, crowd steps and bakes on every run and machine, so bots
in a deterministic replay do the same thing.

**Read first.** The files listed above; README rule 7 (determinism in simulation).

**Change.** Where a hash container is iterated, or its iteration order can reach output, use
`BTreeMap`/`BTreeSet` or a sorted `Vec`. Pure lookups may keep a hash map with a fixed hasher (no
`RandomState`). `PathRequests` budgets count expansions in deterministic mode; the wall-clock time
budget stays only behind `PathBudget::time_budget`, which deterministic mode refuses.

**Tests.** `bake_is_identical_twice` (bytes of `.mnav`), `crowd_step_hash_stable` (two runs),
`time_budget_refused_in_deterministic_mode`.

**Done when.** `cargo test -p euc_nav -p euc_nav_build`; neither crate uses a default-hasher
`HashMap` or `HashSet` or reads the clock outside `time_budget` (BUILD-04, which lands next, then
checks this by lint); `cargo run -p xtask -- ci`.

**Review.** No behaviour change other than order; path costs identical on the test maps.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-b.md` B5; record `reviews/done-sweep/NAV-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### NAV-02 Geometry sources for the builder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** A `NavGeometrySource` trait lets physics colliders, cooked meshes and (later) terrain tiles
feed `NavInput` without the builder knowing their types, so a level's nav bakes from what it collides
with.

**API.** `pub trait NavGeometrySource { fn triangles(&self, bounds: Aabb, out: &mut NavGeometry); fn areas(&self, bounds: Aabb, out: &mut Vec<AreaVolume>); }`
plus an implementation over `euc_physics::SceneQuery` colliders in a small adapter (feature or a
function in the game layer, whichever keeps layers clean).

**Tests.** `physics_source_bakes_same_as_triangles` on a test map.

**Done when.** `cargo test -p euc_nav_build`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** `euc_nav_build` does not depend on physics unless the layer map allows it.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-b.md` B14; record `reviews/done-sweep/NAV-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### NAV-03 Settings and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | NAV-01 | done |

**Goal.** The `nav.*` keys the code already has fields for (`orca_max_neighbours`, budgets, crowd
LOD) are read and live, and `nav.*` tools query paths, dump tiles and validate a bake
(`nav.validate`).

**Tests.** Settings tests; contract tests.

**Done when.** `cargo test -p euc_nav -p euc_engine_mcp`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Keys for unbuilt features stay without `live`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-b.md` B9; record `reviews/done-sweep/NAV-03.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### NAV-04 Mantles, ladders and doors

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NAV-02 | done |

**Goal.** Auto-generated and authored links for mantles, drops and ladders, door and gate states that
open and close links, and traversal events that gameplay animates, so bots use the slice's level
like players.

**Tests.** `bot_path_uses_ladder` on a test map; `closed_gate_blocks_path`; traversal events in order.

**Done when.** `cargo test -p euc_nav -p euc_nav_build`; `cargo run -p xtask -- ci`.

**Review.** Link costs come from the agent profile, not constants.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-a.md` A10; record `reviews/done-sweep/NAV-04.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### NAV-05 Dynamic obstacles and area marking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NAV-02 | done |

**Goal.** Moving crates, vehicles parked mid-level and closed shutters carve the tile cache at run
time with batched dirty regions and atomic tile swaps, and paths in flight repair their corridors.

**Tests.** `obstacle_carves_and_restores`, `corridor_repairs_after_swap`; rebuild budget row.

**Done when.** `cargo test -p euc_nav -p euc_nav_build`; `cargo run -p xtask -- ci`.

**Review.** Rebuilds run on jobs; queries never see a half-built tile.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-a.md` A11, with the navigation module spec's rebuild-budget lines corrected; record `reviews/done-sweep/NAV-05.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### NAV-06 Lane graphs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-07 | done |

**Goal.** Vehicles have a road network to plan on and follow. Terrain's cooked road data (one
`RoadCellData` per cell: each lane's run through the cell and the junctions centred in it)
becomes a lane graph: directed lanes, lane changes between parallel lanes, connectors through
junctions with their own curves and signal slots, and runs joined across cell edges. A route
is A* over lanes on time, and a pure-pursuit helper turns a route and a position into a target
point and speed. The graph is made of per-cell chunks from the start, so streaming it is a thin
adapter (NAV-16). The traffic half of the old gate (P4 traffic with zero lane departures) needs
population's traffic (POP-13) and moves to NAV-17; this WP's gate is the lane golden and a
scripted follower that drives routes through junctions and lane changes with zero departures.

**Read first.** Module spec: What to build item 15, "Lane and sidewalk graphs", the Lanes part of
the API sketch, "Data formats and schemas" (`.mlane`), Integration points (terrain-foliage,
behaviour, population, vehicles), invariants 1, 5 and 7, NAV-D7. Terrain:
`euc_terrain/src/road.rs` (`SplineRoad`, `LaneDesc`, `LaneRecord`, `JunctionRecord`,
`RoadCellData`) and `euc_terrain_cook/src/road_mesh.rs` (`cook_road_data`: runs split at cell
edges share their cut `s` exactly; lanes stop at junction arms). TERR-11's
`euc_terrain_cook/tests/nav_export.rs` for how the two modules meet without a crate edge.

**Change.** `euc_nav`: `src/lane.rs` (new: ids, kinds, chunks, `LaneGraph`, routing),
`src/lane_follow.rs` (new: routes flattened to paths, pure pursuit), `src/lane_format.rs` (new:
`.mlane` bytes), `src/settings.rs` (`LaneSettings`), `src/lib.rs`. `euc_nav_build`:
`src/lanes.rs` (new: the cook from plain lane runs and junctions), `src/lib.rs`,
`tests/lanes.rs` and `tests/golden/lane_block.txt` (new). `euc_terrain_cook/tests/lane_export.rs`
(new, dev only, as TERR-11's test: cooked splines through the lane cook). The navigation
settings file. No new crate, dependency or layer edge.

**API.**

```rust
// euc_nav
pub struct LaneId(u32);                 // 20-bit slot, 12-bit generation: stale ids stop resolving
pub struct LaneKey { pub road: u32, pub lane: u8, pub reverse: bool } // a lane of a road spline, one way
pub struct LaneChunkKey(pub u64);       // the cell's bits; navigation does not read them
pub struct JunctionId(pub u32);
pub struct SignalSlotId { pub junction: JunctionId, pub arm: u8 }
pub enum SignalState { Off, Green, Amber, Red }
pub enum LaneKind { Car, Bus, Bike, Tram, Rail, Sidewalk, Parking }
pub struct LaneKindMask(pub u8);
pub struct LaneChunk { pub key, pub origin: WorldPos, pub lanes: Vec<ChunkLane>,
    pub connectors: Vec<ChunkConnector>, pub junctions: Vec<ChunkJunction> }
impl LaneChunk { pub fn encode(&self) -> Vec<u8>; pub fn decode(&[u8]) -> Result<Self, NavError>; }
pub struct LaneGraph { /* slots, chunks, entry index, successors, signal and congestion state */ }
impl LaneGraph {
    pub fn insert_chunk(&mut self, chunk: LaneChunk) -> Result<(), NavError>; // replaces one with its key
    pub fn remove_chunk(&mut self, key: LaneChunkKey) -> bool;
    pub fn lane(&self, id: LaneId) -> Option<&Lane>;
    pub fn nearest_lane(&self, pos: WorldPos, heading: Vec3, kinds: LaneKindMask) -> Option<(LaneId, f32)>;
    pub fn route(&self, from: (LaneId, f32), to: (LaneId, f32), cost: &LaneCost) -> Result<LaneRoute, NavError>;
    pub fn successors(&self, id: LaneId) -> &[LaneConnector];
    pub fn signal_slot(&self, junction: JunctionId, approach: LaneId) -> Option<SignalSlotId>;
    pub fn signal_state(&self, slot: SignalSlotId) -> SignalState;
    pub fn set_signal_state(&mut self, slot: SignalSlotId, state: SignalState);
    pub fn set_congestion(&mut self, id: LaneId, seconds: f32);
}
pub struct LaneCost { pub kinds, pub width_m, pub min_turn_radius_m, pub congestion_weight, pub signal_weight }
pub struct LaneRoute { pub steps: Vec<LaneRouteStep>, pub length_m: f64, pub eta_s: f32, /* path */ }
pub struct LaneFollower { /* progress along the route */ }
impl LaneFollower { pub fn target(&mut self, graph, route, pos, speed_mps) -> LaneFollowTarget; }
pub fn lane_follow_target(graph: &LaneGraph, route: &LaneRoute, pos: WorldPos, speed_mps: f32) -> LaneFollowTarget;
pub struct LaneFollowTarget { pub target: WorldPos, pub target_speed_mps: f32, pub lane: LaneId,
    pub along_m: f64, pub remaining_m: f64, pub cross_track_m: f32,
    pub next_signal: Option<(SignalSlotId, SignalState, f32)>, pub arrived: bool }
// NavError gains NoLaneRoute, StaleLane(LaneId) and BadLaneChunk(&'static str).

// euc_nav_build
pub struct LaneCellInput { pub chunk: LaneChunkKey, pub origin: WorldPos,
    pub runs: Vec<LaneRunInput>, pub junctions: Vec<JunctionInput> }
pub fn cook_lane_chunks(cells: &[LaneCellInput], settings: &LaneSettings) -> Result<Vec<LaneChunk>, NavError>;
```

**Steps.**
1. Lanes are directed. A run whose direction is `Both` becomes two lanes; a `Backward` run's
   points are reversed. Each lane keeps its road's `s` where it is entered and left, so a lane is
   named by `(LaneKey, entry s)` in every cell, and the graph joins a lane to the lane whose
   entry is its exit (within 5 cm) when both are loaded: no boundary stubs are cooked, and cells
   join in whichever order they arrive.
2. Junction connectors are cooked into the chunk of the junction's cell. An arm's incoming lanes
   are its road's lanes that leave at the arm's `s`, its outgoing lanes those entered there.
   Each incoming lane of one arm joins lanes of every other arm (U-turns only with
   `nav.lane_u_turns`), kind by kind: each kind joins its own kind, and buses and bikes join
   car lanes where the road ahead has none of theirs; sidewalks and parking lanes get no
   connectors (NAV-09). Straight on, lanes are matched left to right by rank; a turn of more
   than 30 degrees is made from the lanes on its own side (leftmost to leftmost, rightmost to
   rightmost), so turning lanes never cross, whichever side traffic keeps to. A connector is a
   cubic Bezier sampled every `nav.lane_connector_step_m`, and records its tightest radius.
   Every arm with an incoming lane gets a signal slot; its state is `Off` until population
   writes it.
3. Parallel lanes of one run going the same way, side by side (lateral gap within 0.5 m of the
   half widths), may change into each other: an edge that costs the blend
   (`nav.lane_change_length_m`) plus `nav.lane_change_penalty_s`. One change per lane run.
4. A route is A* over (lane, entered by a change) on time: length over speed limit, plus
   `nav.lane_junction_penalty_s` per junction, `signal_weight` seconds where the approach is red
   now, and `congestion_weight` × the lane's congestion. The heuristic is distance over the
   fastest loaded lane, so it never overestimates. Lanes outside `kinds` or narrower than the
   footprint, and connectors tighter than `min_turn_radius_m`, are skipped. Ties break by slot.
5. A route is flattened into one path of `WorldPos` points (lanes, connector curves, lane-change
   blends) with distance and speed limit. The follower projects the position onto it in a window
   after its last progress, looks ahead `max(nav.lane_lookahead_s × speed, nav.lane_lookahead_min_m)`
   and gives that point, the lowest speed limit before it, slowed to stop at the route's end at
   `nav.lane_stop_decel_mps2`, and the next signal on the route. Signal policy stays the driver's.
6. Lanes are stored in slots reused after their chunk goes, so memory follows the loaded chunks.
   Chunks keep cell-local `f32`; everything public is `WorldPos`.
7. `.mlane`: magic `MLNE`, version 1, chunk key, origin, then lanes, connectors and junctions;
   decode refuses anything that is not exactly one valid chunk, without panicking.

**Tests.** `euc_nav_build/tests/lanes.rs` on a generated two-cell city block (a four-way junction
of a four-lane avenue with a bus lane and a sidewalk and a two-lane street, and a T junction):
`the_block_matches_its_golden` (the gate: every chunk's lanes, neighbours, connectors, radii and
signals as text; `EUC_BLESS=1` rewrites it), `the_block_is_wired_as_drawn`,
`the_cook_is_identical_for_any_input_order`, `chunks_round_trip_through_mlane`,
`bad_input_is_refused_with_its_cell`, `a_route_turns_through_the_junction_and_changes_lane_to_do_it`,
`routes_respect_kinds_width_and_turn_radius`, `a_red_signal_or_congestion_reroutes_or_costs`,
`cells_join_in_any_order_and_part_cleanly` (also: 50 trips in and out keep the slots to the
loaded lanes), `stale_lane_ids_stop_resolving`, `nearest_lane_finds_the_lane_going_your_way`,
`the_follower_drives_every_route_with_zero_lane_departures` (a kinematic bicycle on pure
pursuit over every route from a lane nothing leads into to a lane that leads nowhere: never
further from the path than half its lane, and arrives). Unit tests in `euc_nav`:
`a_chunk_round_trips_through_its_bytes`, `decode_refuses_damaged_chunks`,
`the_follower_keeps_to_its_own_leg_of_a_hairpin`,
`the_advised_speed_slows_for_the_bend_and_stops_at_the_end`,
`lane_settings_read_their_keys_and_keep_defaults_out_of_range`. `euc_terrain_cook/tests/lane_export.rs`:
terrain splines crossing over a cell edge cook into a graph that routes through the junction
and across the edge, cells inserted far one first.

**Settings.** `nav.lane_lookahead_s` (0.8), `nav.lane_lookahead_min_m` (4),
`nav.lane_junction_penalty_s` (2), `nav.lane_change_length_m` (20), `nav.lane_change_penalty_s`
(1), `nav.lane_stop_decel_mps2` (3), `nav.lane_lateral_accel_mps2` (3),
`nav.lane_connector_step_m` (1), `nav.lane_u_turns` (false), all read by
`LaneSettings::from_values` and live.

**Done when.** `cargo test -p euc_nav -p euc_nav_build -p euc_terrain_cook`;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- ci`.

**Review.** `euc_nav` gains no dependency and stays free of the world crates; terrain and
navigation still have no crate edge. Cook output does not depend on input order. Routes never
use a lane or connector the cost excludes. No hash-order iteration.

**Spec.** Task slicing step 9.

**Built (review).** As above. Provisional on: TERR-07 (review; the lane cook reads the shape of
its `RoadCellData`, and the meeting test cooks real terrain splines). Choices made here, for a
person to confirm:
- **Split the gate.** "P4 traffic with zero lane departures" needs POP-02's traffic, which is not
  built; it is NAV-17. Here the follower is driven by a scripted kinematic bicycle over every
  route of the test block (38 routes, worst 0.41 m from the path, half a lane is 1.75 m).
- **Streaming is NAV-16, not this WP.** The graph is per-cell chunks joined by key from the start
  (`insert_chunk`, `remove_chunk`, slots reused), so the payload kind is a thin adapter beside
  `"nav"`. It is left out because the world's lane cook has to read neighbouring cells (a
  junction's curves join lanes in the cells around it), which wants a cook step design of its
  own, and because what a data layer's lane chunk means (road closures) is a decision for that
  WP. `euc_nav_world` is untouched.
- **Terrain stays a stranger.** The cook takes plain `LaneCellInput`s in the shape of terrain's
  records and the world's cook copies them in, as TERR-11 did for heights; the copy lives in
  `euc_terrain_cook/tests/lane_export.rs`, a dev-only test like TERR-11's. No crate edge.
- **No stubs.** A lane is named by key and entry `s`; ends within 5 cm along their road join.
  Terrain cuts neighbouring runs at the same `s`, so nothing about the cell edge is cooked.
- **Lane changes as edges, one per run.** A change starts where the lane is entered and blends
  over `nav.lane_change_length_m`; a lane entered by a change may not change again in the same
  run. The search state is (lane, changed), not the exact offset, so a route is the fastest on
  lanes, not to the centimetre.
- **Turn lanes from geometry.** Terrain records no turn arrows, so turns come from the lanes on
  their own side and straight on is matched by rank; a project with marked turn lanes will
  want them in terrain's lane data first.
- **The follower advises, the driver decides.** The target speed slows for curves
  (`nav.lane_lateral_accel_mps2`, a new setting) and the route's end; signals are reported with
  their distance, never obeyed here.
- `LaneCost` has no `length_m`: nothing in routing reads a vehicle's length yet. `eta_s` is
  time at the speed limits; `cost_s` is the search's cost with every term.

Still open:
- Parking spots are worked out from `Parking` lanes by population (POP-17); the graph carries no list of them.
- Not built: cross-cell lane changes, `nav.lane_route`, the lane debug
  draw, the `LaneGraphProcessor` cook step, and the "lane graph quality" rules in `nav.validate`. NAV-27 made `nearest_lane` pass over whole chunks,
  and `LanePlanner`, which allocates only the route.
- Person check (delegated, Decision Maker, 2026-11-28): approved as the faithful record of the cook today, reviews/done-sweep/batch27-ruling-B.md P-NAV-06a; NAV-19 re-blesses it. Approve the lane golden `euc_nav_build/tests/golden/lane_block.txt` (the block's
  lanes, neighbours, junction curves and signal slots).
- Person check (delegated, Decision Maker, 2026-11-28): accepted until terrain carries turn arrows, with the fallback-lane exception filed as NAV-19, reviews/done-sweep/batch27-ruling-B.md P-NAV-06b. The turn-lane rule (turns from the lanes on their own side, straight on by rank)
  and the one-change-per-run limit are acceptable until terrain carries turn arrows.
- The eucalyptus MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #587 retro-reviewed (`reviews/done-sweep/retro-NAV-06.md`; S1 filed as NAV-19); the lane golden approved and the turn rule accepted (P-NAV-06a, P-NAV-06b); record `reviews/done-sweep/NAV-06.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### NAV-07 Terrain and world partition tiles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NAV-02, WPART-06, TERR-11, WPART-10 | done |

**Goal.** Nav tiles stream with the world. A cell's tiles are cooked as one `"nav"` payload,
world partition loads it with the cell, and the tiles go into the world's navmesh when the cell
activates and leave when it goes, stitched to the tiles of every neighbouring cell that is
there. A path crosses a cell edge as it crosses any tile edge. A data layer can carry its own
tiles for a cell, which stand in for the base tiles while the layer is on.

**Read first.** Module spec: "Tiles and coordinates", item 4 (`NavMesh` runtime container) and
item 19 (streaming integration) of "What to build", "Data formats" (`.mnav`), the
world-partition row of Integration points. World partition's module spec: "Payload registry"
and the activation pipeline. `CellPayloadKind` and `Activation` in `euc_world/src/activate.rs`;
terrain's kinds in `euc_terrain/src/payload.rs` (the model) and their test rig in
`euc_terrain_cook/tests/payloads.rs`; the layer rig in `euc_world/tests/layers.rs`;
`NavMesh::add_tile`, `stitch` and `refresh` in `euc_nav/src/mesh.rs`; `bake_level` and
`tile_place` in `euc_nav_build/src/lib.rs`; `HeightGrid` (TERR-11).

**Change.**
- New crate `euc_nav_world` (`engine/crates/game-ai/euc_nav_world`, layer 3, shared, peers
  `euc_nav` and `euc_world`): `src/layout.rs` (cells to tile keys), `src/payload.rs` (the
  `MNVC` cell payload), `src/kind.rs` (the `"nav"` kind and the `StreamedNavMesh` resource),
  `tests/streaming.rs`. Rows in `engine/Cargo.toml` and `engine/layers.ron`.
- `euc_nav`: `NavMesh::swap_tiles` (a batch of removals and additions with one refresh);
  `encode_tiles` and `decode_tiles` (the `.mnav` tile list without a mesh).
- `euc_nav_build`: `bake_block`, which bakes a rectangle of tiles measured from the block's own
  corner and keys them from a base.
- Module spec: Crate(s), Implementation status. `progress.md`.

**API.**

```rust
// euc_nav
impl NavMesh {
    /// Removes the tiles at `remove` and adds `add` in one step, with one refresh. Nothing
    /// changes if a key in `remove` is not loaded, or a tile in `add` has a key that is
    /// loaded and not in `remove`, or two tiles in `add` share a key.
    pub fn swap_tiles(&mut self, remove: &[NavTileKey], add: Vec<Arc<NavTile>>)
        -> Result<Vec<Arc<NavTile>>, NavError>;
}
/// `.mnav` bytes of `tiles`, in the order given.
pub fn encode_tiles(tiles: &[&NavTile]) -> Vec<u8>;
pub fn decode_tiles(bytes: &[u8]) -> Result<Vec<NavTile>, NavError>;

// euc_nav_build
/// Bakes the `tiles.0` by `tiles.1` tiles of a block whose minimum corner is `origin`; the
/// input is in metres from that corner. The tile at `(i, j)` of the block has the key
/// `(key_base.0 + i, key_base.1 + j)`. Tiles with nothing walkable are left out.
pub fn bake_block(input: &NavInput, origin: WorldPos, key_base: (i32, i32), tiles: (u32, u32),
    profile: &AgentProfile, config: &NavBuildConfig) -> Result<Vec<NavTile>, NavError>;

// euc_nav_world
pub const NAV_KIND: &str = "nav";
pub const NAV_CELL_MAGIC: [u8; 4] = *b"MNVC";
pub const NAV_CELL_VERSION: u16 = 1;

/// How a world's leaf cells divide into nav tiles.
pub struct NavCellLayout { /* grid, tiles per cell */ }
impl NavCellLayout {
    /// The leaf size must be a whole number of tiles, from 1 to 64.
    pub fn new(grid: GridDesc, tile_size_m: f32) -> Result<NavCellLayout, NavError>;
    pub fn grid(&self) -> &GridDesc;
    pub fn tile_size_m(&self) -> f32;
    pub fn tiles_per_cell(&self) -> u32;
    /// The cell's minimum corner at height 0: the origin its tiles are baked from.
    pub fn cell_origin(&self, cell: CellId) -> WorldPos;
    /// The key of the cell's first tile; the rest follow along X and Z.
    pub fn key_base(&self, cell: CellId) -> (i32, i32);
    pub fn cell_of(&self, key: NavTileKey) -> Option<CellId>;
    /// What to gather for a cell's bake, in metres from `cell_origin`: the cell and
    /// `border_m` beyond it on the ground plane, every height.
    pub fn bake_bounds(&self, border_m: f32) -> Aabb;
}

/// One cell's cooked nav tiles, every layer of agents together.
pub struct NavCellData { pub cell: CellId, pub tiles: Vec<NavTile> }
impl NavCellData {
    pub fn encode(&self) -> Vec<u8>;
    pub fn decode(bytes: &[u8]) -> Result<NavCellData, NavError>;
    /// Every tile is a tile of `cell` on `layout`: its key, size and origin fit, no key twice.
    pub fn check(&self, layout: &NavCellLayout) -> Result<(), NavError>;
}

/// The world's navmesh while it streams, and which tiles each active cell put in it.
pub struct StreamedNavMesh { /* … */ }
impl Resource for StreamedNavMesh {}
impl StreamedNavMesh {
    pub fn mesh(&self) -> &NavMesh;
    pub fn mesh_mut(&mut self) -> &mut NavMesh;
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_;
    pub fn cell_tiles(&self, cell: CellId) -> Vec<NavTileKey>;
}

pub struct NavTileKind { /* … */ }
impl NavTileKind {
    pub fn new(layout: NavCellLayout) -> NavTileKind;
    /// Where two data layers carry the same tile, the greater priority wins, then the
    /// greater id; any layer wins over base tiles. Unset layers have priority 0.
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16);
    pub fn staged_cells(&self) -> usize;
}
impl CellPayloadKind for NavTileKind { /* … */ }
pub fn register_payload_kind(activation: &mut Activation, layout: NavCellLayout)
    -> Result<(), WorldError>;
```

**Steps.**
1. `swap_tiles` in `euc_nav`: check everything first, then remove, add, stitch each added tile
   to the loaded tiles beside it, and refresh once. `add_tile` and `remove_tile` become the
   one-tile cases. A streamed cell is 16 tiles or more, and `refresh` walks the whole mesh.
2. `bake_block`. **A cell is baked from its own corner**, not from the world's: bake input is
   `f32` metres, and a world can be 131 km wide. Keys are global all the same (`key_base` is
   the cell's coordinates times the tiles per cell), so `NavMesh` stitches tiles of different
   cells exactly as it stitches tiles of one bake; their origins are exact in `f64`.
3. The decision this WP makes: **a crate of its own.** `euc_nav` must stay free of the world
   crates, because 2D games use its grid paths and link no 3D world (P3c's gate). The kind
   needs `euc_world` and `euc_ecs`, so it lives in `euc_nav_world`, as audio's world adapter
   lives in `euc_audio_world`. The crate does not depend on the bake: a world's cook calls
   `NavInput::gather` with `bake_bounds`, `bake_block` with `cell_origin` and `key_base`, and
   `NavCellData::encode`.
4. The payload is `MNVC`, a version, the cell's bits and then `.mnav` tile bytes: one tile
   format, read by one reader. `on_loaded` decodes and checks it against the layout, so a
   tile that would land in another cell's keys fails its own cell.
5. The kind keeps, per cell, the tile sets it has loaded (base and one per data layer) and
   which are active. The tiles a cell should have in the mesh are, per key, the tile of the
   active set that wins. Every callback works out that map, compares it with what the cell
   has in the mesh and swaps the difference in one `swap_tiles`. A layer therefore replaces
   only the tiles it carries, and switching it off puts the base tiles back.
6. Leaf cells of slab 0 only. Servers load the kind.

**Tests.**
- `euc_nav` `tests.rs`: `swap_tiles_is_one_step` (the result equals adding and removing one at
  a time; the version moves once; a bad batch changes nothing), `tile_bytes_round_trip`.
- `euc_nav_build` `tests/bake.rs`: `bake_block_is_bake_level_with_a_key_base`.
- `euc_nav_world` unit tests: `cells_map_to_tile_keys_and_back`, `layouts_need_whole_tiles`,
  `the_payload_round_trips`, `cut_and_damaged_payloads_are_refused_without_panicking`,
  `tiles_outside_their_cell_are_refused`.
- `euc_nav_world` `tests/streaming.rs`, on world partition's scripted IO:
  `tiles_arrive_with_their_cell_and_leave_with_it`, `a_path_crosses_a_cell_edge` (a path from
  one cell into the next is found once both are active, costs within 2% of the straight
  line, is unreachable while only one is active, and again after the far cell goes; handles
  into the departed cell stop resolving), `a_layer_swaps_in_its_tiles_and_gives_the_base_back`,
  `the_higher_priority_layer_wins`, `a_bad_payload_fails_its_cell_and_leaves_nothing`,
  `a_server_loads_nav`, `cooking_a_cell_twice_gives_the_same_bytes`.

**Settings.** None. The layout takes `nav.tile_size_m` (live since NAV-03) from the caller.

**Done when.** `cargo test -p euc_nav -p euc_nav_build -p euc_nav_world`;
`cargo run -p xtask -- check-deps`; `check-server`; `cargo run -p xtask -- ci`.

**Review.** `euc_nav` gained no dependency. `euc_world` names no nav type. The kind never
reads a file or blocks, and a failed `on_loaded` leaves nothing staged or in the mesh.
`NavCellData::decode` cannot panic or allocate far past the bytes given. No hash-ordered
container decides the order tiles enter the mesh.

**Built (review).** As above. It uses `HeightGrid` (TERR-11) in its tests and the data-layer
callbacks of WPART-10. Choices the module spec leaves open or that differ from its text, made here and for a
person to confirm:
- **A third crate, `euc_nav_world`.** The spec names two crates and says `euc_nav` implements
  `CellPayloadKind`. `euc_nav` cannot depend on `euc_world`: the 2D starter's gate is a
  dependency tree free of the world crates, and it uses `euc_nav`'s grid paths. A cargo feature
  would have hidden the edge from the layer check and unified on in workspace builds. The
  adapter crate follows `euc_audio_world`; lane chunks and hierarchy summaries can join it.
- **Tile keys stay `(x, z, layer)`, counted from the world's corner.** The spec sketches
  `NavTileKey { cell, x, y, layer }`. A global grid position says the same thing
  (`NavCellLayout::cell_of`), keeps `NavMesh`'s neighbour lookup and stitching unchanged, and
  keeps `euc_nav` free of `CellId`. A leaf cell must be a whole number of tiles (1 to 64), and
  the world at most 2^31 tiles a side.
- **Each cell is baked from its own corner** (`bake_block`), not from one world origin: bake
  input is `f32` metres. Both sides of a cell edge bake the same ground because each cell
  gathers a border beyond itself (`NavCellLayout::bake_bounds`); the cook must give a
  cell's bake its neighbours' geometry within that border.
- **The payload is one per cell for all agent layers**: `MNVC`, version 1, the cell's bits,
  then `.mnav` version 2 tile bytes. The spec packs tiles in the cell's `.mpak` region; that
  is world partition's and IO's business, and this is what the payload inside it holds.
- **Data layers override per tile.** A layer's payload carries only the tiles it changes;
  they replace the same keys while the layer is on, by layer priority then id, and base
  tiles return when it goes off. The kind is told priorities with `set_layer_priority`, as
  `Activation` is. A layer cannot take a tile away without carrying a tile for its key.
- **`StreamedNavMesh` is the world's navmesh resource.** Nothing else had made `NavMesh` a
  resource (sessions keep theirs beside the world), so this crate owns it for streamed
  worlds. `mesh_mut` is for the tile cache: a tile it rebuilt at a cell's key leaves with
  the cell.
- **Every change is one `swap_tiles`**, so links re-resolve and components recompute once a
  cell, not once a tile. That refresh still walks the whole loaded mesh; see below.
- **`decode_tiles` no longer reserves by the file's tile count**, which was only bounded by
  the bytes left.
- No settings: the layout takes `nav.tile_size_m` from the caller.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): the third crate euc_nav_world (required to keep euc_nav out of the 2D starter's world-free tree; the euc_audio_world pattern) and global (x, z, layer) tile keys counted from the world's corner (NavCellLayout::new caps keys at i32::MAX; tile_origin is exact in f64): met, reviews/done-sweep/batch13-ruling-b.md B1. The module spec's API sketch shows the built key when NAV-07 is marked.
- Person check (delegated, Decision Maker, 2026-11-21): MNVC version 1 (magic, u16 version, u64 cell bits, then .mnav version 2 tiles; header, version, trailing bytes, cell and layout checked before staging): met, reviews/done-sweep/batch13-ruling-b.md B1.
- **Cost of a cell arriving grows with the loaded mesh**: `NavMesh::refresh` re-resolves
  every link and recomputes components over every loaded polygon. One refresh a cell is
  fine for the tests' worlds; the budget row (tile stream-in ≤ 0.3 ms) needs an incremental
  refresh and a bench on a P4-sized mesh. That work, with the components rework and the
  `euc.nav.add_tile` span, is NAV-23 (filed by the NAV-08 ruling); no span is emitted and no
  baseline row was added here.
- **No nav cook processor**: nothing in the asset pipeline bakes a world's cells yet. The
  streaming test's `cook` is the recipe (gather, `bake_block`, `NavCellData::encode`).
- **No plugin registers the kind**; like terrain's kinds it waits for world partition's
  runtime wiring. Paths in flight are not told a cell left beyond `NavMesh::version` and
  stale handles; crowds repair corridors as after any tile swap (NAV-05).
- Slabs above 0, level-2 summaries of unloaded cells and nav's own load radius (the spec's
  `radius_scale`, which `CellPayloadKind` does not have) are not built.
- The board was not updated: the `eucalyptus` MCP server does not connect in the build
  container.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-b.md` B1, marked with TERR-11 with no further read as B1 rules (WPART-10 done in #546; `reviews/done-sweep/batch14-ruling-b.md` B3); record `reviews/done-sweep/NAV-07.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### NAV-08 Hierarchical pathfinding

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | NAV-07 | review |

**Goal.** Long paths plan on a cluster graph rather than over every polygon: level 1 (tile
clusters with portal nodes on tile borders) and level 2 (cells of tiles), both over the loaded
tiles, kept in step with tile adds, removals, swaps, link and gate changes, and refined to
polygons a window at a time. "Two-level" means these two cluster levels; level 0 is the mesh.

**Read first.** Navigation spec: Hierarchical pathfinding, Performance budgets
(`bench_path_long`), Testing (the optimality property), task slicing step 8; NAV-07 and NAV-05
above; `path.rs` (the cost model every abstract edge must match).

**Change.** `euc_nav`: `hierarchy.rs` (`NavHierarchy`, `HierarchyConfig`, `HierarchicalQuery`,
`HierarchicalPath`, `HierarchyNodeKey`, the sync and query stats, `flat_path_cost` and
`dijkstra_path_cost`); `Search` gains a region restriction and a Dijkstra mode (`pub(crate)`), so
intra-cluster costs and windowed refinement use path.rs's own relaxation; `NavSettings` reads the
two settings into `NavSettings::hierarchy`. No new crate, dependency or `layers.ron` edge.

**Tests.** `euc_nav_build/tests/hierarchy.rs`, on maps generated there: (a) optimality on four
maps, 256 pairs each forced to level 1 and to level 2, ≤ 1.10 of the plain search on 99% of
pairs and ≤ 1.25 on every pair, no fallbacks, and the plain search against Dijkstra's; (b) at
least 50 seeded mesh changes, each followed by a sync that equals a fresh build (dump with
costs, 64 identical paths), and an interior swap rebuilding at most 5 tiles and 3 cells; (c) the
long-path budget: plan expansions on 16 pairs at least 1.5 km apart ≤ 10% of the plain search's
(no pair over 25%) on a 64×16 map of 32 m tiles that makes paths detour (mean ≥ 1.10), and the
ignored release bench `bench_path_long` under 400 µs; (d) determinism, including tiles added in
another order.

**Settings.** `nav.hierarchy_level2_min_m` (512 m) and `nav.hierarchy_window_tiles` (4), live.

**Done when.** `cargo test -p euc_nav -p euc_nav_build`; `cargo run -p xtask -- ci`.

**Spec.** Task slicing step 8.

**Built.** As the Change says, ruled in `reviews/p5/nav08-ruling.md` (Decision Maker, delegated,
2026-12-18: scope, placement, graphs, query order, gate numbers and settings). Gate results in
release: optimality worst ratios 1.0125 (rooms), 1.0697 (field), 1.1717 (areas, 2 of 256 pairs
over 1.10) and 1.0636 (storeys), the same at both levels, no fallbacks; 60 incremental
operations, every sync equal to a fresh build; an interior swap rebuilt 5 tiles and 3 cells;
long paths: mean detour 2.2, plan expanded 2.3% of the plain search (worst pair 3.0%);
`bench_path_long` median 0.263 ms in the build container.

Still open:
- `bench_path_long` misses its 150 µs target (0.263 ms, under the 400 µs limit), and its
  baseline has no samples from the reference runner.
- The plain polygon search is not exactly optimal: on the gate's maps it is up to 2.5% dearer
  than Dijkstra's search over the same graph (a polygon's entry point depends on the route).
  Per the ruling path.rs is unchanged; the gate asserts the gap stays within 5%.
- The hierarchy's bytes (`heap_bytes`) are not charged to `World.Nav` (NAV-21).
- `PathRequests`, crowds and `nav_find_path` do not use the hierarchy yet (NAV-22).
- The board was not updated: the `eucalyptus` MCP server does not connect in the build
  container.

### NAV-09 Sidewalks and crowd LOD

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | NAV-08, PROC-13, PROC-28 | todo |

**Scope.** Sidewalk graphs from city layouts, SoA ORCA with LOD, a crowd step that does not
allocate. Gate: P5 city soak. Flow fields and the crowd on jobs moved to NAV-24.

**Spec.** Task slicing steps 9 and 10.

### NAV-10 Destruction rebuild

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NAV-05, DEST-08, NAV-29 | todo |

**Scope.** Rebuild tiles from destruction's `GeometryChanged`. Gate: the destruction integration test.

**Spec.** Task slicing step 7.

### NAV-11 v3: water, streamed flight and shard handoff

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | NAV-09, NAV-26 | todo |

**Scope.** Water nav, flight volumes streamed per cell, nav handoff between shards, learned
congestion costs. Flying agents themselves moved to NAV-26.

**Spec.** Task slicing step 11; Evolution path v3.

### NAV-12 Bounded path cost queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | NAV-05 | done |

**Goal.** A path cost query for many short questions, such as behaviour's position queries. It
stops at a node limit and a cost limit, reports how many nodes it expanded, and returns the cost or
"over the limit". `NavMesh::find_path` stays the unbounded search that `PathRequests` slices.

**Tests.** The cost matches `find_path` within the limits; it stops at each limit; the node count
is exact and deterministic; a warmed query allocates and frees nothing (`tests/cost_alloc.rs`, a
counting allocator).

**Done when.** `cargo test -p euc_nav`; `cargo run -p xtask -- ci`.

**Review.** No allocation per query beyond a reused scratch.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/mcp06-nav12-pr528-review.md` Y1 to Y16, which closes `reviews/done-sweep/batch9-ruling-a.md` A5, with A5's architect sign-off (delegated) for the `layers.ron` edge `("euc_behavior", "euc_nav")`; record `reviews/done-sweep/NAV-12.md`; merged in #528 (adc5c164), with its logs `ci-logs/mcp06-nav12-pr1-ci-0befb514.log`, `ci-logs/mcp06-nav12-pr1-dbg-0befb514.log`, `ci-logs/mcp06-nav12-pr1-targeted-cfd60ea1.log` and main's full ci at the merge, `ci-logs/done-sweep/main-ci-adc5c164.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### NAV-13 Move the `nav_*` agent surface into `euc_nav`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15, REFL-09 | done |

**Scope.** The `nav_*` tools live in `euc_engine_mcp/src/nav.rs` today. Move them into `euc_nav`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_engine_mcp --test nav`; `cargo run -p xtask -- ci`.

**Note (2026-10-24).** The surface lives in `euc_nav_build`, not `euc_nav`: `nav_bake` runs the
bake, and `euc_nav` never depends on its bake crate. `euc_nav_build`'s `tools` feature turns on
`physics` and reads settings through reflection's files reader (REFL-09). Review:
`/mnt/project-files/reviews/nav13-surface-home.md`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-b.md` B6, with the Done when line added; record `reviews/done-sweep/NAV-13.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### NAV-14 Grid paths

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | — | done |

**Goal.** A 2D game asks for a path across a grid of cells with per-cell costs and gets a
deterministic, bounded answer it can follow, smoothed by its own line-of-sight test, without a
navmesh.

**Read first.** The navigation spec's query section and module rules; `euc_nav/src/lib.rs` (the
determinism rules: no default-hasher maps, stable tie-breaks); NAV-12 (bounded path cost
queries); TILE-06's planned `CollisionWorld::path_cost` and `line_of_sight` (what a game will pass
in; NAV-14 does not depend on TILE-06). Background (optional, outside this repository): the
requesting game's notes; this WP is complete without them.

**Change.** New `euc_nav/src/grid.rs`, re-exported from `lib.rs`; the navigation spec's In scope
(Pathfinding: "grid A* over a cost callback, for 2D games") and What to build (one item), and its
Implementation status; `progress.md` navigation row. No new crate edges: costs and sight come in
as closures, so `euc_nav` does not depend on `euc_tilemap`.

**API.**

```rust
pub type GridCell = (i32, i32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridPathQuery {
    pub start: GridCell,
    pub goal: GridCell,
    /// Diagonal steps, never across a blocked corner.
    pub diagonal: bool,
    /// Cells expanded before the search gives up with the closest cell it reached.
    pub max_expansions: u32,
    /// The cheapest cost any cell has, so the heuristic stays admissible; 0 or less turns the
    /// heuristic off (Dijkstra). A cell cheaper than this keeps the result deterministic but maybe
    /// not shortest.
    pub min_cost: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GridPath {
    /// From start to goal, both included.
    Found(Vec<GridCell>),
    /// Out of expansions: from start to the expanded cell nearest the goal.
    Partial(Vec<GridCell>),
    /// The start is impassable, or nothing joins start and goal.
    Unreachable,
}

/// A* over cells: `cost(cell)` is the cost of entering it, `None` when it cannot be entered.
pub fn find_grid_path(query: &GridPathQuery, cost: impl Fn(GridCell) -> Option<f32>) -> GridPath;

/// Points to walk: the cell centres of `path` with every point dropped that `clear(a, b)` lets a
/// straight segment skip.
pub fn smooth_grid_path(
    path: &[GridCell],
    center: impl Fn(GridCell) -> Vec2,
    clear: impl Fn(Vec2, Vec2) -> bool,
) -> Vec<Vec2>;
```

**Steps.** Octile heuristic times `min_cost`; diagonal cost times the square root of two; a
binary heap ordered by f, then h, then insertion order for a stable result; visited cells in a
`BTreeMap`; the goal's own cost does not block a `Found` when the goal is passable. Smoothing
walks forward from each kept point to the furthest point it can see.

**Tests.** `straight_corridor_path`; `diagonals_do_not_cut_corners`; `costs_steer_around_slow_cells`;
`unreachable_goal`; `impassable_start_is_unreachable`; `budget_returns_partial_towards_goal`;
`results_repeat_exactly` (same query twice, same vector); `ties_break_the_same_way` (a symmetric
open field gives one fixed path); `smoothing_keeps_corners_and_drops_open_runs`. Generated grids
only.

**Settings.** None.

**Done when.** `cargo test -p euc_nav`; `cargo run -p xtask -- ci`.

**Review.** No hash containers; the heap's order is total; the search allocates once per query,
not per expansion step beyond the heap and map growth.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-a.md` A7; record `reviews/done-sweep/NAV-14.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### NAV-15 Streamed nav tiles: reclaim removed tiles' links; bound the detail check by the bytes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-07 | done |

**Goal.** A streamed world's `NavMesh` costs what its loaded tiles cost, whatever the session's
history: removing a tile frees its baked links' entries, so `links` and `refresh`'s work are
bounded by the loaded tiles' links and the runtime links; and checking a tile's detail meshes
costs time linear in its bytes. Off the P3b → P4 gate. Filed by the NAV-07 ruling
(`reviews/done-sweep/batch13-ruling-b.md` B1).

**Evidence.** In `euc_nav/src/mesh.rs`, `swap_tiles` marks a removed tile's links
`live = false` and `insert_tile` pushes every baked link again, so `links` never shrinks: a
cell that streams in and out N times leaves N copies, and `refresh` walks all of them on every
change. In `euc_nav/src/tile.rs`, `NavTile::from_parts` walks each polygon's detail triangle
range, and nothing stops ranges from overlapping, so a hostile or corrupt tile of P polygons
can name the same 65,535 triangles P times: P × 65,535 checks for a tile whose bytes hold
65,535 triangles.

**Read first.** Module spec: Streaming, the `.mnav` format, "Off-mesh links". NAV-07's Built
paragraph (`euc_nav_world`, `NavMesh::swap_tiles`). `euc_nav/src/mesh.rs` (`LinkEntry`,
`swap_tiles`, `insert_tile`, `add_link`, `remove_link`, `refresh`), `euc_nav/src/tile.rs`
(`DetailMesh`, `from_parts`), `euc_nav/src/format.rs` (the reader goes through `from_parts`),
`euc_nav_build/src/lib.rs` (the baker writes each polygon's triangles after the last's).
`LinkId` is held by corridors and crowds (`path.rs`, `crowd.rs`).

**Change.**
- `euc_nav/src/mesh.rs`: links in a map keyed by `LinkId`, with ids handed out in order and
  never reused; a removed tile's baked links and a removed runtime link leave the map;
  `link_count`.
- `euc_nav/src/tile.rs`: overlapping detail triangle ranges are refused before any triangle is
  read.
- Tests in `euc_nav` (unit and `tests/`), and in `euc_nav_world/tests/streaming.rs`.
- No format, setting, crate or dependency changes.

**API.**

```rust
impl NavMesh {
    /// Links registered now: the baked links of loaded tiles and the runtime links. What the
    /// mesh stores and what `refresh` walks.
    pub fn link_count(&self) -> usize;
}
```
`LinkId` keeps its meaning (ids are not reused) and its type; an id is no longer an index.

**Steps.**
1. `links: BTreeMap<LinkId, LinkEntry>` and the next id. `insert_tile` and `add_link` take the
   next ids; `swap_tiles` drops the entries a removed tile owns and `remove_link` drops its
   entry. `live` goes: an entry is live while it is in the map. `refresh`, `link`,
   `link_ends`, `links` and `link_passable` read the map, in id order as before.
2. Ids run out after 2^32 registrations in a session: `swap_tiles` and `add_link` refuse with
   `TooLarge` before changing anything, as `swap_tiles` refuses past 2^24 tiles.
3. `from_parts`: the non-empty triangle ranges, sorted by start, must not overlap
   (`Corrupt`), checked in O(P log P) before the per-polygon triangle check, which then reads
   each triangle at most once. Vertex ranges may still be shared: nothing walks them.

**Tests.**
- `streamed_cells_keep_links_bounded` (`euc_nav_world/tests/streaming.rs`): cells with baked
  links stream in and out 200 times; after each change `link_count` is the loaded tiles' links
  plus one runtime link, and a path across a link still works at the end.
- `link_ids_are_not_reused` (`euc_nav`): a tile's links leave with it, a runtime link removed
  frees its entry, and new links get new ids; a stale id answers `None` and `UnknownLink`.
- `overlapping_detail_ranges_are_refused` (`euc_nav`): a tile whose polygons share a triangle
  range is refused; adjacent and empty ranges are taken; a baked tile still loads.
- Every existing `euc_nav`, `euc_nav_build`, `euc_nav_world` and `euc_population` test passes.

**Settings.** None.

**Done when.** `cargo test -p euc_nav -p euc_nav_build -p euc_nav_world -p euc_population`;
`cargo run -p xtask -- ci`.

**Review.** No id is reused; storage and `refresh` follow the loaded tiles; the detail check
reads each triangle at most once; no format change.

**Spec.** [navigation.md](../../modules/game-ai/navigation.md) (streaming).

**Built (review).** As the Steps above. `streamed_cells_keep_links_bounded`: two cells of 16
tiles, each tile with one baked jump; the second cell streams in and out 40 times and
`link_count` is 32 with it and 16 without it every time, and the 16 links of the cell that
stayed still join their polygons. `removed_tiles_free_their_links_and_ids_are_not_reused`: a
tile with a baked link swapped out and in 200 times keeps one entry, gets a new, larger id each
time, and its old ids answer `None` and `UnknownLink`; a removed runtime link frees its entry.
`overlapping_detail_ranges_are_refused`: adjacent, reordered and empty ranges load; ranges that
share a triangle are refused (`Corrupt`, "share detail triangles").
- Provisional on: nothing (NAV-07 is done).
- **Reclaim, not reuse.** Corridors and crowds hold `LinkId`s across frames (`WaypointKind`,
  traversal events); reusing a freed id would let a stale one name another link. So entries
  leave a `BTreeMap` keyed by id and ids keep counting. Lookups become O(log n) on the links
  loaded now instead of O(1) on every link the session ever saw; `refresh` already walked them
  all, and now walks only the loaded ones. The id type stays `u32`: 2^32 registrations in one
  mesh is refused with `TooLarge` before anything changes, as `swap_tiles` refuses past 2^24
  tiles.
- **Refuse overlapping ranges, not dedupe them.** Each detail triangle's indices are checked
  against its own polygon's vertex counts, so a triangle shared by two polygons would have to
  pass both; no baker writes that (`euc_nav_build` writes each polygon's triangles after the
  last's), so it is refused as corrupt, in O(P log P), before any triangle is read. Detail
  vertex ranges may still overlap: nothing walks them per polygon.
- Iteration order of `links()` is unchanged (ascending id).

Still open:
- The ruling this WP cites (`reviews/done-sweep/batch13-ruling-b.md`) is not in this repository,
  so the WP was expanded from its own text and the code.
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check (delegated, Decision Maker, 2026-11-28): none beyond the review, which is `reviews/done-sweep/retro-NAV-15.md` (reviews/done-sweep/batch27-ruling-B.md).
- None beyond the review: no golden, threshold, setting or protected file changes.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #660 retro-reviewed and clear (`reviews/done-sweep/retro-NAV-15.md`); record `reviews/done-sweep/NAV-15.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### NAV-16 Lane chunks as a world partition payload

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-06, NAV-07 | done |

**Goal.** The lane graph streams with the world. A cell's cooked `.mlane` chunk is its
`"lane"` payload; world partition loads it with the cell, and its lanes go into the world's
lane graph when the cell activates and leave when it goes, joined by lane key to the chunks of
whichever cells are there, in any order. A route crosses a cell edge as it crosses any lane
end. A data layer can carry its own chunk for a cell (a road closure, a diversion), which
stands in for the base chunk while the layer is on. The world's lane cook becomes a per-cell
step that reads the cells around the one it cooks. Filed by NAV-06.

**Read first.** Module spec: "Lane and sidewalk graphs", item 15 and item 19 (streaming
integration) of "What to build", "Data formats and schemas" (`.mlane`), the world-partition
and asset-pipeline rows of Integration points. This build spec's NAV-06 (the graph is
per-cell chunks joined by key; its Built paragraph says why streaming waited) and NAV-07 (the
worked example of a nav payload kind: `euc_nav_world/src/kind.rs`, its test rig in
`euc_nav_world/tests/streaming.rs`). `CellPayloadKind` and `Activation` in
`euc_world/src/activate.rs`; `GridDesc` and `CellId` in `euc_world/src/grid.rs`.
`LaneGraph::insert_chunk` and `remove_chunk` in `euc_nav/src/lane.rs`; `cook_lane_chunks` in
`euc_nav_build/src/lanes.rs`.

**Change.**
- `euc_nav_world`: `src/lane.rs` (new: `LaneCellLayout`, `LaneChunkKind`,
  `StreamedLaneGraph`, `register_lane_payload_kind`), `src/lib.rs`, `tests/lanes.rs` (new).
- `euc_nav_build`: `cook_lane_cell` in `src/lanes.rs` (the per-cell cook over the cells
  around it), exported from `src/lib.rs`; a test in `tests/lanes.rs`.
- Module spec: Implementation status. `progress.md`.
- No new crate, dependency, layer edge, setting or cooked format.

**API.**

```rust
// euc_nav_build
/// Cooks `cell`'s chunk, reading the lanes of the cells in `around`: the same chunk
/// `cook_lane_chunks` gives for `cell` over the whole world, when `around` holds every cell a
/// lane at one of `cell`'s junction arms lies in. A cell given twice is an error.
pub fn cook_lane_cell(cell: &LaneCellInput, around: &[LaneCellInput], settings: &LaneSettings)
    -> Result<LaneChunk, NavError>;

// euc_nav_world
pub const LANE_KIND: &str = "lane";

/// How a world's leaf cells name their lane chunks.
pub struct LaneCellLayout { /* grid */ }
impl LaneCellLayout {
    pub fn new(grid: GridDesc) -> Result<LaneCellLayout, NavError>;
    pub fn grid(&self) -> &GridDesc;
    /// The chunk key of a cell: its bits.
    pub fn chunk_key(&self, cell: CellId) -> LaneChunkKey;
    /// The leaf cell of slab 0 a chunk key names, if the grid has it.
    pub fn cell_of(&self, key: LaneChunkKey) -> Option<CellId>;
    /// The cell's minimum corner at height 0: the origin its chunk is cooked from.
    pub fn cell_origin(&self, cell: CellId) -> WorldPos;
    /// The cells whose road data a cell's cook reads besides its own: the leaf cells around
    /// it that the grid has, ascending.
    pub fn cells_around(&self, cell: CellId) -> Vec<CellId>;
}

/// The world's lane graph while it streams, and whose chunk each cell has in it.
pub struct StreamedLaneGraph { /* … */ }
impl Resource for StreamedLaneGraph {}
impl StreamedLaneGraph {
    pub fn graph(&self) -> &LaneGraph;
    /// For signals and congestion. Chunks of streamed cells are the kind's: insert or remove
    /// one here and the kind puts its own back at the cell's next change.
    pub fn graph_mut(&mut self) -> &mut LaneGraph;
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_;
    /// Which chunk `cell` has in the graph: `Some(None)` the base, `Some(Some(layer))` a
    /// layer's, `None` none.
    pub fn cell_chunk(&self, cell: CellId) -> Option<Option<DataLayerId>>;
    /// Chunks the graph refused (a lane already loaded from another cell). 0 when healthy.
    pub fn refused_chunks(&self) -> u64;
}

pub struct LaneChunkKind { /* … */ }
impl LaneChunkKind {
    pub fn new(layout: LaneCellLayout, settings: LaneSettings) -> LaneChunkKind;
    /// Where two data layers carry a chunk for one cell, the greater priority wins, then the
    /// greater id; any layer wins over the base. Unset layers have priority 0.
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16);
    pub fn staged_cells(&self) -> usize;
}
impl CellPayloadKind for LaneChunkKind { /* … */ }
pub fn register_lane_payload_kind(activation: &mut Activation, layout: LaneCellLayout,
    settings: LaneSettings) -> Result<(), WorldError>;
```

**Steps.**
1. **The payload is the `.mlane` chunk, unchanged.** Unlike `.mnav` tiles, a chunk already
   names its cell (`LaneChunkKey`, the cell's bits) and has a version, so there is no wrapper
   format. `on_loaded` decodes it (which validates it) and refuses it unless its key is the
   cell's and the cell is a leaf of slab 0 on the layout's grid.
2. **A layer's chunk replaces the cell's whole chunk.** Lanes are joined by key and junction
   curves by the lanes they name, so a chunk is one consistent piece; mixing a layer's lanes
   with the base's lane by lane would let a layer's curve name a lane the base still has at a
   different place. A road closure is the cell's chunk cooked again without the closed lanes
   (and so without the curves into them); a diversion adds lanes or curves the same way.
   Curves in a neighbouring cell that lead into a closed lane stop resolving on their own, as
   when that cell is not loaded. Per cell, the active chunk of the greatest rank is in the
   graph: a layer over the base, then layer priority, then layer id, as `NavTileKind` ranks
   tile sets.
3. The kind keeps, per cell, the chunks it has loaded (base and one per layer) and which are
   active. Every callback works out the winner and compares it with what the cell has in the
   graph: nothing to do, `insert_chunk` (which replaces a chunk with the same key in one step),
   or `remove_chunk`. A refused insert leaves the graph as it was and is counted. A layer's
   signal states go with its junctions when the chunk is swapped; population writes them again.
4. **`StreamedLaneGraph` is the world's lane graph resource**, made on the first chunk with the
   kind's `LaneSettings` (the caller reads them with `LaneSettings::from_values`).
   `LaneGraph` is `euc_nav`'s and `Resource` is `euc_ecs`'s, so the wrapper lives here, as
   `StreamedNavMesh` does.
5. **The cook step.** A junction's curves join lanes that may lie in the cells around it, so a
   cell's chunk cannot be cooked from its own road data alone. `cook_lane_cell` cooks one
   cell from its road data and that of `LaneCellLayout::cells_around`: the lanes of every
   cell are cut the same way, and only the junctions of the cell itself are cooked, so the
   chunk is the one the whole-world cook gives as long as a junction's arms end in the cell
   or the eight around it (a junction smaller than a cell). Per-cell cooking keeps the cook
   incremental: a road edit re-cooks the cells it touches and their neighbours, never the
   world.
6. Leaf cells of slab 0 only. Servers load the kind: traffic is simulated on the server.

**Tests.**
- `euc_nav_build` `tests/lanes.rs`: `each_cell_cooked_with_its_neighbours_is_the_whole_cook`
  (every chunk of the test block from `cook_lane_cell` equals `cook_lane_chunks`' chunk for
  the cell; a cell given twice is refused).
- `euc_nav_world` unit tests: `chunk_keys_are_leaf_cells`, `cells_around_stay_in_the_world`,
  `a_layer_chunk_wins_by_priority_and_gives_the_base_back` (callbacks straight on the kind),
  `a_chunk_for_another_cell_is_refused`.
- `euc_nav_world` `tests/lanes.rs`, on world partition's scripted IO, over a generated
  three-cell road (a two-way avenue east across three cells, a four-way junction in the middle
  cell near its west edge with a cross street; no game data):
  `lanes_arrive_with_their_cell_and_leave_with_it`, `a_route_crosses_a_cell_edge` (the gate: a
  route from the west cell through the junction into the east cell exists once all three are
  active, not while the middle is missing, again after it comes back in the other order, and a
  lane id of a cell that left stops resolving), `a_closure_layer_swaps_in_and_gives_the_base_back`
  (the gate's second half: with a mission layer's closure chunk on, the route turns off the
  closed avenue or fails, and the base comes back when the layer goes; with the layer on before
  the cell loads too), `the_higher_priority_layer_wins`, `a_bad_payload_fails_its_cell_and_leaves_nothing`,
  `a_server_loads_lanes`, `the_middle_cell_needs_its_neighbours_to_cook_its_junction`.

**Settings.** None. The kind takes `LaneSettings` (the `nav.lane_*` keys, live since NAV-06)
from the caller.

**Done when.** `cargo test -p euc_nav_build -p euc_nav_world`; `cargo run -p xtask --
check-deps`; `check-server`; `check-plan`; `cargo run -p xtask -- ci`.

**Review.** `euc_nav` gains no dependency and no change. `euc_world` names no lane type. The
kind never reads a file or blocks; a failed `on_loaded` stages nothing. No hash-ordered
container decides the order chunks enter the graph. `cook_lane_cell` and `cook_lane_chunks`
share one code path, so they cannot drift.

**Built (review).** As above. Provisional on: NAV-06 (review; the kind streams its `LaneGraph`
and the cook step is its cook), carrying its person checks (the lane golden and the turn-lane
rule). NAV-07 is done. Choices made here, for a person to confirm (confirmed as built, delegated, Decision Maker, 2026-11-29, reviews/done-sweep/batch33-ruling.md P5):
- **The payload is the `.mlane` chunk itself**, not a wrapper as `"nav"`'s `MNVC` is: a chunk
  already names its cell (`LaneChunkKey` is the cell's bits) and has magic and a version, so
  there is one lane format, read by one reader. No new cooked format.
- **A layer's chunk replaces the cell's whole chunk**, not lane by lane. A chunk's junction
  curves name the lanes they join, so a chunk is one consistent piece; a per-lane merge would
  let a layer's curve meet a base lane it was not cooked against. A road closure is the cell
  cooked again without the closed lanes; curves in neighbouring cells into a closed lane stop
  resolving, as when that cell is not loaded. Ranking is `NavTileKind`'s: any layer over the
  base, then priority, then id.
- **`StreamedLaneGraph` wraps the graph**, as `StreamedNavMesh` does (the orphan rule keeps
  `Resource` off `LaneGraph`, and `euc_nav` stays free of `euc_ecs`). `graph_mut` is for signal
  states and congestion. Signal states of a cell's junctions go when its chunk is swapped or
  leaves (`LaneGraph::remove_chunk` drops them); population writes them again.
- **The cook step is a function, not a processor.** `cook_lane_cell` shares the whole-world
  cook's code with a filter on whose junctions are cooked, so the two cannot drift, and a
  road edit re-cooks only the cells it touches and their neighbours. It is right when a
  junction's arms end in its cell or the eight around it (a junction smaller than a cell);
  nothing checks that, because an arm with no lanes looks the same as an arm into an unloaded
  cell. The asset pipeline's `LaneGraphProcessor` waits with the nav cook processor.
- **Leaf cells of slab 0 only**, as nav tiles; `LaneCellLayout` refuses other cells' payloads.
- **Servers load the kind**: traffic is simulated on the server.
- No settings: the kind takes `LaneSettings` from the caller, and uses no cell arena yet
  (WPART-30 changes the payload kind contract).

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch33-ruling.md P5. Whole-chunk replacement as the meaning of a data layer's lane chunk (road
  closures and diversions are the cell cooked again), and that signal states are dropped and
  rewritten by population when a cell's chunk is swapped.
- Person check (carried from NAV-06; delegated, Decision Maker, 2026-11-29: met, reviews/done-sweep/batch33-ruling.md P5): the lane golden
  `euc_nav_build/tests/golden/lane_block.txt` and the turn-lane rule.
- Not built: the `LaneGraphProcessor` in the asset pipeline, a plugin that registers the kind,
  a check that a junction's arms end within the cells around it.
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The eucalyptus MCP server did not connect in this container, so the board was not updated.

**Spec.** [navigation.md](../../modules/game-ai/navigation.md) (Lane and sidewalk graphs;
Integration points, world-partition).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 4, with `reviews/done-sweep/retro-b33-prs.md`; its checks decided and met (P5); record `reviews/done-sweep/NAV-16.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### NAV-17 Traffic on the lane graph with zero lane departures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-06, NAV-16, POP-13 | todo |

**Scope.** Filed by NAV-06, the half of its old gate that needs population's traffic: P4
traffic (POP-13's vehicles routed with `LaneGraph::route` and steered with
`lane_follow_target`) runs on a cooked P4 road network with zero lane departures, measured
from each vehicle's distance to its route path against its lane's half width. Fix what the run
finds in the lane graph or the follower. A car on a path (POP-13) cannot stray from it, so the gate
means something only for cars that steer (POP-14, P5); whoever expands POP-14 settles this
package's milestone.

**Spec.** [navigation.md](../../modules/game-ai/navigation.md) (Task slicing step 9).

### NAV-18 Streamed nav tiles stage in the cell arena

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WPART-30, TERR-29, NAV-15 | done |

**Goal.** Filed by WPART-30 beside TERR-29: navigation's `NavTileKind` still decodes each cell's
nav tiles onto the heap. Here it stages their bulk arrays in the cell's arena, as terrain does, so
a streamed cell's navmesh is charged to `MemTag::World` in the cell's `CellMemory` row, goes in the
arena's one release, fails the cell cleanly when the arena or the tag's budget refuses it, and is
shed with the cell under memory pressure. Base content and the layers that come with the cell stage
in the arena; a data layer switched on later keeps its tiles on the heap (WPART-22's rule). The
same payloads give the same tiles and the same paths.

**Read first.** Navigation module spec, Memory and Integration points (world-partition); world partition's WPART-30 Built
paragraph; TERR-29 (`ArenaView`, `StagedSlice`, `CellStaging::stage`); `euc_nav_world/src/kind.rs`
(`NavTileKind`, `StreamedNavMesh`), `euc_nav`'s `NavTile` and its decoder.

**Change.**
- `euc_nav`: `NavTile`'s bulk arrays (vertices, polygons, detail meshes, links and the BV tree)
  can be backed by an `ArenaView` (through `euc_world`'s `StagedSlice`, or `euc_memory`'s view if
  `euc_nav` must stay free of `euc_world`: decide by the layer rules and say which in the Built
  paragraph). Readers keep reading slices.
- `euc_nav_world`: `NavTileKind` implements `on_loaded_staged`: decode as before, then stage the
  arrays through the `CellStaging`; a refused store is `WorldError::Budget`.
  `StreamedNavMesh` is unchanged apart from holding the staged tiles.

**API.**

```rust
// euc_nav_world
impl CellPayloadKind for NavTileKind { fn on_loaded_staged(/* WPART-30 */) -> Result<(), WorldError>; }
// euc_nav
impl NavTile { pub fn in_cell_arena(&self) -> bool; }
```

**Steps.**
1. The tile's arrays as staged slices; the decoder unchanged.
2. `on_loaded_staged` in the kind; the layer path keeps the heap.
3. The streaming test, the module spec's Implementation status, `progress.md`.

**Tests.** `euc_nav_world`: a tile streamed with its cell is in the cell's arena and paths over it
are the same as over the heap-decoded tile; a later layer's tile is on the heap; a World budget the
first store passes over fails the cell and leaves no tile in `StreamedNavMesh`; the charge returns
to zero when the cells unload (its own test binary, since budgets are process-wide).

**Settings.** None.

**Done when.** `cargo test -p euc_nav -p euc_nav_world` and `cargo run -p xtask -- ci` pass.

**Review.** One copy of each array for the cell's life; no query path changed; a refused store
leaves nothing of the cell behind; paths and `.mnav` bytes are unchanged.

**Spec.** [navigation.md](../../modules/game-ai/navigation.md) (Integration points,
world-partition); [world-partition.md](../../modules/world/world-partition.md) (Threading and
memory).

**Built.** As above. Provisional on: TERR-29 (done; `ArenaView`, `CellStaging`),
WPART-30 (done; `on_loaded_staged`), and through them WPART-22, MEM-06 and MEM-13 (done);
NAV-15 (done). Choices made here:
- **`euc_memory`'s view, not `euc_world`'s `StagedSlice`.** The layer map keeps `euc_nav` free
  of the world crates (2D games use its grid paths and link no 3D world), so `NavTile` holds
  `euc_memory::ArenaView`s directly: `euc_memory` is layer 0 and already ships on every
  target, wasm32 included, so the edge needs no change to `layers.ron`. A crate-private
  `TileArray<T>` (heap `Box<[T]>` or `ArenaView<T>`, `Deref<Target = [T]>`, equal by values)
  replaces each bulk `Vec`; every reader keeps reading slices and no query path changed.
  `NavTile::into_arena(self, &CellArena)` copies the arrays into the arena and
  `NavTile::in_cell_arena` says where they are. `euc_nav` stays `forbid(unsafe_code)`.
- **Which arrays.** Vertices, polygons, detail meshes, detail vertices, detail triangles and
  the BV-tree: everything that grows with the tile. Off-mesh links stay on the heap: a
  `NavLink` holds strings (its animation tag), so it is not `Copy` and cannot live in a bump
  arena, and a tile has a few at most. `TileParts`, the decoder and `.mnav` bytes are
  unchanged: the decoder still builds `Vec`s and the BV-tree, and the kind then moves them into
  the arena (a transient heap peak of one cell's tiles during load, as terrain has).
- **Stage before keeping.** `NavTileKind::on_loaded_staged` decodes and checks as `on_loaded`
  did, then stages every tile before it records anything, so a refused store
  (`WorldError::Budget`, "could not stage its nav tiles in its arena") leaves nothing of the
  payload in the kind or the mesh, and the arrays already stored go with the failed cell's
  arena. `on_loaded` (the kind called outside a partition) goes through `CellStaging::heap`.
  `StreamedNavMesh` is unchanged; its `Arc<NavTile>`s hold the views, the kind drops its sets
  in `on_unloaded` (before the arena's release) and the mesh drops the tiles at deactivation,
  so in streaming the release frees the cell. Anything else that keeps an `Arc<NavTile>` keeps
  the pages, and their charge, honestly until it lets go.
- **Under `MemTag::World`.** The cell arena's tag, as for terrain, so world partition's budget
  and pressure cover navigation. The navigation spec's memory table and budgets name a
  `MemTag::Nav`, which `euc_memory` does not have; a cell arena has one tag, so a split would
  need a set of navigation's own arenas or a tag per allocation. Flagged below.
- **Layers switched on later stay on the heap** (WPART-22's rule): their staging has no arena.
  A layer on when its cell loads comes with the cell and stages in the arena.
- No settings: the arena's are memory's, read by world partition.

Tests: `euc_nav_world` `tests/arena_memory.rs`, its own binary (a cell's streamed tiles are in
its arena, equal to the heap-decoded tiles and save to the same bytes; rows hold the tiles' bytes
under `MemTag::World` and the tag's charge equals the arenas' committed bytes, all back when the
cells unload; paths over the streamed mesh equal, waypoints and length bit for bit, the paths
over a heap mesh of the same tiles, and two runs give the same paths and timeline; a layer
switched on after its cell is active keeps its tiles on the heap while the base tiles stay in
the arena, and a layer on at load stages in the arena; a World budget below one cell's tiles
fails the cell with a staging error and leaves none of its tiles in the mesh; with a World budget
the cells reach, the margin cells are shed with their tiles and the charge falls). The existing
`euc_nav` and `euc_nav_world` tests, `cost_alloc` (no allocation in warmed queries) among them,
pass unchanged.

Still open:
- (Delegated, Decision Maker, 2026-12-08: decided, `MemTag::World` as built, batch39-ruling-b R7; the nav memory rows filed as NAV-20.) Person check: nav tiles are charged to `MemTag::World` with their cells, not to the
  `MemTag::Nav` the navigation spec's memory table and budgets name (no such tag exists);
  confirm, or file a nav tag (a set of navigation's own arenas), as for terrain's TERR-29 check.
- (Delegated, Decision Maker, 2026-12-08: met, architect sign-off, a downward edge to layer 0 with no `layers.ron` change, batch39-ruling-b R7.) Person check: `euc_nav` now depends on `euc_memory` (layer 0, normal dependency; it was a
  dev-dependency). No `layers.ron` change was needed; confirm the edge.
- (Delegated, Decision Maker, 2026-12-08: met, all six are done.) Person check: TERR-29, WPART-30, WPART-22, MEM-06, MEM-13 and NAV-15 (done): carried; this
  WP is provisional on them.
- No `euc_memory` change, so no Miri run was needed for this WP.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The eucalyptus MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-b.md` R7, #772 (`e8ec7509`) read on main, with the architect's sign-off of the `euc_nav` → `euc_memory` edge (delegated); filing: NAV-20; record `reviews/done-sweep/NAV-18.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### NAV-19 A fallback bus or bike lane turns from its own side

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-06 | done |

**Goal.** Filed by the NAV-06 done ruling (`reviews/done-sweep/batch27-ruling-B.md` P-NAV-06b;
`reviews/done-sweep/retro-NAV-06.md` S1). In the junction cook (`lanes.rs`:524 to :560), "turns
come from the lanes on their own side" is applied within one kind: a bus lane with no bus lane
ahead joins the car lanes and is matched as a group of its own, so it gets every turn. In
`lane_block.txt`, arm 0 of junction 0's kerbside bus lane `r1.4f` has a left turn to `r2.0b` that
crosses `r1.2f`'s and `r1.3f`'s straight-on connectors and `r1.3f → r2.1f`, all on the arm's one
signal slot. A fallback bus or bike lane is ranked with the lanes it joins when choosing turns,
so it turns only from its own side of them, and the cook keeps a checkable promise: connectors
of one arm that join one kind never cross. Due before traffic drives junctions (POP-02, NAV-17).

**Read first.** Module spec: lane graphs (Implementation status, NAV-06's paragraph), the
`nav.lane_u_turns` setting. NAV-06 above: its Built paragraph, the turn rule person check
(P-NAV-06b). `euc_nav_build/src/lanes.rs` (`cook`, `turn`); `tests/lanes.rs` and its golden
`tests/golden/lane_block.txt`; `LaneKind::road_group` in `euc_nav/src/lane.rs`. PROC-11's
reference world (`euc_procgen_bake/src/reference.rs`, `tests/reference.rs`), whose road data has
junctions; `euc_terrain_cook/tests/lane_export.rs` (road data into lane input).

**Change.**
- `euc_nav_build/src/lanes.rs`: in the junction cook, a bus or bike lane whose outgoing arm has
  none of its kind (it falls back to the car lanes) is ranked among every incoming lane that
  joins the car lanes (the car lanes and the other lanes falling back), and only the pairs that
  start on its own kind are kept. Car lanes, and buses or bikes that keep their own kind ahead,
  are matched as before. A U-turn (`Turn::Back`, split from `Turn::Left`) is made from the
  leftmost lane into the leftmost lane back only. New `crossing_connectors` and
  `ConnectorCrossing`, exported from the crate.
- `euc_nav_build/tests/lanes.rs`: the tests below; `lane_block.txt` re-blessed.
- `euc_procgen_bake`: dev-dependencies on `euc_nav` and `euc_nav_build` (not a layer edge) and a
  test in `tests/reference.rs`.
- Module spec Implementation status; `progress.md` navigation section.

**API.**

```rust
// euc_nav_build
/// Two connectors of one junction arm whose curves cross: indices into the chunk's connectors.
pub struct ConnectorCrossing { pub chunk: LaneChunkKey, pub a: usize, pub b: usize } // a < b
/// Connectors of one arm joining lanes of one kind (a fallback lane counts with the lanes it
/// joins) that cross on the ground plane, away from a lane both leave or both join. Ascending.
pub fn crossing_connectors(chunks: &[LaneChunk]) -> Vec<ConnectorCrossing>;
```

**Steps.**
1. Split the U-turn from the left turn in `turn`; give it the one inside pair.
2. Per pair of arms, mark each bus or bike kind that falls back; build its ranked incoming list
   from the car lanes and the falling-back lanes, match it against the car lanes out with the
   existing straight, left and right rules, keep its own pairs.
3. `crossing_connectors`: group connectors by chunk, junction, arm and the kind of the lane they
   join; test each pair's polylines for a proper crossing on x/z, ignoring a crossing within
   0.25 m of a start or end the two share (merging traffic).
4. Tests, then re-bless `lane_block.txt` and review its diff.

**Tests.**
- `the_block_is_wired_as_drawn` asserts `crossing_connectors` is empty.
- `a_fallback_bus_lane_turns_only_from_its_own_side`: at junction 0, arm 0, the bus lane `r1.4f`
  has no connector to `r2.0b` (the left turn), keeps its right turn to `r2.1f` and its straight
  on, and the car lanes keep both turns.
- `no_connector_crosses_another_it_should_not`: with U-turns off and on, `crossing_connectors` is
  empty, and no connector from a fallback lane crosses any other connector of its arm, of any
  kind (the check run with every lane counted as one kind); a chord standing in for the old
  left turn is caught.
- `euc_procgen_bake` `the_reference_junctions_cook_with_no_crossing_connectors`: every junction of
  `pg_valley_1km` (two) goes through the lane cook, U-turns off and on, with connectors and none
  crossing.
- `polylines_cross_unless_they_only_meet_where_they_share_an_end` (unit).
- The golden test, the input-order and per-cell cook tests and the follower's 38 routes pass on
  the new cook.

**Settings.** None new. `nav.lane_u_turns` (live) now makes one U-turn per arm pair, from the
inside lane; its help text is unchanged and still true.

**Done when.** The bus lane's left turn is gone from `lane_block.txt`, the tests above pass and
the full gate is green.

**Review.** The re-blessed golden (one connector removed); the U-turn change; that a
`crossing_connectors` rule that lets connectors of different kinds cross is the right promise.

**Spec.** [navigation.md](../../modules/game-ai/navigation.md) (lane graphs), NAV-06.

**Built (review).** As above. Provisional on: nothing open; NAV-06 is done. Choices made here:
- **Rank with the lanes it joins, keep its own pairs.** The fallback lane is matched in the list
  of every lane joining the car lanes, so it takes a turn only where it is the outermost lane on
  that side; the car lanes' own matching is unchanged, so no car loses a turn to a lane cars may
  not use. On the block the kerbside bus lane keeps its right turn (it is the rightmost lane) and
  its straight on (a bus lane continues), and loses the left turn. Giving fallback lanes
  straight-on connectors only was the other option the ruling named; it would take the right
  turn from a kerbside bus lane, which buses make in every city with one.
- **Lanes falling back are ranked together.** A bus lane between the car lanes and a kerbside
  bike lane, where neither continues, is ranked with both, so only the bike lane turns right;
  the bus lane would cross the bike lane's turn otherwise.
- **The promise is per joined kind.** `crossing_connectors` lets a car lane's right turn cross a
  bus lane that continues as a bus lane (`r1.3f → r2.1f` over `r1.4f`'s straight on): traffic
  does cross a bus lane to turn, and only turn arrows on the road (not yet carried by terrain)
  could say otherwise. A fallback connector is held to more: it crosses nothing on its arm.
- **U-turns from the inside lane.** With `nav.lane_u_turns` on, the old rule paired every lane
  by rank, so the right lane's U-turn swept across the left lane's straight on and left turn
  (seven crossings on the block). A U-turn is now the leftmost lane into the leftmost lane back.
  The setting is off by default, so the golden does not change for it.
- **No cook version to bump.** The lane cook has no processor version or cache key: lane chunks
  are cooked whole by the world's cook (`cook_lane_cell`) and `.mlane`'s format
  (`MLANE_VERSION` 1) is unchanged, so nothing cached holds the old junctions.
- **Golden change.** `lane_block.txt` loses one line, `connector j0 arm 0 r1.4f @ 50.00 -> r2.0b @
  50.00`: the bus lane's left turn. Every other connector, lane and signal slot is byte-for-byte
  the same (junction 0 keeps its four slots; arm 0 still has `r1.2f → r2.0b`).
- Still open: in `pg_valley_1km`, junction 1 (the branch road 1 starting at s = 36.5) lies inside
  junction 0's disc, so its arms on roads 0 and 2 have no lanes and road 1 joins nothing without
  U-turns. This is terrain's junction finding (`find_junctions` keeps overlapping junctions), not
  the lane cook; a person should file it against terrain. The test does not assert on it.
  Filed and built as TERR-32 (review), which now asserts it.
- Person check (delegated, Decision Maker, 2026-11-29): approved, reviews/done-sweep/batch33-ruling.md P5. Approve the re-blessed lane golden `euc_nav_build/tests/golden/lane_block.txt`
  (one connector removed, the bus lane's left turn at junction 0).
- Person check (delegated, Decision Maker, 2026-11-29): decided, reviews/done-sweep/batch33-ruling.md P5. U-turns, when on, are made from the inside lane only.
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The eucalyptus MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 5, with `reviews/done-sweep/retro-b33-prs.md`; the re-blessed lane golden approved and the U-turn rule decided (P5); record `reviews/done-sweep/NAV-19.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### NAV-20 Navigation's memory rows measured with cell arenas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-18, TERR-33 | done |

**Goal.** Filed by the NAV-18 done ruling (`reviews/done-sweep/batch39-ruling-b.md` R7, F1). The
navigation spec's memory table ("Loaded cells only (tag `MemTag::Nav`)") and its budget row
"Resident nav memory, flagship client ≤ 320 MB / 400 MB, `MemTag::Nav` budget" name a tag
`euc_memory` does not have. Since NAV-18 a streamed cell's nav tiles are charged to
`MemTag::World` through the cell's arena, while off-mesh links, layers switched on later and a
`NavMesh` built outside a partition stay on the heap, so the row cannot be measured. After this
WP a host reads navigation's resident CPU bytes in one call: what the nav payload kind staged in
its cells' arenas (TERR-33's per-kind report) plus what navigation keeps on the heap, the heap
part charged to a fixed tag under `World` as TERR-33 does for terrain. A test records the row.

**Read first.** Navigation spec: Memory and Performance budgets; NAV-18 above; TERR-33 (the
per-kind report and `World.Terrain`); memory spec: tags (MEM-13).

**Change.** `euc_memory`: one fixed tag under `World` for navigation's heap data, or the memory
owner's alternative, approved at review. `euc_nav_world`: heap charges for links and heap tiles,
and the row. The navigation module spec's memory table and budget row name the tag and the
report that exist (Implementation status, not an Open section).

**Tests.** `euc_nav_world` `tests/arena_memory.rs`: the report gives the nav kind's staged bytes
by cell and in total; tiles and links kept on the heap are charged to the tag and return to zero
when they go; a `measure_nav_cpu_memory` row for the budget.

**Done when.** `cargo test -p euc_nav -p euc_nav_world`; `cargo run -p xtask -- ci`.

**Spec.** [navigation.md](../../modules/game-ai/navigation.md) (Memory, Performance budgets),
TERR-33.

**Built.** The memory owner's tag: `MemTag::WorldNav` (`World.Nav`, id 24, under `World`), with
its diagnostics gauge `euc.mem.world_nav.reserved_bytes`. `NavTile::arena_bytes` and
`NavTile::heap_bytes` (`euc_nav`) say what a tile holds in a cell's arena and on the heap (its
arrays when not in an arena, and its off-mesh links with their animation tags always). The
`"nav"` kind counts each staged tile's arena bytes to itself in the world's memory report with a
new `CellStaging::count_stored` (`euc_world`), since `NavTile::into_arena` stores its arrays
itself rather than through `CellStaging::store`; before this the report gave the kind 0. Each
payload's heap bytes are reserved under `World.Nav` before its tiles are kept (a refusal is a
budget error and keeps nothing) and released when its tile set drops: its cell or layer
unloads, a reload of the same layer replaces it, or the kind is dropped. `NavMemory { arena_bytes,
heap_bytes }` with `NavMemory::read(&WorldMemory)` and `total_bytes()` is the row. Tests
(`tests/arena_memory.rs`): `the_report_gives_the_nav_kinds_staged_bytes_by_cell_and_in_total`,
`a_later_layers_heap_tiles_are_charged_to_the_nav_tag`,
`nav_kept_on_the_heap_is_charged_to_the_nav_tag` (with a link and a budget refusal),
`a_streamed_tiles_links_are_charged_to_the_nav_tag` and `measure_nav_cpu_memory`
(`euc_nav::measure_cpu_memory` 0.044 MB for the 16-cell town, 2,890 B a cell, on a 4-core
container).

Still open:
- Not charged: tiles the tile cache rebuilds at run time (they replace a cell's tile in the mesh
  until the cell goes), a `NavMesh` a game builds or loads outside a partition, and the
  `"lane"` kind's `StreamedLaneGraph`. Each would need its own charge; none is in this WP.
- Person check, met: the tag (a new fixed tag, `World.Nav`, rather than an alternative of the memory owner's) was approved (delegated) in `reviews/done-sweep/sweep-all-b-ruling.md` row 13, following TERR-33's `World.Terrain`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 13: MARK; built in #994 (`a9407c3c9`); its person check, the `World.Nav` tag, approved (delegated) in the ruling; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### NAV-21 Level-2 summaries for unloaded cells and `.mnavh`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | NAV-08 | todo |

**Scope.** A per-cell level-2 summary cooked from the cell's tiles; the world-wide `.mnavh`
resident from boot; `euc_nav_world`'s `StreamedNavMesh` owns and syncs a `NavHierarchy`, plans
level 2 across unloaded cells, refines once tiles arrive, and charges the hierarchy's bytes to
`World.Nav`. Filed by the NAV-08 ruling (`reviews/p5/nav08-ruling.md`).

**Spec.** Hierarchical pathfinding; Data formats (`.mnavh`); task slicing steps 8 and 19.

### NAV-22 Hierarchical paths in `PathRequests` and crowds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NAV-08 | todo |

**Scope.** Sliced hierarchical queries under `nav.slice_max_nodes` (the abstract search and each
window as slices); corridors refined lazily as agents move; repair across windows after tile
swaps; `nav_find_path` uses the hierarchy for long routes. Filed by the NAV-08 ruling. NAV-24 also
changed `crowd.rs`: agents that follow a flow field hold no path and need nothing from this WP.

**Spec.** Hierarchical pathfinding; Query scheduling.

### NAV-23 Incremental mesh refresh and the stream-in budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NAV-08 | todo |

**Scope.** `NavMesh::refresh` re-resolves only the links near changed tiles and updates
components incrementally (level-1 clusters may be the unit); the `euc.nav.add_tile` span and a
stream-in bench on a P4-sized mesh for the tile stream-in budget row. Takes over NAV-07's Still
open item on refresh cost. Filed by the NAV-08 ruling.

**Spec.** Streaming; Performance budgets.

### NAV-24 Flow fields for shared goals, and the crowd on jobs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | NAV-05 | review |

**Goal.** A horde chasing one moving target costs one search, not one a member, and the crowd steps
on several threads with the same result. Asked for by a game (its engine feedback, entry 7): every
member of the horde heads for the same player, who never stops moving.

**Read first.** Module spec: Query scheduling, Crowds and local avoidance. `euc_nav/src/crowd.rs`,
`path.rs` (the costs to match), `requests.rs`; `JobSystem::parallel_chunks_mut`.

**Change.** `euc_nav`: `flow.rs` (new), `crowd.rs`, `requests.rs` (`retarget`), `path.rs`,
`settings.rs`, `lib.rs`; a dependency on `euc_kernel` (layer 0, no `layers.ron` edit). The settings
file, the module spec, `docs/guide/crowds.md` (new).

**API.** `FlowField`, `FlowFieldQuery`; `Crowd::update_with`, `flow_field`, `flow_stats`,
`CrowdFlowStats`; `CrowdAgent::follows_flow_field`; `CrowdConfig::flow_min_agents`,
`flow_nodes_per_tick`, `flow_max_cost_m`; `PathRequests::retarget`. No new `MoveTarget`: a game sets
`Point` to where its target is.

**Tests.** `euc_nav_build/tests/flow.rs`:
`field_routes_cost_what_a_search_from_each_start_does` (four maps; cost and string-pulled length
within 1.10 on 99% and 1.25 on all), `a_horde_chases_a_moving_goal_on_one_field` (256 agents, no
path request, at most a tenth of the search, as close to the goal),
`a_fast_goal_and_changing_tiles_never_leave_followers_without_a_way`,
`fields_form_at_the_threshold_and_dissolve_below_half`,
`a_goal_off_the_mesh_is_waited_for_where_it_left`,
`a_small_group_is_served_though_its_goal_never_stops`,
`the_crowd_steps_the_same_at_any_worker_count`, and the ignored `bench_crowd_1000`. `euc_nav`:
`tests/flow_alloc.rs`, `a_queued_request_can_be_given_a_new_goal`, the settings test.

**Settings.** `nav.flowfield_min_agents` becomes live; `nav.flowfield_nodes_per_tick` (2048) and
`nav.flowfield_max_cost_m` (300) are new and live.

**Done when.** `cargo test -p euc_nav -p euc_nav_build`; `cargo run -p xtask -- check-settings`;
`check-deps`; `check-server`; `cargo run -p xtask -- ci`.

**Review.** Nothing per agent happens on a refresh. A running search is never restarted. Jobs read
the step's snapshot and write only their own agents. `euc_nav` stays free of the world crates.

**Built (review).** As above, ruled in `reviews/p5/nav24-ruling.md` (Decision Maker, delegated,
2026-12-23). Numbers are in the module spec's status. Choices made while building:
- **Crossings are labelled, not polygons.** One label a polygon gave routes up to 1.28 times a
  search's cost on the test yard; labelling each way out gives a cost never above it, for about
  2.5 times the steps, still a thirteenth of the horde's own searches. "Nodes" in the budget and
  the stats are settled ways out.
- **A goal off the mesh is held for 10 m.** The ruling keeps the last goal polygon; past 10 m from
  where the goal left the mesh, agents fail as they would alone, so a goal set somewhere
  unreachable is still reported.
- **Agents that leave a field walk on** with a path read from it until their own is planned.

Still open:
- Agents whose goals are on different polygons (places in a ring round the player) do not share a
  field, though they would nearly share a route.
- Any mesh change refreshes every field, and a gate toggled each tick does so each tick, within the
  budget (NAV-23 makes the mesh's own refresh incremental, not the fields').
- The crowd step allocates (neighbour grid, corners, wall lists): NAV-09.
- `bench_crowd_1000` has no baseline row and no samples from the reference runner.

### NAV-25 Climb links, and agents knocked off links

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NAV-04, NAV-24 | review |

**Goal.** Enemies climb tall walls, up and then over, each at its own speed, and one that is shot
falls from where it is. Asked for by a game (its engine feedback, entry 11).

**Read first.** Module spec: Links and falls. `euc_nav_build/src/links.rs`, `ladders.rs`;
`euc_nav/src/crowd.rs`, `tile.rs`, `format.rs`.

**Change.** `euc_nav`: `travel.rs` (new), `crowd.rs`, `tile.rs`, `format.rs` (version 3), `lib.rs`,
`profile.rs`, `query.rs` (`floor_below`). `euc_nav_build`: `links.rs`, `lib.rs`, `cache.rs`.

**API.** `NavLinkKind::Climb`, `NavLink::climb`, `lip_m`; `AutoLinkConfig::climbs`, `max_climb_m`;
`NavBuildConfig::border_m`; `CrowdAgentParams::climb_speed_mps`, `Crowd::set_climb_speed`,
`knock_off_link`; `CrowdAgent::link_motion`, `LinkMotion`, `LinkPhase`; `AgentState::Falling`,
`CrowdEvent::KnockedOff`, `Landed`; `CrowdConfig::gravity_mps2`.

**Tests.** `euc_nav_build/tests/climb.rs`: up then over and never inside the wall; parapets, fences
and a fence on a slope; eaves, height and open fronts refused; other links kept, a wall on a tile
line and its rebuild; speeds, holding and resuming; falls from each leg, with a push at the wall,
then climbing again; the same fall at 30 and 60 Hz; a target and a path that come in on the way up;
jumps over floor and over a pit; ladders both ways; a horde the same at any worker count. `euc_nav`:
`climb_links_round_trip_and_old_files_still_read`.

**Settings.** None; the auto link pass has none.

**Done when.** `cargo test -p euc_nav -p euc_nav_build`; `cargo run -p xtask -- ci`.

**Review.** Slides move as they did. A bake without climbs is unchanged. The climber's speed stays
out of the filter.

**Provisional choices.** Depends on NAV-24, which is in review.

**Built (review).** As above, ruled in `reviews/p5/nav25-ruling.md` (Decision Maker, delegated,
2026-12-23). A wider tile border with climbs on can cut the floor into other polygons, so other
links may move along their edge by up to their spacing; none is lost in the gate.

Still open:
- Agents on one link do not queue or avoid each other.
- A wall destroyed under a climber does not drop it; the game calls `knock_off_link`.
- Climbing down is a drop or an authored two-way climb.
- Searches count metres, not climbing time.

### NAV-26 Flying agents

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | NAV-02, NAV-24 | review |

**Goal.** Flying enemies head for a target at a chosen height, steer round walls and each other, and
swoop on request. Asked for by a game (its engine feedback, entry 26). Split out of NAV-11: it needs
nothing of sidewalks or shards.

**Read first.** Module spec: Flight and water. `euc_nav/src/crowd.rs` (the shape to match);
`euc_nav_build/src/source.rs`.

**Change.** `euc_nav`: `flight.rs`, `flight_path.rs`, `flight_crowd.rs`, `orca3.rs` (new),
`settings.rs`, `lib.rs`. `euc_nav_build`: `flight.rs` (new). The settings file, the module spec,
`docs/guide/flying.md` (new).

**API.** `FlightVolume`, `FlightVolumeBuilder`; `FlightSearch`; `FlightCrowd`, `FlightConfig`,
`FlyerParams`, `FlightTarget`, `FlyerState`, `Swoop`, `FlightEvent`, `FlightFailure`; `bake_flight`,
`FlightBuildConfig`.

**Tests.** `euc_nav_build/tests/flight.rs`: every reachable route found, never within the clearance
of a triangle, and within 1.15 of an any-angle reference's length on 95% and 1.5 on all; what is
solid, open and out of reach; bad bakes refused; a window found; height under a ceiling and beside a
roof; goals on floors, against walls and in solids; oversized flyers refused; a swoop at 30, 60 and
144 Hz, near the floor, and past its target between ticks; swoops refused, blocked, missed, aimed and
called off; others giving way to a diver and going round a stopped flyer; 200 flyers chasing one
goal, none in a solid, no lasting overlap, the same at any worker count; nobody starved by a goal
that never stops; capped searches; a changed volume; the ignored `bench_flight`. `euc_nav`:
`tests/flight_alloc.rs` and the `orca3` tests.

**Settings.** `nav.flight_nodes_per_tick` (2048) and `nav.flight_voxel_size_m` (0.5), both live.

**Done when.** `cargo test -p euc_nav -p euc_nav_build`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** No path or move enters a solid. A running search is never restarted by a goal that
moves. Jobs write only their own flyer. Damage stays the game's.

**Provisional choices.** Depends on NAV-24, which is in review.

**Built (review).** As above, ruled in `reviews/p5/nav26-ruling.md` (Decision Maker, delegated,
2026-12-23). Numbers are in the module spec's status. Choices made while building:
- **The search weighs the way left 1.5 times.** Over 60 routes a plain A* gave 1.029 times the
  reference at 95% for a median of 4,671 nodes; this gives 1.038 for 285, well inside the gate.
- **Down counts double when a goal is moved out of a solid**, so a point on a bridge finds the air
  over it, not the air under it.

Still open:
- Changing part of a volume at run time: bake again and call `set_volume`. Streaming and a file
  format: NAV-11.
- Perching and landing, turn-rate limits and banking, flyers and walkers avoiding each other, flyer
  LOD, sky lanes, debug draw and agent tools.
- Flyers with one goal do not share a search. Most see it or need few nodes, but a big flock behind
  tall towers hovers for some seconds at the default budget before the last has its first way.
- `bench_flight` has no baseline row and no samples from the reference runner.

### NAV-27 Lane routes and nearest lanes in a large town

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-06 | review |

**Goal.** In a town of 14,784 lanes the nearest lane is found in about a hundredth of a millisecond, and a route costs
only what it searches. A search can stop after a number of nodes and go on later. Every answer is the one of today, to
the bit.

**Read first.** `reviews/nav27-ruling.md`. `euc_nav/src/lane.rs`: `refresh`, `insert_chunk`, `nearest_lane`, `route`;
`flatten_route` in `src/lane_follow.rs`. In `euc_population`: `src/trips.rs` (`plan`, `plan_beside`),
`src/lane_router.rs`, `plan_ways` in `src/traffic.rs`.

**Change.**

| File | What |
|---|---|
| `euc_nav/src/lane_route.rs` (new) | `LanePlanner`: the search, moved out of `lane.rs`. Unit tests |
| `euc_nav/src/lane.rs` | `route` calls it; bounds of a chunk; `nearest_lane` by chunks |
| `euc_nav/src/lib.rs` | `LanePlanner`, `NavError::LanesChanged` |
| `euc_population/src/trips.rs`, `src/traffic.rs` | `TrafficFlow` keeps a planner; `plan` takes it |
| `euc_nav_build/tests/lane_routes.rs`, `tests/lane_alloc.rs` (new) | Below. The town is `euc_population/tests/support/roads.rs`, taken in by `#[path]` |
| Both module specs, `progress.md`, `docs/guide/traffic.md` | Below |
| `verify/baselines/reference/euc_nav.json` (protected) | Two entries, by `budgets-sync --write` |

**API.**

```rust
/// Finds routes in a [`LaneGraph`] and keeps its lists between them. The routes are those of [`LaneGraph::route`].
#[derive(Clone, Debug, Default)]
pub struct LanePlanner { /* nodes, the open list, the search under way */ }

impl LanePlanner {
    pub fn new() -> Self;

    /// [`LaneGraph::route`]. Drops a search under way.
    pub fn route(&mut self, graph: &LaneGraph, from: (LaneId, f32), to: (LaneId, f32), cost: &LaneCost)
        -> Result<LaneRoute, NavError>;

    /// Begins a search that [`Self::go_on`] works off. Drops one under way.
    pub fn begin(&mut self, graph: &LaneGraph, from: (LaneId, f32), to: (LaneId, f32), cost: &LaneCost)
        -> Result<(), NavError>;

    /// Searches on, at most `nodes` nodes, and takes from `nodes` what it used. None while it is not done. Fails with
    /// [`NavError::LanesChanged`] if a chunk came or went since it began, and with [`NavError::NoLaneRoute`]
    /// if no search is under way.
    pub fn go_on(&mut self, graph: &LaneGraph, nodes: &mut u32) -> Option<Result<LaneRoute, NavError>>;
}
```

`LaneGraph::route` and `LaneGraph::nearest_lane` keep their signatures.

**Steps.**

1. **Before anything else**, on the old code, print a digest of 3,000 routes (every step's lane, `from_m`, `to_m` and
   `via`, and `eta_s` and `cost_s`, by their bits) and of 5,000 nearest lanes. The pairs are those of the tests below.
   Keep the output for the review.
2. **The planner.** Move the search as it is; change only where its state lives (D2). Keep the order in which ways out
   and changes of lanes are looked at: at equal times the first one stays. The number of the search goes up by one
   each time; when it runs over, the list is cleared once. The list grows to twice the graph's slots and does not
   shrink.
3. **Parts.** `begin` checks the ends as `route` does. `go_on` checks the revision and the slots, and takes entries
   until `nodes` is 0, the goal is closed or nothing is open. `route` is `begin` and one `go_on` without a bound.
4. **Nearest lane** as in D5. A chunk without lanes is passed over. The distance to a lane is worked out with the same
   operations as now, from the lane's own origin.
5. **Cars.** `TrafficFlow` keeps a planner. It is not in the hash. `LaneRouter` stays as it is and gains by the
   nearest lane; POP-30 gives it a planner.

**Tests.** In `euc_nav_build/tests/lane_routes.rs` unless said.

| Test | Shows | Control |
|---|---|---|
| `a_kept_planner_gives_the_same_routes` | 3,000 random pairs, one planner for all: `grid(12)`, `wide_grid(8)` and a town with buses. 50 m to right across; the same lane ahead and behind; no way there; costs with width, radius, congestion and red lights. Each equals `LaneGraph::route`, steps, points, `eta_s` and `cost_s` | *By hand*: do not raise the number of the search. Routes differ or are missing. And the digest of step 1 is the same as before |
| `a_route_in_parts_is_the_same` | 300 of them with 1, 7 and 600 nodes at a time: equal, and the nodes used add up to the same number | |
| `no_route_is_quicker` | 200 pairs on `grid(6)`: a plain search in the test without a bound for the way left, over the public API, finds the same `cost_s` within 1 ms | |
| `chunks_come_and_go` | 200 times a random chunk goes or comes, a route after each: as from a new planner. During a search: `LanesChanged`, and the next `route` is right. With a smaller graph and with an empty one: an error and no panic | *By hand*: leave out the check. It panics or gives a way through lanes that went |
| `the_nearest_lane_is_the_same` | 5,000 places against a loop over all lanes in the test: in streets, just between two lanes, at chunk corners, 20 km off; with and without a heading, for cars, buses and sidewalks; after chunks went and came, so that slots are not in the order of chunks | *By hand*: let the first of two equals win; and leave the reach out of the bound. Each fails |
| `src/lane_route.rs`: `the_number_of_a_search_runs_over` | Set to `u32::MAX - 1`: the next four routes are right | *By hand*: do not clear |
| `tests/lane_alloc.rs` | Once warm, `begin` and `go_on` up to the last part allocate nothing, and `nearest_lane` nothing. The last part allocates only the route that it gives | *By hand*: a new planner each time |

In `euc_population` every test passes unchanged, and the hashes of `the_same_with_workers` and of the bench's town
with trips are those from before the change, tick for tick (by hand). That is the best proof for the cars.

**Bench.** In `lane_routes.rs`, on `grid(45)`: 14,784 lanes.

| Entry | What | Today | Target | Limit |
|---|---|---|---|---|
| `euc_nav::bench_nearest_lane` | One call, 300 places in the streets | 0.10 ms | 0.01 ms | 0.02 ms |
| `euc_nav::bench_lane_route` | One route of 800 m, 300 pairs, one planner | 0.25 ms | 0.20 ms | 0.30 ms |

Print beside them: median, p95 and worst for 200 m, 800 m and 2 km, and the time for each node. From `bench_trips`
print the median and worst plan again (0.7 and 1.1 ms before; 0.2 to 0.35 for the median is my estimate).
`bench_trips`, `bench_traffic_vehicles` and `bench_minimal_traffic` are not slower than before by more than 5 %. If
the target for the route is missed, send me the figures; do not change the search to reach it.

**Settings.** None. **Goldens.** None.

**The rest.** The module spec gets `LanePlanner` in the API sketch, two budget rows, and a decision row: "A search of
lanes can go on in a later tick, and gives the route that a whole one gives | One long route may not take a tick's
budget | Tables for a better bound; a search from both ends". POP-23's limits (build spec, module spec, guide) get the
new time of a plan, and no longer name NAV-27. The guide needs no new page.

**Limits to write down.**

- A planner keeps about 64 bytes for each lane slot of the graph, up to twice that while the graph grows: about 1 MB for
  15,000 lanes. Keep one for each user, not one for each route.
- A route of 2 km in a grid still searches about 2,800 nodes, about 1 ms in one go. Take it in parts.
- `begin` and `go_on` must be given the same graph. A chunk that comes or goes ends the search.
- Congestion and red lights that change during a search count from then on.

**Not in it.** The virtual simulation (POP-30). Fewer nodes: tables, levels of roads, search from both ends. Routes on
jobs. Congestion (POP-20). Navmesh paths.

**Done when.** The tests pass and every control by hand fails as told; both digests and the hashes are the same; the
benches are under their targets; the usual gate passes.

**Review.** The Decision Maker, with the digests from before and after and the bench figures. No pictures.

**Built, and what differs.**

- The number of a search goes up by two. A node holds the number of the search that touched it, and one more once it
  is closed, so one field says both. A node has 24 bytes, two for each lane slot.
- The bounds of the chunks are a list of their own, not fields of the chunk: every call reads all of them, and beside
  each other they take 0.004 ms where the chunks themselves took 0.013.
- `tests/lane_alloc.rs` is in `euc_nav`, on a road made by hand. The run over is tested from
  the last number and from the one before it.
- `no_route_is_quicker`: the plain search enters each lane once from its beginning and once by a change, as a route
  always did, with the entry that is reached first. So no route was found to a place behind the start on the same piece of
  lane, unless a change of lanes led there (NAV-28 mends that); and a lane reached by a change is not tried again from
  another place.
- Digests of 3,000 routes (1,846 found, 19,141 steps) and 5,400 nearest lanes, and the hashes of the traffic with
  trips, are the same before and after.

Measured, 14,784 lanes, one core of the build container:

| | Before | After |
|---|---|---|
| Nearest lane, median | 0.10 ms | 0.0042 ms, p95 0.0049 |
| Route of 200 m | 0.10 ms | 0.012 ms, p95 0.035, worst 0.30 |
| Route of 800 m | 0.25 ms, p95 0.36, worst 0.51 | 0.13 ms, p95 0.22, worst 0.33 |
| Route of 2 km | 1.1 ms, p95 1.5, worst 1.7 | 0.92 ms, p95 1.4, worst 2.0 |
| A car's plan (`bench_trips`) | 0.67 ms, worst 1.1 | 0.18 ms, worst 0.5 |
| Virtual simulation, four trips of 800 m in a tick | 1.74 ms | 0.69 ms, worst 1.2 |
| Virtual simulation, four trips of 2 km in a tick | 4.6 ms, worst 6.0 | 3.4 ms, worst 4.6 (POP-30) |

A node takes 0.27 to 0.35 µs. The other traffic benches are as before.

### NAV-28 A lane route that comes back to its own lane

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-27 | review |

**Goal.** A place behind the start on the same lane has a route: round the block. Every route that is found today stays,
to the bit, or becomes quicker.

**Read first.** `reviews/pop20-nav28-ruling.md`, `reviews/nav27-review.md` (S3). `euc_nav/src/lane_route.rs`; in
`euc_nav_build` `tests/lane_routes.rs`; in `euc_population` `plan` and `plan_beside` in `src/trips.rs`.

**Change.**

| File | What |
|---|---|
| `euc_nav/src/lane_route.rs` | A node for the start |
| `euc_nav_build/tests/lane_routes.rs` | The tests below; `plain_search` |
| `euc_population/src/trips.rs`, `tests/trips.rs` | The comment of `plan_beside`; one test |
| Module specs of navigation and population, `docs/guide/traffic.md`, `progress.md` | The limit goes |

**API.** None changes.

**Steps.**
1. **On the old code** print a digest of NAV-27's 3,000 routes: for each its steps, `eta_s` and `cost_s` by their
   bits, or that there is none. Keep it as a file outside the repository.
2. **The fault first**: `behind_on_its_own_lane` below, red.
3. **The node.** The list has one more, after the goal's: `slots * 2 + 1`. `begin` puts the start there, with the slot
   of its lane in `Search`. One small function gives the slot of a node, and whether it was reached by a change: the
   start's is the start's lane, and it was not. `look_round` and `finish` use it in place of halving
   the node's number. Nothing else changes: not the order in which ways are looked at, nor how equals are treated.
4. **The digest again**, and compare each pair: the same bits; or a lesser `cost_s`; or a route where there was none.
   Anything else is a fault. Print how many of each.
5. **What is left without a route**: `why_there_is_none` below.
6. **Population.** `plan_beside` stays: a stop a little behind the car is still a stop here. Its comment loses NAV-28.

**Tests.** In `euc_nav_build/tests/lane_routes.rs` unless said.

| Test | Shows | By hand, must fail |
|---|---|---|
| `behind_on_its_own_lane` | `grid(6)`, 30 m back on the same lane, from every lane that has a way round: there is a route, its last step is on the first step's lane, its points go on without a gap (none over the longest step between two of a lane's points), `along_m` only grows, and a `LaneFollower` that is moved along it comes to the end without a jump back. 30 m ahead: still one step | The start in the node of its lane's beginning, as now |
| `no_route_is_quicker` (there) | Its plain search does not count the start as an entry of the lane; the rest stays. 200 pairs, and 200 more with the place behind the start | As above |
| `a_kept_planner_gives_the_same_routes`, `a_route_in_parts_is_the_same`, `chunks_come_and_go` (there) | As they are. The number of routes found goes up | |
| `why_there_is_none` | 300 of the pairs without a route in towns without the random costs of width and radius: a slow search in the test that may enter a lane again at any place where that is earlier along the lane. Print how many it finds that the planner does not. It asserts only that the planner finds none that the slow search does not | |
| `src/lane_route.rs`, `the_number_of_a_search_runs_over` (there) | As it is: the start's node is cleared too | |
| `euc_nav/tests/lane_alloc.rs` (there) | As it is | |
| `euc_population/tests/trips.rs`, `a_place_behind_the_car` | Alone in `grid(4)`, a place 60 m behind it in its own lane: it is there, with one plan, after four junctions or fewer, and has missed no turn | The old search: it wanders first |

In `euc_population` the hashes of towns without trips are those from before. Those with trips may change, and so may
virtual trips, which now go round the block and not straight there. Every assertion stays.

**Bench.** No entry. `bench_lane_route` and `bench_trips` within 5 %. Print for `grid(45)`, 300 places 30 m behind the
start: the time before (no route) and after, median and worst. And one search for a place that no way leads to: that is
the longest a car's plan can take.

**Settings, goldens, file formats, crate edges.** None.

**Limits to write down.**
- In place of the one that goes: "A lane that is reached by a change of lanes is not tried again from a place further
  back. So a place in it that is behind that change may have no route, or not the quickest", with the number that
  `why_there_is_none` printed.
- To find that there is no way takes a look at every lane that can be reached. Cars do not do that in parts.

**Not in it.** The mend for changes. U-turns. A car's plan in parts. If the search without a way takes over 2 ms, file
that as a package of population's.

**Done when.** The tests pass and the changes by hand fail as told; step 4 shows nothing but the three kinds; the hashes
without trips are those from before; the benches are as said; the usual gate passes.

**Review.** The Decision Maker, with the counts of steps 4 and 5 and the times. No pictures.

**Built, and what differs.**

- Of NAV-27's 3,000 routes 2,719 are the same to the bit, 31 are quicker, 248 are new, and 2 are others with
  the same `cost_s`: they come round to the lane beside the start's and can now change into its own one chunk earlier.
  Which of two such ways is given is the same on every run.
- `why_there_is_none`: of 300 pairs without a route none has one, so the second cause was not met.
- `a_place_behind_the_car` runs in blocks of 200 m, in a street of one lane. In one of 100 m no place on a street is
  both far enough from the junction for a car to plan and far enough from a place behind it, and in a street of two
  lanes the old search found a way by a change.
- Each change by hand makes its test fail. The hashes of towns without trips are those from before.

Measured in the town of 14,784 lanes, one core of the build container: 30 m behind the start 0.019 ms, worst 0.05 (6.1
ms before, to find none); to a place that no way leads to 6.3 ms, worst 7.6. Cars search in parts since POP-33.
`bench_lane_route` is as before.

### NAV-29 Streamed tiles rebuilt while the game runs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NAV-07, TERR-45 | todo |

**Scope.** Outline, filed by `reviews/terr45-ruling.md`; expand before starting. A streamed cell's nav tiles are as
they were cooked, so where a tree fell or a rock broke the hole stays. Bake the tiles around a change again on a job,
from what stands now, and swap them into `StreamedNavMesh`. NAV-10 then only has to say what destruction changed. To
settle: whether a tile comes from a cooked grid (`.mnavc`) or from terrain, colliders and `FoliageInstances::live`
again; how a cell that comes back, or a save, gets its changes in; what a data layer's swap does to a rebuilt tile;
and the budget for one tick.

### NAV-30 Crowds through narrow gaps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NAV-24 | review |

**Goal.** An agent of a `Crowd` walks through every gap that a path leads through, near its full speed. Walls beside
the way do not hold it. A wall ahead still brakes it.

**Read first.** `reviews/nav30-ruling.md`. In `euc_nav`: `src/crowd.rs` (the wall lines in `update_with`, `lp1` to
`lp3`, `steer`, `integrate`), `src/path.rs` (`corners`, `merge_start`, `optimise_visibility`), `walls_near` in
`src/query.rs`. `euc_nav_build/tests/dynamic.rs` and `tests/flow.rs`. The measurement in
`euc_terrain_cook/tests/foliage_nav.rs`.

**Change.**

| File | What |
|---|---|
| `euc_nav/src/crowd.rs` | The line of a wall, in a function of its own; the slack |
| `euc_nav/src/path.rs`, or `steer` in `crowd.rs` | What the 12 ticks show |
| `euc_nav_build/tests/narrow.rs` (new) | Gaps, walls in pieces, corners |
| `euc_nav_build/tests/flow.rs` | The second half of one test, if the count allows it |
| Module spec, `docs/guide/navigation-3d.md`, `progress.md` | See The rest |

**API.** None changes.

**Steps.**

1. **The faults first, on the old code:** `every_gap_with_a_way_is_walked` red, and the count over 20 starts (the
   ruling, "The two old tests").
2. **The line of a wall.** One function takes the wall, the wanted velocity, the horizon and the agent's other walls,
   and gives a line or none. Three lines keep clear of the wall: not up to it within the horizon, or past either end.
   The one that costs the wanted velocity least is taken. The first when they are equal.
3. **Ends that are none.** An end cannot be passed where another wall of the agent's list has an end within 0.02 m of
   it and leads to the other side of the line of sight to it. Such an end's line is taken only if the wanted velocity
   keeps it already by 0.01 m/s; else the wall has the lines that are left. Look for the other wall only when the end
   would be chosen: most walls are beside the way and never ask.
4. **The slack.** An agent may go at 0.1 m/s towards a wall that it is next to, or past the side of one. The comment
   says why: the mesh stops it there, and without it the walls of a gap leave no velocity that a float can hold.
5. **The corner that comes back.** Print the 12 ticks of `corridor_repairs_after_swap`, find the cause, mend it there.
   Steering goes on to the next corner only when the straight line to it is clear. The cause goes into **Built**.
6. **The old test,** by the count.
7. **Measurement, benches, texts, the wider checks.**

**Tests.** In `euc_nav_build/tests/narrow.rs` unless said.

| Test | What must hold | By hand, must fail |
|---|---|---|
| `every_gap_with_a_way_is_walked` | A wall with one gap, 0.9 to 1.6 m wide in steps of 0.05, at 0, 20 and 45 degrees to the voxels. Where `find_path` finds a way through: one agent is past it in at most 1.3 times the ticks of the open floor, and 20 agents all get past. At least 20 of the gaps have a way | The old line; the slack at 0 |
| `a_wall_in_pieces_brakes_as_one` | A `Direct` target 5 m behind a long wall, straight at the seam of two of its pieces, and at an inner corner. In the last half second before the wall the speed is within 0.2 m/s of that at the middle of one piece | Leave out step 3 |
| `a_post_is_passed` | A post 0.5 m wide in the way of a `Direct` target: the agent goes round it. Before, it stood there. If it already did not, say so | The old line |
| `off_a_wall_again` | Agents 0.0001, 0.001 and 0.02 m from a wall, long and short, each side: away from it at full speed after the time that their acceleration needs | Turn the end lines round |
| `a_corner_is_left_behind` | Corners at a tile's edge, in a tile and at the edge of a carved hole; 1.5, 3.5 and 7 m/s; 30 and 60 ticks a second: what is left of the way never grows by more than 0.02 m from tick to tick | Undo step 5 |
| `corridor_repairs_after_swap` (there) | As it is. At most 2 ticks | - |
| `a_goal_off_the_mesh_is_waited_for_where_it_left` (there) | By the count | Let a held goal be arrived at |
| `the_crowd_steps_the_same_at_any_worker_count` (there) | As it is | - |

**Measurement.** `measure_trees_in_the_navmesh` on the finished code, all five cells, beside the old figures: 95 %
arrive in at most twice the ticks of the empty cell, and 0 times inside. Two figures more for each cell: the share of
agents and ticks in which two agents overlap by more than 5 % of their radii, and the deepest overlap. On the old code
too. The share must not be more than 1.1 times the old one where the old crowd arrived (empty, forest, thick); in the
other two it is written down.

**Benches.** `bench_crowd_1000`, its three runs, before and after in turn, medians of at least 5: at most 5 % more.
The measurement's median step, which went from 0.45 to 0.51 ms in the full-size cell with the try, is written down. If
step 3 costs more than that, say what it costs without.

**Settings, goldens.** None. A golden with a crowd in it that moves is a stop: say which.

**The rest.** The module spec, "Crowds and local avoidance", point 3: a wall is a cone with three sides, and what an
end is. Implementation status, `progress.md`. In `docs/guide/navigation-3d.md`, "Many at once": a crowd goes through
any gap that the bake lets it through, one at a time where it is narrow; wider doors are quicker.

**Limits.**
- Two streams that meet in a gap for one still have to sort it out. Nobody gives way on purpose.
- An agent walks along a wall with nothing to spare: the mesh has its radius in it already.
- `SeparationOnly` and `None` look at no walls, as before.

**Not in it.** Queues and priority at doors. The packing around a goal. The cost of a rebuilt tile (NAV-31). Flyers.
New settings.

**Done when.** The tests hold and every control by hand has failed once; the measurement and the benches are inside
their limits and in **Built**; the cause of step 5 is written down;
`cargo run -p xtask -- ci --affected --test-jobs 4` passes.

**Review.** To the Decision Maker, with the count over 20 starts, the 12 ticks, the figures and what is different from
this text.

**If it grows past an M.** Step 5 with its test goes to a package of its own if its cause is in the baked mesh or in
`repair`. Then stop and tell me, since the old test must not be red on a branch that merges.

**Built, and what differs.** `wall_line` in `crowd.rs` is the line of one wall, with steps 2 to 4 as written.

- **A wall seen end on gives no line.** It is added to the text: the next piece of a wall that an agent walks along has
  both ends in one line of sight and no breadth to walk into. Without this rule step 3 braked everybody at each seam,
  and the thicker wood took 8,359 ticks in place of 3,430.
- **The corner that comes back had two causes, both in `path.rs`.** An agent passed the corner at a tile's edge 1.4 mm
  on the wrong side, into a polygon that its way touches only later. The corridor put the way back to its old polygon in
  front, and led round the corner again for 12 ticks. `PathCorridor::cut_across` now leaves that detour out where the
  polygon borders a later one of the way. By the review it cuts only over ground no dearer than what it leaves out
  (agents walked through mud that their way went round), and measures both ways to the goal or the next link (measured
  to the next polygon only, 5 of 300 ways through the yard grew). And an agent exactly on a tile's edge got a wrong
  next corner for one tick; the funnel now leaves out portals that the agent stands on.
- **`a_post_beside_the_way_does_not_brake` in place of `a_post_is_passed`.** An agent with a `Direct` target squarely
  behind a post stands before it, before and after: neither end is better than standing until it has begun to go round.
  A post beside the way no longer holds anybody.
- **Found on the way.** `FlowField::reach` counted a polygon twice when a tile had been swapped under a search that went
  on: a panic in a debug build, a spent budget in a release one. `settle_next` now says itself whether a polygon is new.
- **The old test.** In a press of 40 round a goal, one arrives within 60 and 600 ticks in 10 and 18 of 20 starts before,
  15 and 20 after. By the ruling's count the second half has agents with `CrowdLod::None` now, and over 30 arrive.
- **The controls** have all failed by hand: the old line, no slack, step 3 left out, the corridor's cut and the funnel's
  mend each left out, a cut over any ground, a held goal that can be arrived at (`a_goal_off_the_mesh...`). With the
  end lines turned round five tests fail, the gaps and the post among them, but not `off_a_wall_again`: nobody who
  walks away asks for an end. That one fails with the wall's own line turned round.

`measure_trees_in_the_navmesh`, before and after. The step is the median of one with 200 agents.

| Cell | 95 % there, ticks | Agents and ticks that overlap | Deepest | A step, ms |
|---|---|---|---|---|
| Empty | 2,169, 2,169 | 0, 0 | 0, 0 | 0.40, 0.43 |
| Forest | 2,868, 2,586 | 0.00 %, 0.01 % | 0.15 m, 0.15 m | 0.39, 0.40 |
| Thick | 4,000, 2,590 | 0.01 %, 0.22 % | 0.08 m, 0.35 m | 0.43, 0.47 |
| Thicker | never, 3,430 | 0.00 %, 0.50 % | 0.28 m, 0.30 m | 0.50, 0.60 |
| Thick, full size | never, 3,125 | 0.01 %, 0.49 % | 0.13 m, 0.22 m | 0.44, 0.52 |

Nobody was inside a tree. **The limit on overlaps is missed** in the forest and the thick cell. `reviews/nav30-review.md` accepts that:
the limit was 1.1 times next to nothing, from a crowd that hardly pressed. Two causes show in a model of a door, not
measured in the engine: avoidance picks a velocity that the acceleration cannot reach in the tick, and the side of a
wall is chosen before the neighbours are looked at. Both are for NAV-32. An overlap lasts 7 ticks (median, 25 at most).
200 agents at a door show the same. Both tables are single runs, which vary by a third:

| Door, m wide | 95 % through, ticks | Overlap | Deepest |
|---|---|---|---|
| 1.6 | never, 6,017 | 0.015 %, 0.098 % | 0.13 m, 0.23 m |
| 2 | never, 3,937 | 0.005 %, 0.175 % | 0.09 m, 0.22 m |
| 3 | 4,078, 2,309 | 0.162 %, 0.257 % | 0.16 m, 0.17 m |
| 4 | 2,164, 1,783 | 0.038 %, 0.151 % | 0.11 m, 0.17 m |
| 6 | 1,477, 1,384 | 0.000 %, 0.027 % | 0.03 m, 0.10 m |

`bench_crowd_1000`, medians of 11 in turn, before and after: 1.46 and 1.43 ms with 3 workers, 2.67 and 2.73 ms on one
thread, 3.59 and 3.56 ms with paths of their own. With the review's changes in, those are 3.29 and 3.32 ms (9 in turn).

### NAV-31 What a rebuilt tile costs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-05, TERR-45 | todo |

**Scope.** Outline, filed by `reviews/nav30-ruling.md`; expand before starting. At the default 32 m and 0.15 m voxels
a `TileCache` tile takes 5 to 12 ms to build again, on the build container. `TILE_REBUILD_COST_MS` says 1, so
`nav.rebuild_budget_ms` lets through about ten times what it promises, and `bench_tilecache_carve` measures tiles with
a seventh of the cells. Let the budget count cells, or what the last tiles took to build in work and not in time,
since a clock may not decide in a shared crate; give the bench the default bake; then see what of a rebuild is spent
where. To settle: what a tile over the whole budget does, and whether a rebuild without jobs should be split over
ticks.

### NAV-32 Agents that press do not run into each other

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NAV-30 | todo |

**Scope.** Outline, filed by `reviews/nav30-review.md`; expand before starting. In a crowd that presses through a door
or a wood, up to 0.5 % of agents and ticks overlap by over 5 % of their radii, 0.35 m at the deepest. A model of a
door names two causes. Avoidance picks a velocity that the agent's acceleration cannot reach in the tick; and
`wall_line` chooses the side of a wall by the wanted velocity alone, so that at times no way is left that keeps clear
of the neighbours too. First measure both in the engine, over 20 starts for each door of 2 to 6 m and in the woods of
`measure_trees_in_the_navmesh`. Then: choose the sides again, by what the neighbours alone leave, when the first
choice leaves no way; and let avoidance know what can be reached, or let an agent brake harder than it speeds up. To
settle: which of the two, what it does to how a walk looks, and a limit on the mean of 20 starts. Not dearer than 5 %
in `bench_crowd_1000`. Among walls and mud, 362 of 64,000 agents with a path of their own never got within 3 m of
their goal in 40 s, before NAV-35, 36 and 38: `measure_a_press_at_the_mud` counts them.

### NAV-33 Short cuts keep off dear ground

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-30 | review |

**Why.** `PathCorridor::optimise_visibility` takes a straight line when nothing blocks it, and does not look at what
the ground on it costs. So an agent of a `Crowd` with a path of its own walks through mud that its search went round.
On random floors with mud at five times the cost, a quarter of the walks cost over 1.15 times their plan, and a few
agents stood at a corner of the mud for ever.

**What.** All in `euc_nav/src/path.rs`.

1. **One measure.** What a way costs is its metres, height included, times the cost of the ground there, over the
   polygons that it crosses in order. Along an edge that several of them share, it is on the cheapest, however many
   polygons of the corridor lie between. A part of the way that ends on a polygon or its edge may run up to 0.02 m
   beside it; one that leaves it may not.
2. **No dearer.** One function says it for all three rules below: the new way costs at most 1.001 times the old one,
   and at most 0.05 more. The second limit is for long ways: a thousandth of a kilometre is a metre.
3. **The line at sight** (`optimise_visibility`). It is taken when all its ground is as cheap as the cheapest that it
   replaces; that needs no measuring. Otherwise it is taken when it is no dearer than the string-pulled way that it
   replaces, up to the same point.
4. **The start of the corridor** (`merge_start`). An agent that touches a later polygon of its way drops what lies
   between. When something dropped is cheaper than what it enters, both ways are priced, up to the goal or the next
   link's start, and the jump is made only when it is no dearer. Otherwise the polygons that it went through are put
   in front of the old way.
5. **The cut past a corner** (`cut_across`, NAV-30) is made when it is no dearer, up to the same end. This takes the
   place of "shorter, and over no dearer ground". A tie is cut, since it leaves the shorter corridor.

On ground of one cost, 3 and 4 never measure and do what they did before. 5 differs there by ties only.

**Tests.** In `euc_nav_build/tests/narrow.rs`.

| Test | What must hold | By hand, must fail |
|---|---|---|
| `a_short_cut_keeps_off_dear_ground` | Mud between the start and the goal, tiles of 16 and 32 m: one agent, and 40 followers of a field, all get there and are never 0.8 m deep in it. Followers on the 32 m tile are left out (NAV-35) | The old line at sight |
| `a_walk_costs_what_its_plan_does` | 12 floors with 8 patches of mud, lone agents at 1.5 and 3.5 m/s: everyone arrives, at most 1 walk in 30 costs over 1.15 times its plan, none over 2, the mean is at most 1, and a corridor never holds over 6 polygons more than its plan | The old `path.rs` |
| `a_short_cut_over_dear_ground_is_taken_where_it_pays` | A way round mud, then the line over it: taken where the mud costs 1.2, not where it costs 5 | A ban on any dear ground |
| `grazing_the_mud_of_the_goal_does_not_lead_through_it` | Two walks along the edge of the mud that their goal lies in: at most 1.1 times the plan | Step 4; the look at later polygons in step 1 |
| `a_way_round_mud_keeps_its_link` | The way goes round a mud to a link that starts in it. The agent grazes the mud, and the corridor still has the link, in its direction, until the agent takes it. It gets to the goal | A jump past the polygon where the link starts |
| `many_ways_only_get_shorter`, `a_corner_is_left_behind`, `a_cut_keeps_off_dear_ground` (there) | As they are | - |

**Measurement.** Walked cost against planned cost on the random floors, old and new: median, 90 %, 99 %, worst, and
how many never arrive. At 1.5 and 3.5 m/s, with 30 and 60 ticks a second, over several seeds of which only one was
used to tune. `bench_crowd_1000` with paths of their own, before and after in turn: at most 5 % more.

**The rest.** The module spec's Implementation status and `progress.md`. In `docs/guide/navigation-3d.md`, one
sentence: agents go round ground that costs more, except where the way over it costs less.

**Limits.**
- An agent passes a corner a little too wide and pays for some mud there: about 1 walk in 250 costs over 1.15 times
  its plan.
- At 7 m/s an agent ran past its goal and came back, mud or not. NAV-36 mends that.
- A crowd that keeps clear of each other pushes its members into mud. Avoidance knows walls, not costs.

**Not in it.** Flow fields. The search's own way, which goes by the middles of the edges between polygons. Costs in
avoidance. New settings.

**Built, and what differs.** As written, with these points.

- **How the first draft fell short.** It had steps 3 and 5 only, and some agents still swung at a corner of the mud for
  ever, or went straight through the mud that their goal lay in. Two causes: `merge_start` jumped to the last polygon
  of its way that the agent touched (step 4), and the cost looked one polygon ahead for cheaper ground, so that a way
  along the edge of two polygons of mud counted as mud (step 1). A cut asked for in `Crowd::steer` near a corner hid
  the first, and is not needed.
- **Step 1 looks up to eight polygons further on,** and not past a polygon that lies over 1 m above or below the way:
  that one is on another storey. It does not stop at the first polygon that the way has left behind. With that rule one
  walk went round mud that lay beside a road and paid 2.4 times its plan.
- **The way put back in front** in step 4 starts at the last polygon that the agent reached in its turn, so an agent
  that steps in and out of the mud never walks a loop.
- **`a_way_round_mud_keeps_its_link`** guards the link. It does not tell step 4 from the old jump: in 1,034 walks over
  random mud to a link's start, both gave the same costs. The search goes into the mud by a nearer edge there.
- **Followers go straight only over the cheapest ground that their filter allows anywhere** (`sees`), not the cheapest on
  the map. With a road at 0.5 they never go straight over plain ground. That is safe, and as it was.
- **By hand**, each fails its test: the old `path.rs` (the first two), step 4 left out, and the look at later polygons
  cut to one (both `grazing_the_mud...`).

Walked cost against planned cost, lone agents on floors of 48 by 48 m with 8 patches of mud at five times the cost, tiles
of 16 and 48 m, 30 and 60 ticks a second. Seed 5 was used to tune, 11 and 23 were not.

| | Walks | Never there | Over 1.15 | Mean | 99 % | Worst |
|---|---|---|---|---|---|---|
| Before, 1.5 m/s, seed 11 | 2,942 | 24 | 952 | 1.24 | 2.81 | 3.30 |
| Before, 3.5 m/s, seed 11 | 2,942 | 4 | 912 | 1.23 | 2.80 | 3.25 |
| After, 1.5 m/s, seed 11 | 2,942 | 0 | 6 | 0.98 | 1.01 | 1.56 |
| After, 3.5 m/s, seed 11 | 2,942 | 0 | 16 | 0.99 | 1.11 | 1.64 |
| After, both, seeds 5, 11 and 23 | 17,736 | 0 | 72 | 0.99 | 1.15 | 2.23 |

The worst is no fault of the walk: the search's own way runs 0.06 m inside the mud there, and the plan is counted with
0.1 m to spare. On the floors of `a_short_cut_keeps_off_dear_ground` an agent is never over 0.06 m deep in the mud, where
the old code went 1.9 m deep and more. At 7 m/s two walks in three are over 1.15, and 875 of 1,471 where the mud costs
nothing extra: NAV-36.

`bench_crowd_1000` with paths of their own, before and after in turn: 3.86 and 3.88 ms (means of 10 before the second
review), 3.91 and 3.99 ms (means of 6 after it, with one slow run). Reviews: `reviews/nav33-review.md` and
`reviews/nav33-review2.md`.

### NAV-34 No floor inside a solid

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-05 | todo |

**Why.** A closed solid whose underside is below the ground, baked as triangles, leaves walkable floor inside it when it
is wider than the erosion takes away. A path never gets there, but "the nearest point on the mesh" can.

**What.** Decide with a ruling between two ways: the space inside a closed solid is marked solid when `PhysicsSource`
gives its triangles, or islands that no start point reaches are left out of the bake.

**Tests.** A box of 1 to 4 m a side, 3 m high, with its underside at 0, −0.05, −0.3 and −0.6 m: no polygon inside. A
room with a door and a cellar with stairs keep their floors. No golden moves, or each one that does is named.

**Not in it.** Obstacles: they are cut out whatever the ground does.

### NAV-35 Out of dear ground by the short way

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-33 | review |

**Why.** A follower of a flow field that stands just inside a large mud polygon was led on through it, or went to and
fro at its edge for ever: 50 of 6,400 followers on random floors, with avoidance off. There are two causes.
`FlowField::hop` counted from the agent to the middle of each edge between polygons, and the middle of a long edge can
be far off, at the mud's price. And the field counts by the middles while the agent walks by the corners, so the field
could lead out to the road and straight back through the same mud.

**What.**

1. **Show both faults in tests first,** on the old code.
2. **Count to where the agent would cross** (`hop`). For the polygon that the agent stands on, and into cheaper ground
   only: the smaller of the old price, and the way to the nearest point of the edge at this ground's price and from
   there to its middle at the cheaper one. The field itself does not change, and the edge's ends are read from the
   mesh.
3. **Cut a way that comes back** (`aim`). When the first step leaves dearer ground, the cut of NAV-33 is asked for
   over the look ahead, up to its end or the next link's start. It is one function for both, `cut_back` in `path.rs`.
   It also takes out a loop that comes back to the first polygon itself.

On ground of one cost nothing changes.

**Tests.** In `euc_nav_build/tests/narrow.rs`.

| Test | What must hold | By hand, must fail |
|---|---|---|
| `a_short_cut_keeps_off_dear_ground` (there) | With 40 followers on the 32 m tile too | Step 2 left out |
| `followers_keep_to_the_edge_of_the_mud_they_graze` | Followers set 0.02, 0.1 and 0.5 m inside each side of a large mud polygon arrive, and are never over 0.8 m deeper than they began | Step 2 left out |
| `no_follower_goes_to_and_fro` | Four small floors on which followers swung for ever, two for each cause: all arrive | Step 2 left out; step 3 left out |
| The flow field's own tests, `the_crowd_steps_the_same_at_any_worker_count` | As they are | - |

`bench_crowd_1000` on a shared field: at most 5 % more. A golden with followers in it that moves is a stop: say which.

**Not in it.** How the search and the field cross polygons on their way, which is by the middles of the edges.
Splitting large polygons in the bake. Avoidance that knows costs.

**Built, and what differs.** As written, with these points.

- **Two causes, not one.** The outline knew the first only. With both steps 0 of 6,400 followers are stuck, 50 before.
  Step 2 alone leaves 32, step 3 alone 11. That is 40 random maps with 40 followers each, four pairs of seed and
  speed, `CrowdLod::None`. Four fresh pairs: 0. With avoidance on: 0.
- **It did not merge alone.** Over the same 6,400 walks, by the mesh's own areas, the followers' sum was 226,064 before
  and 226,969 after: 100 walks dearer by over 1.15, 81 cheaper, the worst 2.83. The agents took the right way, but
  walked along just inside the edge of the mud. NAV-38 takes the sum to 211,989, and both merge together.
- **Walked against planned cost** is 1.003 to 1.006 in the mean. The plan has the same fault at the mud's edge, so
  this does not show it.
- **Own paths share `cut_back`** and with it the case of a loop. NAV-33's floors, seed 11, 1,600 walks: none changed.
- **By hand**, all three tests fail on the old code and with step 2 left out, and `no_follower_goes_to_and_fro` with
  step 3 left out.
- **Bench:** with NAV-38, where its figures are.

Review: `reviews/nav35-review.md`.

### NAV-36 A fast agent brakes in time for its goal

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-30 | review |

**Why.** `toward` in `crowd.rs` slows an agent down over the last two radii before its goal, 0.8 m by default,
whatever its speed. With 10 m/s² an agent at 7 m/s needs 2.45 m to stop. So it runs 1.74 m past its goal and comes
back, and at 10 m/s 4.33 m. On bare floors, 875 of 1,471 walks at 7 m/s were over 1.15 times as long as their plan.

**What.**

1. **Show it in a test first.**
2. **The speed before a goal** is also at most what the agent can still brake from: the root of 2 x 0.8 x its
   acceleration x the distance that is left. The smaller of this and today's rule counts, so a slow agent walks as
   before. It holds for a path's goal, a `Direct` target and a follower's goal, which all go through `toward`.
3. **A goal that runs away** is braked for less: its speed away from the agent is added to the root. Each agent keeps
   how fast its point goal moves (`GoalPace`): how far it went since it was last seen to move, over that time. It is
   nothing when the goal had stood for over 1.05 s, when it went faster than twice the agent, and when it has not
   moved for the longer of 0.25 s and 1.5 times its last interval.

**Tests.** In `euc_nav_build/tests/goals.rs`, at 30 and 60 ticks a second.

| Test | What must hold | By hand, must fail |
|---|---|---|
| `a_fast_agent_stops_at_its_goal` | At 1.5, 3.5, 7 and 10 m/s, by a path, straight at it and on a shared field: nobody gets over 0.1 m past the arrive radius, and the walk is at most 1.03 times the way | The old rule |
| `a_chaser_keeps_up_with_what_it_chases` | A goal that runs round a circle, set every tick, every 6, 2 and 14 in turn, and every 60: the gap is at most 0.1 m more than by the old rule, as a figure for each case. When the goal stands, the chaser comes to it | The goal's speed left out; the 0.25 s left out |
| `a_goal_that_ran_and_stands_is_braked_for` | Nobody runs past a goal that stood still in time | The speed is never forgotten |

At 1.5 and 3.5 m/s a crowd walks bit for bit as before at the default acceleration. The random floors of NAV-33 at 7
m/s, before and after, are written down. `bench_crowd_1000`: at most 5 % more.

**Limits.**
- A goal that stops dead is run past by who is close behind it, as before.
- A goal that the game sets less often than about once a second is braked for as if it stood each time.
- A way given corner by corner as `Direct` targets is braked for at each corner. Use a path.

**Not in it.** Braking before corners (NAV-37).

**Built, and what differs.** As written, with these points.

- **The first draft of step 3** ran after a goal at full speed only from farther off than it could brake from. That
  made a chaser hang back: 1.46 m behind a goal at 5 m/s where it had been 0.50 m, and 2.42 m behind one at 6.5 m/s
  where it had been 0.64 m. With the goal's own speed every gap is the old one to about 0.01 m, also when the game
  sets the goal after 2 and 14 ticks in turn, or once a second.
- **On a bare line of 30 m,** before: 1.74 m past the goal and 1.17 times the way at 7 m/s, 4.33 m and 1.80 times at 10
  m/s. Now nobody gets past the arrive radius, at 1.002 times the way.
- **At 1.5 and 3.5 m/s** crowds of 20 and of 60 agents walk bit for bit as before, at 30 and 60 ticks a second.
- **The random floors of NAV-33 at 7 m/s,** seed 11, 30 and 60 ticks: 982 and 959 of 1,471 walks were over 1.15 times
  their plan, now 161 and 158; the mean went from 1.31 to 1.06, and nobody is stuck. Taken before the 1.05 s and the
  0.25 s of step 3. What is left is corners taken wide: a wall's end costs 1.19 times the way at 7 m/s and 1.49 at 10
  (NAV-37).
- **A goal that stops dead while it is chased** is run past as before: 0.78 m at 7 m/s behind a goal at 6.5 m/s.
- **By hand** the old rule fails the first test, the goal's speed left out the second, and a speed that is never
  forgotten the third.

`bench_crowd_1000`: with NAV-38. Review: `reviews/nav36-review.md`.

### NAV-37 A fast agent slows down for a corner

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-35, NAV-36, NAV-38 | todo |

**Scope.** Outline, filed by `reviews/nav36-review.md`; expand before starting. An agent goes to each corner of its
way at full speed and turns there. At 7 m/s and 10 m/s² it goes up to 3 m wide: 161 of 1,471 walks on random floors
are over 1.15 times their plan, and a wall's end costs 1.19 times the way, 1.49 at 10 m/s. A model of one corner says
that slowing down to 3.5 m/s is shorter and no slower. To settle: the speed for a corner, by its angle, the
acceleration and how wide is allowed; two corners close together; followers, who know only their next corner; what it
does in a press at a door; the step out of dear ground (NAV-38), which is a sharp corner too: a strip of road 0.1 m
wide is run over by 0.6 m at 3.5 m/s, and a follower at 7 m/s whose goal lies to the side of the edge ran 2.1 m wide.
Nothing changes at 3.5 m/s and the default acceleration. Measure the time to the goal beside the way, and not the way
alone.

### NAV-38 An agent in dear ground steps out first

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-35 | review |

**Why.** An agent just inside the edge of dear ground went straight to the next corner of its way. When that corner
lies on the same edge, it walked along inside the mud to it: 15 m from 0.1 m inside, which cost 103 where stepping out
first costs 43. Agents with a path of their own and followers of a field both did it. The prices disagreed too:
`FlowField::hop` counted a step out that nobody walked, and `way_cost` counted the walk inside.

**What.**

1. **Show it in a test first,** for both kinds of agent.
2. **One function for the first stretch** (`step_out` in `path.rs`). When the agent's polygon is dearer than the next
   one, and the step between them is no link: the nearest point of their shared edge, if going there and then on to
   the next corner costs less than going straight to that corner.
3. **Both steer by it:** `steer` and `aim`, for followers after the cut of NAV-35. The aim is 0.1 m past the edge, so
   that the agent crosses it and does not stop beside it. Where the cheap ground is narrower than that, the agent aims
   again once it is on it. Nobody steps out within the arrive radius of its goal, and who steps out just before its
   goal already brakes for it. An agent that is held up by others does not step out: one that has gone at under
   half the speed it wants for the longer of 0.3 s and three quarters of its speed over its acceleration. It goes
   straight to its corner. A press gets loose by those who go round it on the mud.
4. **All are priced by it:** `way_cost` counts the same first stretch and pulls the string again from there, so that
   `merge_start`, `cut_back` and the line at sight compare what is walked.
5. **The search's first step** (`Search::expand`) is priced as in `hop`: out of dear ground by the nearest point of
   the edge and then along it, or to its middle, whichever is cheaper. The cost that `find_path` and `PathCostQuery`
   give from a start in dear ground falls by this.
6. **In `cost_along`** the way stays on its own polygon while it lasts, and a later one that is cheaper gives the end
   and the price only. It looks 8 polygons past the furthest that it has touched.

On ground of one cost nothing changes.

**Tests.** In `euc_nav_build/tests/narrow.rs`. Each for an agent with its own path and for a follower.

| Test | What must hold | By hand, must fail |
|---|---|---|
| `an_agent_steps_out_of_the_mud_first` | The mud of NAV-35 and the goal (29, 6), by the mesh's own areas, without an allowance at the edge. From (10.10, 5) the walk costs at most 50, from (10.50, 5) 52, from (12, 19.90) 31, from (20, 19.50) 24. An own path walks at most 0.5 m more in the mud than it stood deep in it, a follower 0.4 m and 0.8 m for each corner that it passes. Either comes into the mud again at most once a corner, an own path no deeper than 0.1 m, a follower 0.35 m. At 1.5 and 3.5 m/s, 30 and 60 ticks a second | The step out left out; the search's first step left out |
| `a_slow_starter_steps_out_of_the_mud` | From (10.50, 5) at 3.5 m/s with 2 m/s²: the walk costs at most 55, with at most 0.65 m in the mud, a follower 1.1 m | 0.3 s for everybody |
| `a_step_out_brakes_for_the_goal_behind_it` | At 7 m/s, with the goal 0.6 m past the edge: under 0.5 m past it, and it arrives. For an own path and a follower | The braking left out |
| `mud_is_crossed_where_that_pays` | Narrow mud, the agent just inside its far side from the goal: it goes through. Ground that costs 1.2: it leaves on its straight way | A step out without a price |
| `no_follower_goes_to_and_fro` (there) | As it is | The aim on the edge, and not past it |
| `a_walk_costs_what_its_plan_does`, `grazing_the_mud_of_the_goal_does_not_lead_through_it`, `a_way_round_mud_keeps_its_link` (there) | As they are | - |

**Measurement.** On the random floors of NAV-33 and NAV-35, by the mesh's own areas: the walked cost of each agent
after against before, as sums, with how many are over 1.15 times dearer or cheaper. The sum must fall for both kinds
and nobody is stuck. The same with walls on the floors, with avoidance off and on. `bench_crowd_1000` with own paths
and on a field: at most 5 % more.

**Limits.**
- A follower cuts each corner of the mud that it passes, by up to 0.3 m and for up to 1 m. The field counts by the
  middles of the edges and leads over the corner. It did so before.
- A strip of cheap ground that is narrower than an agent needs to stop, 0.6 m at 3.5 m/s, is run over (NAV-37).
- A game that walks a pawn by `PathCorridor::corners` itself gets no step out. Only `Crowd` does it.

**Not in it.** The search's and the field's way by the middles of the edges, after the first step. The best angle at
which to leave: straight out is within a few hundredths of it at a cost of 5. Avoidance that knows costs. Slowing down
for the turn (NAV-37).

**Built, and what differs.** As written, with these points.

- **No exemption at the edge.** The outline had 0.02 m within which an agent counts as out. It would have stayed in
  the mud there. The gain goes to nothing at the edge by itself.
- **The search's first step** was not in the outline. Without it an own path from (20, 19.50) costs 28.2, where the
  best way is about 20. `NavHierarchy` searches from each of its nodes, so its costs fall by this at each node in dear
  ground.
- **Who is held up does not step out.** This was not in the outline either. With walls, mud and avoidance on, the step
  out made more jams: in a narrow gap the agents that were pushed on to the mud all turned back to the road and stood
  against those who came the other way. 40 agents at 3.5 m/s on each of 40 maps a seed; a jam is an agent that never
  came within 3 m of its goal in 40 s:

| | Seeds | Walks | NAV-33 | Now | Difference a seed, standard error |
|---|---|---|---|---|---|
| Own paths, without this rule | 1 to 40 | 64,000 | 362 | 532 | +4.25, 1.07 |
| Own paths | 1 to 40 | 64,000 | 362 | 331 | -0.78, 0.82 |
| Followers | 1 to 20 | 32,000 | 220 | 245 | +1.25, 1.29 |
| Followers | 1 to 40 | 64,000 | 383 | 439 | +1.40, 0.90 |

  The last row is within two standard errors, so it shows no harm, but it does not rule a small one out.

  Over 20 of these seeds, own paths: 181 on NAV-33, 181 with NAV-36 and with NAV-35, 172 with the prices of this
  package only, 255 with its steering too. Seeds 21 to 40 were not used to choose the rule. Without the 0.3 s there
  were fewer jams still, 137, but a follower with avoidance off went to and fro for ever, and a walk from rest cost
  more. A single press is too chaotic for a test, so `measure_a_press_at_the_mud` prints the figures and asserts
  nothing (`EUC_SEEDS=40`, with `--ignored`).
- **Followers cut the mud's corners** and so have their own limits in the test: 0.85 to 1.02 m in the mud for each
  corner, 0.05 to 0.29 m deep. Own paths are at most 0.12 m over the way out, and come in again at most 0.04 m deep.

| Start | Best way, about | Own path | Follower |
|---|---|---|---|
| (10.10, 5) | 43 | 43.3 to 43.8 | 47.7 to 49.4 |
| (10.50, 5) | 45 | 45.0 to 46.1 | 49.9 to 51.8 |
| (12, 19.90) | 26 | 26.3 to 26.6 | 29.2 to 30.1 |
| (20, 19.50) | 20 | 20.3 to 21.0 | 23.1 to 23.8 |

  Random floors of 48 m with 8 patches of mud, avoidance off, by the mesh's own areas. "Before" is NAV-33. Who was
  stuck before is not in the sums. The first two rows were taken before the rule for who is held up, the braking for a
  goal behind the edge and the arriving from the mud; the others on the code with them.

| | Walks | Sum before | Sum now | Stuck before, now |
|---|---|---|---|---|
| Followers, four pairs of seed and speed | 6,400 | 226,064 | 211,989 | 50, 0 |
| Own paths, 3.5 m/s, seeds 5, 11 and 23 | 4,800 | 170,259 | 163,801 | 0, 0 |
| Followers, seed 23 | 1,600 | 56,115 | 53,175 | 6, 0 |
| Own paths, seed 23 | 1,600 | 54,806 | 52,742 | 0, 0 |
| Followers, 12 boxes as well, seed 5 | 1,600 | 56,118 | 54,542 | 1, 0 |
| Own paths, 12 boxes as well, seed 5 | 1,600 | 53,246 | 51,421 | 0, 0 |

  In the first row 614 walks are over 1.15 times cheaper and 13 dearer, in the second 305 and 6. With NAV-35 alone the
  first row's sum was 226,969.
- **The two worst walks.** A follower, 23.7 to 42.6: the field counts by the middles of the edges and prices the cheap
  way, a strip between two muds, too high. Before, a long edge's middle priced the bad way out by luck. An own path,
  26.7 to 42.8: two muds lie 0.1 m apart, and the agent steps out into the strip at 3.5 m/s and runs 0.6 m into the
  other.
- **A step out brakes for a goal behind it.** At 7 m/s, with the goal 0.6 m past the edge, 0.05 m past it at most;
  1.80 and 1.84 m with the braking left out. A follower whose goal lies well to the side still ran 2.1 m wide
  (NAV-37).
- **Time to the goal,** median, before and after: followers 7.83 and 7.96 s, with boxes 8.07 and 8.12; own paths 7.76
  and 7.83, with boxes 7.71 and 7.78.
- **By hand** each control in the table fails its test. The narrow mud alone did not show a step out without a price,
  so the ground at 1.2 was added.
- **`bench_crowd_1000`,** 10 runs in turn, against the state before NAV-33, NAV-35, NAV-36 and NAV-38: a shared field
  on one thread 3.078 and 3.127 ms (+1.6 %), own paths 3.913 and 3.979 ms (+1.7 %). On all threads the runs spread by
  0.4 ms and more, too much to compare.
- **A slow starter.** With 0.3 s for everybody an agent with 2 m/s² counted as held up while it set off: 0.77 m in the
  mud for an own path and 1.21 m for a follower, now 0.53 and 0.98 m.

Reviews: `reviews/nav38-review.md` and `reviews/nav38-review2.md`.

## Module rules for implementers

1. Bakes and queries are deterministic; no iteration over hash order.
2. Nav is a derived artifact: validated by machine (`nav.validate`), never hand-tuned.
3. Learned costs plug in behind `QueryFilter`, never replacing geometry.
