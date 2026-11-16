# World partition build spec (`euc_world`)

| | |
|---|---|
| Module spec | [world/world-partition.md](../../modules/world/world-partition.md) |
| Crates | `euc_world`, `euc_world_cook` |
| Level now | the cell grid (WPART-01, review) |
| Next level | v1 (P4), interiors and in-house index (P5), batched server membership (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

The cell grid is built (WPART-01, review): `GridDesc`, `CellId`, cell bounds, loose assignment and
the cook's `assign_objects`, with the plain-data types of the API sketch. Nothing streams yet. The
module is first needed at P4, when the P4 game's 11 km × 11 km world frame has to stream with no
loading screens. The other work packages are outlines; each is expanded into a full WP against
the code as it stands when it starts.

Settings: 19 keys, none live. Each WP makes the keys it reads live.

## Work packages

### WPART-01 API skeleton and cell grid

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-03, MATH-01 | review |

**Goal.** Both crates exist. A `GridDesc` describes a world's grid, a `CellId` names a cell in a
`u64`, a cell has world bounds and loose bounds, and `GridDesc::assign` puts every object in
exactly one cell. The cook sorts a list of objects into cells in a fixed order.

**Read first.** Module spec: What to build items 1 and 15, "Cell hierarchy", the API sketch
(Cells), WORLD-D1 and WORLD-D2, Testing (the unit and assignment property rows), invariant 6 and
the first Known trap. `WorldPos` and `Aabb` in `euc_math/src/lib.rs`; `Event` in
`euc_ecs/src/lib.rs`; `engine/layers.ron`; an existing shared crate's `Cargo.toml`
(`crates/world/euc_tilemap`).

**Change.**
- `euc_math/src/lib.rs`: `DAabb`, the part of MATH-06 this WP cannot do without (`CellId::bounds`
  returns it). MATH-06 keeps `QuantizedWorldPos`, the SoA kernels and the precision soak.
- New crate `crates/world/euc_world` (`side = "shared"`, `ships = true`, `unsafe_code = "forbid"`,
  the shared-crate clippy bans; dependencies `euc_math`, `euc_ecs`, `thiserror`): `src/lib.rs`,
  `src/grid.rs`, `src/types.rs`, `tests/assignment.rs`.
- New crate `crates/world/euc_world_cook` (same metadata; dependencies `euc_math`, `euc_world`):
  `src/lib.rs`.
- Workspace members and `[workspace.dependencies]` entries; `layers.ron`: both crates at L3 and
  the peer edge `("euc_world_cook", "euc_world")`.

**API.**

```rust
// euc_math
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DAabb { pub min: WorldPos, pub max: WorldPos }
impl DAabb {
    pub fn from_center_half_extents(center: WorldPos, half_extents: DVec3) -> DAabb;
    pub fn union(self, rhs: DAabb) -> DAabb;
    pub fn contains_point(self, p: WorldPos) -> bool; // surface counts
    pub fn contains(self, rhs: DAabb) -> bool;
    pub fn intersects(self, rhs: DAabb) -> bool;      // touching counts
    pub fn center(self) -> WorldPos;
    pub fn size(self) -> DVec3;
    pub fn relative_to(self, origin: WorldPos) -> Aabb; // debug-asserts MAX_LOCAL_RANGE
}

// euc_world
/// | level:4 | slab:6 | y:27 | x:27 |. x runs along world X, y along world Z. Slab 0 spans
/// every height; slabs 1..=63 are slab_height_m tall and slab 32 starts at height 0.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)] // Debug and Display by hand
pub struct CellId(u64);
impl CellId {
    pub const MAX_LEVEL: u8 = 15;
    pub const MAX_COORD: u32 = (1 << 27) - 1;
    pub const MAX_SLAB: u8 = 63;
    pub const GROUND_SLAB: u8 = 32;
    pub fn new(level: u8, x: u32, y: u32, slab: u8) -> Option<CellId>;
    /// Clamps a position outside the world to an edge cell and a level to the grid's top.
    pub fn from_world(pos: WorldPos, level: u8, grid: &GridDesc) -> CellId;
    pub fn to_bits(self) -> u64;
    pub fn from_bits(bits: u64) -> CellId;
    pub fn level(self) -> u8;
    pub fn x(self) -> u32;
    pub fn y(self) -> u32;
    pub fn slab(self) -> u8;
    pub fn with_slab(self, slab: u8) -> Option<CellId>;
    pub fn parent(self) -> Option<CellId>;
    pub fn children(self) -> impl Iterator<Item = CellId>;
    pub fn bounds(self, grid: &GridDesc) -> DAabb;
    /// Bounds grown by half a cell on each side on the ground plane.
    pub fn loose_bounds(self, grid: &GridDesc) -> DAabb;
    /// level, then the Morton index of (x, y), then slab: the manifest's order.
    pub fn morton_key(self) -> u64;
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GridDesc {
    pub leaf_size_m: f64,         // default 128.0
    pub levels: u8,               // default 8
    pub world_half_extent_m: f64, // default 65,536.0 = leaf × 2^(k-1), k = world.size_log2
    pub slab_height_m: f64,       // default 64.0
}
impl GridDesc {
    pub const MAX_LEVELS: u8 = 16;
    pub const MAX_SIZE_LOG2: u8 = 27;
    pub const VERTICAL_HALF_EXTENT_M: f64 = 1_048_576.0;
    pub fn new(leaf_size_m: f64, levels: u8, size_log2: u8, slab_height_m: f64)
        -> Result<GridDesc, WorldError>;
    pub fn validate(&self) -> Result<(), WorldError>;
    pub fn size_log2(&self) -> u8;
    pub fn top_level(&self) -> u8;
    pub fn cell_size_m(&self, level: u8) -> f64;
    pub fn cells_per_side(&self, level: u8) -> u32;
    pub fn world_bounds(&self) -> DAabb;
    pub fn contains_cell(&self, cell: CellId) -> bool;
    /// Slab-0 cells of `level` whose bounds touch `bounds` on the ground plane, in (y, x) order.
    pub fn cell_range(&self, level: u8, bounds: DAabb) -> CellRange; // ExactSizeIterator
    pub fn assign(&self, streaming_bounds: DAabb) -> CellAssignment;
}
pub struct CellAssignment { pub cell: CellId, pub contained: bool }

pub enum CellState { Unloaded, Requested, Loaded, Activating, Active, Deactivating, Unloading }
pub enum Fidelity { None, Hlod(u8), Full }
pub struct DataLayerId(pub u32);
pub enum DataLayerKind { Base, TimeOfDay, Mission, Seasonal, DestructionState, Custom }
pub enum LayerState { Inactive, Loaded, Active }
pub struct PortalId(pub u32);
pub struct InteriorId(pub u32);
pub enum SourcePriority { Player, Cinematic, Camera, Server, Editor }
pub enum PartitionRole { Client, Server, Editor }
pub struct PartitionConfig { /* the four fields of the module spec; Default from the settings' defaults */ }
pub struct OriginShift { pub old_origin: WorldPos, pub new_origin: WorldPos, pub tick: u64 } // Event
pub struct CellActivated { pub cell: CellId }   // Event
pub struct CellDeactivated { pub cell: CellId } // Event
pub enum WorldError { BadGrid(String), PayloadDecode { .. }, InstanceDepth(u8), Budget(String) }

// euc_world_cook
pub struct PlacedBounds { pub guid: u64, pub streaming_bounds: DAabb }
pub struct CellObjects { pub cell: CellId, pub guids: Vec<u64> }
pub struct CellAssignments { pub cells: Vec<CellObjects>, pub uncontained: Vec<u64> }
pub fn assign_objects(grid: &GridDesc, objects: &[PlacedBounds]) -> CellAssignments;
```

**Steps.**
1. `DAabb` in `euc_math`, with a test.
2. `CellId`: pack and unpack, `parent`, `children`, `morton_key` (bit interleave in `grid.rs`; it
   moves to `euc_math` if a second crate needs it).
3. `GridDesc`: `new` and `validate` (positive finite sizes; 1 to 16 levels; a side of a
   power-of-two number of leaves, at most 2^27; the top cell no larger than the world),
   `from_world`, `bounds`, `loose_bounds`, `cell_range`.
4. `assign`: the cell that holds the centre of the bounds, at the lowest level whose cells are at
   least as wide as the bounds on the ground plane. This is the loose grid: a small object that
   straddles a cell edge stays in a small cell, inside the cell's loose bounds. (The module
   spec's "smallest cell that fully contains its streaming bounds" would send every object
   across the world origin to the top level.) If rounding at a cell edge leaves the bounds a
   hair outside, go one level up. `contained` is false for an object wider than a top-level
   cell or centred outside the world; it is still given a cell. Always slab 0: vertical slabs
   are WPART-18.
5. The plain-data types of the API sketch that need no other crate. `WorldPartition`,
   `StreamingSource`, `MotionModel`, `CellPayloadKind`, `SpatialQuery`, `DataLayer`, `HlodSet`,
   `LevelInstance` and `WorldError::BadManifest` come with the WPs that build them, because
   they name types of `euc_io`, `euc_asset_db` and `euc_reflect`. No `Reflect` derives yet:
   reflection has no `u64`, so `CellId` cannot derive it (the agent surface, WPART-14, decides
   how a cell reflects).
6. `assign_objects` in the cook crate: cells in `morton_key` order, guids ascending within a
   cell, the same result for any input order.

**Tests.** In `euc_world/src/grid.rs`: `cell_id_packs_and_unpacks_every_field` (the spec's bit
layout), `cell_id_new_refuses_fields_that_do_not_fit`,
`cell_id_orders_by_level_then_slab_then_y_then_x`, `parent_and_children_are_inverse`,
`children_tile_their_parent_exactly`, `default_grid_matches_the_spec_table`,
`validate_refuses_grids_no_world_can_use`, `from_world_finds_the_cell_that_holds_a_position`,
`from_world_clamps_outside_positions_and_levels` (NaN and infinity included),
`bounds_cover_the_cell_and_slabs_stack_from_the_ground`, `contains_cell_checks_level_and_coordinates`,
`morton_key_orders_by_level_then_z_order`, `cell_range_lists_the_cells_a_box_touches`,
`every_cell_in_a_range_touches_the_box_and_no_other_does` (against a brute-force scan) and
`assign_picks_the_lowest_level_that_fits`. In `euc_world/tests/assignment.rs`:
`every_object_lands_in_one_cell_whose_loose_bounds_contain_it` (100,000 seeded cases over four
grids, one case in eight on a cell edge) and `objects_no_cell_can_hold_are_reported`. In
`euc_world_cook`: `objects_group_by_cell_in_manifest_order` and
`the_result_does_not_depend_on_input_order`. In `euc_math`:
`daabb_contains_intersects_union_and_local`.

**Settings.** None change. `GridDesc::default()` and `PartitionConfig::default()` carry the
defaults of `world.leaf_size_m`, `world.grid_levels`, `world.size_log2`, `world.slab_height_m`,
`world.max_resident_cells`, `world.stream_inflight_mb` and `world.activate_slice_entities`;
no key is live until a WP reads it from a game's resolved values.

**Done when.** `cargo test -p euc_world -p euc_world_cook -p euc_math` and
`cargo run -p xtask -- ci` pass.

**Review.** The bit layout matches the module spec. No `HashMap` in either crate. `from_world`
and `cell_range` cannot panic or overflow on any `f64`. The property test fails if `assign`
drops the centre check or picks a level one too low.

**Built (review).** As above. Provisional on: ECS-03 (review), MATH-01 (review).
Three choices the module spec leaves open, made here and for a person to confirm:
- A slab-0 cell, and the world, span ±2^20 m in height (`VERTICAL_HALF_EXTENT_M`) on every grid,
  so bounds stay finite and a small world still holds tall things.
- Slab `s` (1 to 63) covers heights `(s − 32) × slab_height_m` upwards, so slab 32 starts at
  height 0. No cook writes slabs before WPART-18, which may change this.
- `GridDesc` keeps the spec's `world_half_extent_m` field; `new` takes `size_log2` and
  `validate` requires the side to be a power-of-two number of leaves.

Still open:
- Person check: approve `verify/baselines/reference/euc_world.json`, the empty baseline row for
  `bench_sphere_query` that `budgets-sync --write` made when the crate appeared (the bench is
  WPART-12's); `verify/baselines` is a protected path.

### WPART-02 Cell manifest format, writer and reader

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-01 | todo |

**Scope.** The cooked manifest (cell → bounds, data layers, payload list, sizes, dependency ids),
written by `euc_world_cook` as an asset-pipeline processor and memory-mapped at boot. Golden manifest
bit-identical across cooks; a random-bytes robustness test on the reader.

**Spec.** Task slicing step 3; What to build item 2; invariant 6.

### WPART-03 Cell state machine on fake IO

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-02, IO-01 | todo |

**Scope.** Every cell state and transition with timeouts, cancellation and retry, driven by IO
requests, tested against `euc_io`'s simulated device.

**Spec.** Task slicing step 4; What to build item 7.

### WPART-04 Streaming sources and the planner

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-03 | todo |

**Scope.** `StreamingSource` components with per-payload radii and priorities; the per-tick planner
that unions sources, chooses each cell's fidelity, ranks by deadline and importance and issues
requests within byte and count budgets. No prediction yet. Gate: the hole property test with
unlimited IO.

**Spec.** Task slicing step 5; What to build items 4 and 6.

### WPART-05 Predictive look-ahead

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-04 | todo |

**Scope.** Motion models (static, ground vehicle, aircraft, scripted path, spline), time-to-need per
cell turned into IO deadlines. Gate: the `drive_300` bot on `grid_test`.

**Spec.** Task slicing step 6; What to build item 5.

### WPART-06 Activation pipeline and payload kinds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-03, ECS-06 | todo |

**Scope.** Decode jobs, `spawn_batch` sliced to `world.activate_budget_ms`, cross-cell references,
`CellActivated`; the `CellPayloadKind` trait with a fake payload. Each real payload kind is its owning
module's WP (terrain, nav, population, procgen, weather).

**Spec.** Task slicing steps 7 and 8; What to build items 3 and 8; invariants 3 and 7.

### WPART-07 Origin rebasing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-04, MATH-06 | todo |

**Scope.** `OriginPolicy` and `OriginShift` at a tick boundary; renderer, audio and VFX consumers
rebase in the same tick; physics keeps its own region origins. Gate: the origin shift integration
test (no visible jump, no impulse).

**Spec.** Task slicing step 9; What to build item 12; invariants 4 and 5.

### WPART-08 HLOD builder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | WPART-02, APIPE-09 | todo |

**Scope.** Cook-time merged proxies per HLOD level (merged meshes with simplified materials at level
1; impostor atlases from geometry's baker at level 2 and up), incremental rebuild when a cell's
content hash changes, under 60 s.

**Spec.** Task slicing step 10; What to build item 10.

### WPART-09 HLOD runtime

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-08, WPART-06 | todo |

**Scope.** `HlodSet` selection by screen size with hysteresis, 8-frame dithered cross-fade, and the
rule that HLOD is resident before full content unloads. Gate: `fly_500` with zero holes; golden
screenshots.

**Spec.** Task slicing step 10; What to build item 11; invariant 2.

### WPART-10 Data layers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-06 | todo |

**Scope.** `DataLayer` assets with runtime states, priority order and conditions; switches stream as
diffs. Gate: a night layer toggles without a full reload.

**Spec.** Task slicing step 11; What to build item 9.

### WPART-11 Level instances

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-06 | todo |

**Scope.** `LevelInstance` placements of a sub-level with a transform and an override patch, shared
cooked payload, nesting to depth 4.

**Spec.** Task slicing step 12 (second half); What to build item 14.

### WPART-12 Spatial index and queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-01 | todo |

**Scope.** Loose quadtree of active entity bounds plus the manifest for unloaded cells;
`SpatialQuery` for point, sphere, box, frustum and ray against cell bounds. v1 may wrap `rstar`
(MIT/Apache) behind the module's own types.

**Spec.** What to build item 15; Evolution path v1.

### WPART-13 Persistence hooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-06, REFL-05, GAME-43 | todo |

**Scope.** Per-cell dirty state (destroyed props, moved vehicles, opened doors) saved as reflection
patches so a reloaded cell shows the player's changes. Destroyed authored entities move from the
save's global tombstone list (GAME-43) into each cell's delta, with a save schema bump and a
migration, and the cell loader despawns them before the cell activates.

**Spec.** What to build item 17.

### WPART-14 Budgets, debug views and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-09 | todo |

**Scope.** Streaming metrics and `BudgetMonitor`s, the cell grid overlay and look-ahead cones,
`world.*` tools (query cells, force loads, move sources in headless runs, dump timelines and pop-in
reports) with contract tests. Editor panels are world-editor WPs.

**Spec.** Task slicing step 14; What to build items 18 to 20.

### WPART-15 Interiors and portals

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | WPART-11 | todo |

**Scope.** Interior cells keyed by an exterior cell and portal set, portal-graph streaming, at least
50 seamless doors in the P5 city. Gate: the `interior_hop` bot.

**Spec.** Task slicing step 12; What to build item 13; Evolution path v2.

### WPART-16 In-house spatial index and scene-aware HLOD

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | WPART-12, WPART-09 | todo |

**Scope.** Replace `rstar` with an incremental index; HLOD with baked atlases and night emissive
masks; GPU screen-size estimation for desirability.

**Spec.** Evolution path v2.

### WPART-17 Batched server cell membership

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | WPART-12 | todo |

**Scope.** Server streaming of gameplay payloads only and `SpatialQuery::cell_membership` for many
origins in one pass, for replication at 150 clients. Gate: determinism on replay.

**Spec.** Task slicing step 13; What to build item 16.

### WPART-18 v3: vertical slabs, manifest paging and shard cells

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | WPART-17, WPART-15 | todo |

**Scope.** Vertical slabs, a manifest streamed by L4+ regions for the 200 km² world, per-shard cell
sets from replication's mesh, persistent online dirty state.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Nothing blocks the main thread on IO or decode.
2. A visible cell never unloads before its HLOD is resident.
3. Streaming changes the ECS only through commands at sync points, inside the activation budget.
4. Authoritative positions are `f64`; `f32` local positions stay in the client process.
5. `euc_world` never names another crate's payload type.
6. The planner is O(sources × cells in radius), never O(world cells).
