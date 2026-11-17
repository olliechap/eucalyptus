# Navigation build spec (`euc_nav`)

| | |
|---|---|
| Module spec | [game-ai/navigation.md](../../modules/game-ai/navigation.md) |
| Crates | `euc_nav` (runtime), `euc_nav_build` (generator) |
| Level now | v1 in Rust (no Recast wrapper), further along than the module spec's status says |
| Next level | determinism fix (M0), status, geometry sources and settings (M1), links and dynamic obstacles for the slice's bots (P3a), lane graphs (P4), v2 (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `euc_nav` (5,557 lines, 13 tests): tiles with BV-trees, `NavMesh` queries (`nearest_poly`,
  `find_path` with funnel, `raycast`, `random_point`, `may_reach`, `area_at`), `PathRequests` with
  priorities and budgets, `Crowd` with ORCA and LOD, links, debug lines, `.mnav` format.
- Grid paths (NAV-14, review): `grid.rs` has `find_grid_path`, A* over 2D cells with costs from a
  closure and an expansion budget, and `smooth_grid_path` over the caller's sight test.
- `euc_nav_build` (3,469 lines, 12 tests): rasterise, regions, contours, poly mesh, detail mesh,
  auto links, `TileCache` with obstacles, test maps.
- The module spec's status still says the crate split, regions, contours, detail mesh, BV-tree,
  links, raycasts, sliced queries and crowds are not built. They are (BUILD-03 refreshes it).
- Determinism hazards (RFC-002): `HashMap`/`HashSet` in `crowd.rs`, `mesh.rs`, `path.rs`,
  `query.rs` and `euc_nav_build/src/polymesh.rs`; `Instant::now` in `requests.rs` for the time budget.
- Geometry sources: `NavGeometrySource`, `NavInput::gather` and `PhysicsSource` over physics
  colliders, behind the default `physics` feature (NAV-02, review).
  `HeightGrid` is a source over a plain grid of heights with an area per quad, which terrain's
  nav export fills (TERR-11, review).
- Settings and agent surface (NAV-03, review): `NavSettings::from_values` reads the build, query and
  crowd keys, `Crowd::assign_lods` sets each agent's LOD from `nav.crowd_lod_distances` and runs
  reduced and separation-only avoidance at a lower cadence, and `euc_engine_mcp` has `nav_bake`,
  `nav_find_path`, `nav_dump_tiles` and `nav_validate` over a session's physics colliders.
- Links (NAV-04, review): auto mantles beside drops and jumps (`links.rs`), ladders from
  `NavLadder`s and tagged colliders (`ladders.rs`), gated doors, and per-kind `LinkCosts` from the
  agent profile that the search and the crowd's link timing read; tests in
  `euc_nav_build/tests/links.rs`.
- Dynamic obstacles and area marking (NAV-05, review): `move_obstacle`, `add_area`, budgeted
  `TileCache::rebuild` on jobs with whole-batch swaps, `PathCorridor::repair` and in-place crowd
  repair; tests in `euc_nav_build/tests/dynamic.rs`.
- Bounded path cost (NAV-12, review): `PathCostQuery` with node and cost limits, an exact
  expansion count and reused buffers, for behaviour's position queries.
- **Missing:** hierarchical paths, lane and sidewalk graphs, flow fields, flight and water, a
  renderer path for the debug draws. Settings: 19 keys, 10 live (`flowfield_min_agents` and the
  debug draws are not).

## Work packages

### NAV-01 Deterministic containers and budgets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | S | — | review |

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

### NAV-02 Geometry sources for the builder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** A `NavGeometrySource` trait lets physics colliders, cooked meshes and (later) terrain tiles
feed `NavInput` without the builder knowing their types, so a level's nav bakes from what it collides
with.

**API.** `pub trait NavGeometrySource { fn triangles(&self, bounds: Aabb, out: &mut NavGeometry); fn areas(&self, bounds: Aabb, out: &mut Vec<AreaVolume>); }`
plus an implementation over `euc_physics::SceneQuery` colliders in a small adapter (feature or a
function in the game layer, whichever keeps layers clean).

**Tests.** `physics_source_bakes_same_as_triangles` on a test map.

**Done when.** `cargo test -p euc_nav_build`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** `euc_nav_build` does not depend on physics unless the layer map allows it.

### NAV-03 Settings and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | NAV-01 | review |

**Goal.** The `nav.*` keys the code already has fields for (`orca_max_neighbours`, budgets, crowd
LOD) are read and live, and `nav.*` tools query paths, dump tiles and validate a bake
(`nav.validate`).

**Tests.** Settings tests; contract tests.

**Done when.** `cargo test -p euc_nav -p euc_engine_mcp`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Keys for unbuilt features stay without `live`.

### NAV-04 Mantles, ladders and doors

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NAV-02 | review |

**Goal.** Auto-generated and authored links for mantles, drops and ladders, door and gate states that
open and close links, and traversal events that gameplay animates, so bots use the slice's level
like players.

**Tests.** `bot_path_uses_ladder` on a test map; `closed_gate_blocks_path`; traversal events in order.

**Done when.** `cargo test -p euc_nav -p euc_nav_build`; `cargo run -p xtask -- ci`.

**Review.** Link costs come from the agent profile, not constants.

### NAV-05 Dynamic obstacles and area marking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | NAV-02 | review |

**Goal.** Moving crates, vehicles parked mid-level and closed shutters carve the tile cache at run
time with batched dirty regions and atomic tile swaps, and paths in flight repair their corridors.

**Tests.** `obstacle_carves_and_restores`, `corridor_repairs_after_swap`; rebuild budget row.

**Done when.** `cargo test -p euc_nav -p euc_nav_build`; `cargo run -p xtask -- ci`.

**Review.** Rebuilds run on jobs; queries never see a half-built tile.

### NAV-06 Lane graphs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-07 | todo |

**Scope.** Lane graphs cooked from terrain's road splines, routing and a pure-pursuit helper. Gate:
lane golden; P4 traffic with zero lane departures.

**Spec.** Task slicing step 9.

### NAV-07 Terrain and world partition tiles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NAV-02, WPART-06 | todo |

**Scope.** Nav tiles as a world partition payload kind, stitched as cells stream.

**Spec.** World partition payload kinds; Task slicing step 7.

### NAV-08 Hierarchical pathfinding

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | NAV-07 | todo |

**Scope.** Two-level cluster graphs with incremental updates. Gate: optimality property test;
long-path budget.

**Spec.** Task slicing step 8.

### NAV-09 Sidewalks, crowd LOD and flow fields

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | NAV-08, PROC-13 | todo |

**Scope.** Sidewalk graphs from city layouts, SoA ORCA with LOD, flow fields. Gate: P5 city soak.

**Spec.** Task slicing steps 9 and 10.

### NAV-10 Destruction rebuild

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NAV-05, DEST-08 | todo |

**Scope.** Rebuild tiles from destruction's `GeometryChanged`. Gate: the destruction integration test.

**Spec.** Task slicing step 7.

### NAV-11 v3: flight, water and shard handoff

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | NAV-09 | todo |

**Scope.** Flight SVO, water nav, nav handoff between shards, learned congestion costs.

**Spec.** Task slicing step 11; Evolution path v3.

### NAV-12 Bounded path cost queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | NAV-05 | review |

**Goal.** A path cost query for many short questions, such as behaviour's position queries. It
stops at a node limit and a cost limit, reports how many nodes it expanded, and returns the cost or
"over the limit". `NavMesh::find_path` stays the unbounded search that `PathRequests` slices.

**Tests.** The cost matches `find_path` within the limits; it stops at each limit; the node count
is exact and deterministic.

**Done when.** `cargo test -p euc_nav`; `cargo run -p xtask -- ci`.

**Review.** No allocation per query beyond a reused scratch.

### NAV-13 Move the `nav_*` agent surface into `euc_nav`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15, REFL-09 | review |

**Scope.** The `nav_*` tools live in `euc_engine_mcp/src/nav.rs` today. Move them into `euc_nav`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Note (2026-10-24).** The surface lives in `euc_nav_build`, not `euc_nav`: `nav_bake` runs the
bake, and `euc_nav` never depends on its bake crate. `euc_nav_build`'s `tools` feature turns on
`physics` and reads settings through reflection's files reader (REFL-09). Review:
`/mnt/project-files/reviews/nav13-surface-home.md`.

### NAV-14 Grid paths

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | — | review |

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

## Module rules for implementers

1. Bakes and queries are deterministic; no iteration over hash order.
2. Nav is a derived artifact: validated by machine (`nav.validate`), never hand-tuned.
3. Learned costs plug in behind `QueryFilter`, never replacing geometry.
