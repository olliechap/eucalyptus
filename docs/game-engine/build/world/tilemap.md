# Tilemap build spec (`euc_tilemap`)

| | |
|---|---|
| Module spec | [world/tilemap.md](../../modules/world/tilemap.md) |
| Crates | `euc_tilemap` (L3) |
| Level now | v1 |
| Next level | layered maps for 2D games (M1), v2 when a 2D game needs it |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `src/lib.rs` (806 lines, 9 tests): `TileSet` (flags, animations, versioned RON, `validate`),
  `Metatiles`, `TileLayer` (`from_metatiles`, `get`, `set`, `visible`), `TilePattern`, `TileDraw`,
  `PixelRect`. A 2D game drew every map, its neighbours and borders with it. `TileMap` and
  `MapLayer` stack layers in a stable draw order with parallax, and `visible` splits them into
  `DrawPass::Below` and `Above` by order and the game's above flag; `tile.animate` is read
  (TILE-01, review).
- `src/collision.rs` (TILE-06, review): `CellClasses`, `CellGrid` (from an image channel or a tile
  layer), and `CollisionWorld` with chunks, oriented-box blockers, `move_circle`, `raycast`,
  `line_of_sight`, `class_at` and `path_cost`; a bucket index of blockers and `move_blocker`
  (TILE-07, review). The crate depends on `euc_math`.
- **Missing:** object layers, Tiled and LDtk import, autotiling,
  collision shapes, chunked layers, the agent surface, the editor paint tool.

v2 has no phase: it starts when a 2D game needs it. Its WPs sit under P4 as a placeholder and can
move earlier.

## Work packages

### TILE-01 Layered maps with draw priority

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** A map holds several tile layers with a draw order, and a tile set can mark tiles that draw
over sprites, so a game draws "tiles below sprites, sprites, tiles above sprites" without redrawing
tiles by hand.

**Read first.** `src/lib.rs`.

**API.**

```rust
pub struct MapLayer { pub name: String, pub tiles: TileLayer, pub order: i16, pub parallax: (f32, f32) }
pub struct TileMap { pub layers: Vec<MapLayer> } // kept sorted by `order`, stable
pub enum DrawPass { Below, Above }
impl TileMap {
    pub fn push(&mut self, layer: MapLayer);
    /// Draws for one pass: layers with order < 0 and tiles without `above_flag` go Below;
    /// layers with order > 0, and tiles with `above_flag` on any layer, go Above.
    pub fn visible(&self, set: &TileSet, view: PixelRect, origin: (i32, i32), tick: u64,
                   pass: DrawPass, above_flag: Option<u32>) -> Vec<TileDraw>;
}
```

Layer 0 is the ground. Parallax scales `origin` per layer (1.0 is no parallax). The flag is the
game's: the engine never names "grass".

**Steps.**
1. Add the types and tests in `euc_tilemap`.
2. Read `tile.animate` (off: `frame` returns the first frame) and mark it live.
3. Tests use generated tile sets; no game's tiles enter the engine.

**Tests.** `layers_draw_in_order`, `above_flag_tiles_go_to_above_pass`, `parallax_scales_origin`,
`animate_off_draws_first_frame`.

**Settings.** `tile.animate` gets `live: true`.

**Done when.** `cargo test -p euc_tilemap`; `cargo run -p xtask --
check-settings`; `cargo run -p xtask -- ci`.

**Review.** No game names in the engine crate; draw order is stable for equal `order`.

### TILE-02 Object layers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TILE-01, TILE-06 | todo |

**Scope.** Object layers (points, rectangles, polygons with properties), with rectangles and
polygons marked solid feeding TILE-06's blockers. Per-tile collision moved to TILE-06.

**Spec.** What to build item 4.

### TILE-03 Tiled and LDtk import

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TILE-02, APIPE-02 | todo |

**Scope.** `.tmx`, `.tmj` and LDtk import into `TileSet`, `TileMap` and object layers as an
asset-pipeline importer, with autotile rules where the format carries them.

**Spec.** What to build item 5.

### TILE-04 Agent surface and paint tool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TILE-02 | todo |

**Scope.** `tilemap_*` tools to read and paint layers with contract tests, and a tile paint tool in the
world editor.

**Spec.** What to build item 7.

### TILE-05 Chunked streamed layers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | TILE-02, IO-02 | todo |

**Scope.** Layers split into chunks that stream through `euc_io`, for maps larger than memory.

**Spec.** What to build item 6; Evolution path v2.

### TILE-06 Collision grid: chunks, blockers and queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | L | — | review |

**Goal.** A 2D game moves circles through a grid world, casts rays and checks sight against it,
and reads speed and path costs from it, without writing its own DDA: the cells come from an image
channel or a tile layer, the meaning of each cell value is the game's table, the world loads and
drops chunks as the camera moves, and solid boxes that are not in the image (a tower sprite, a
footprint across a chunk edge) sit beside the cells.

**Read first.** `euc_tilemap/src/lib.rs` (`TileLayer`, `TileSet::flags`); the tilemap spec's
What to build items 4 and 6; `euc_math` 2D types; APIPE-16 (data images). Background (optional,
outside this repository): the requesting game's notes; this WP is complete without them.

**Change.** The tilemap module spec first: Purpose and scope, Out of scope and What to build take
the resolution note in `reviews/2d-engine-recommendations-decision.md` §6 note 2, and the Depends
on field becomes `euc_math`. New `euc_tilemap/src/collision.rs`, re-exported from `lib.rs`; `euc_tilemap/Cargo.toml`
gains `euc_math` (L0, no layer change); the tilemap spec's Implementation status and module rules;
`progress.md` row 14a. TILE-02 keeps object layers and loses "per-tile collision" to this WP.

**API.**

```rust
/// What one cell value means. The game fills the table; the engine names no classes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellClass {
    /// Bodies cannot enter the cell.
    pub solid: bool,
    /// Rays and sight stop at the cell. Usually the same as `solid`.
    pub blocks_rays: bool,
    /// Speed multiplier for a body whose centre is on the cell.
    pub speed: f32,
    /// What crossing the cell costs a path; `None` keeps paths out.
    pub path_cost: Option<f32>,
}
impl CellClass {
    pub const SOLID: Self;  // solid, blocks rays, speed 0, no path
    pub const OPEN: Self;   // not solid, speed 1, path cost 1
}

/// The classes of the 256 cell values. Every value starts `SOLID`, so an unknown value fails
/// closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellClasses { /* 256 classes; serialised as a map of the values that differ from SOLID */ }
impl CellClasses {
    pub fn new() -> Self;
    pub fn set(&mut self, value: u8, class: CellClass) -> &mut Self;
    pub fn get(&self, value: u8) -> CellClass;
}

/// One rectangle of cell values, row-major, rows growing down.
#[derive(Clone, Debug, PartialEq)]
pub struct CellGrid { pub width: u32, pub height: u32, cells: Vec<u8> }
impl CellGrid {
    pub fn filled(width: u32, height: u32, value: u8) -> Self;
    /// One channel (0 R, 1 G, 2 B, 3 A) of tightly packed RGBA8.
    pub fn from_channel(width: u32, height: u32, rgba: &[u8], channel: usize) -> Result<Self, TilemapError>;
    /// A tile layer, each tile's value from its flags.
    pub fn from_layer(layer: &TileLayer, set: &TileSet, value: impl Fn(u32) -> u8) -> Self;
    pub fn get(&self, col: i32, row: i32) -> Option<u8>;
    pub fn set(&mut self, col: i32, row: i32, value: u8) -> bool;
}

/// A solid oriented box beside the cells.
/// `angle` in radians from +x toward +y; `add_blocker` turns it into axes once with `euc_math::det`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blocker { pub center: Vec2, pub half_extents: Vec2, pub angle: f32, pub blocks_rays: bool }
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockerId(/* index and generation */);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moved { pub pos: Vec2, pub blocked: bool, pub normal: Option<Vec2> }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit { pub distance: f32, pub point: Vec2, pub normal: Vec2 }

/// Cells in world metres (x right, y down), in chunks of `chunk` cells keyed by chunk
/// coordinate, plus blockers. Cells in a chunk that is not loaded read as `outside`.
pub struct CollisionWorld { /* classes, cell size, chunk size, BTreeMap of chunks, blockers */ }
impl CollisionWorld {
    pub fn new(classes: CellClasses, cell_size: f32, chunk: (u32, u32), outside: u8) -> Self;
    /// One map as the only chunk, at the origin.
    pub fn single(classes: CellClasses, cell_size: f32, grid: CellGrid, outside: u8) -> Self;
    pub fn insert_chunk(&mut self, key: (i32, i32), grid: CellGrid) -> Result<(), TilemapError>;
    pub fn remove_chunk(&mut self, key: (i32, i32)) -> Option<CellGrid>;
    pub fn add_blocker(&mut self, blocker: Blocker) -> BlockerId;
    pub fn remove_blocker(&mut self, id: BlockerId) -> bool;
    pub fn classes(&self) -> &CellClasses;
    pub fn cell_at(&self, pos: Vec2) -> (i32, i32);
    pub fn cell_center(&self, cell: (i32, i32)) -> Vec2;
    pub fn value(&self, cell: (i32, i32)) -> u8;
    pub fn class_at(&self, pos: Vec2) -> CellClass;
    /// Path cost of a cell; `None` when its class has none or a blocker covers its centre.
    pub fn path_cost(&self, cell: (i32, i32)) -> Option<f32>;
    /// Moves a circle by `delta`, sliding along what it touches, in steps no longer than half
    /// its radius so it never passes through a one-cell wall.
    pub fn move_circle(&self, pos: Vec2, radius: f32, delta: Vec2) -> Moved;
    pub fn raycast(&self, origin: Vec2, dir: Vec2, max_distance: f32) -> Option<RayHit>;
    pub fn line_of_sight(&self, a: Vec2, b: Vec2) -> bool;
}
```

**Steps.**
1. `CellClass`, `CellClasses` and `CellGrid` with their constructors; `from_channel` checks the
   buffer size and channel.
2. `CollisionWorld`: chunk storage in a `BTreeMap`, chunk size checks on insert, global cell
   coordinates by floor division, `outside` for missing chunks. Blockers in a slot vector with
   generations.
3. Raycast: grid DDA over cells whose class blocks rays, from the origin's cell, against blockers
   by ray-versus-oriented-box, nearest hit wins; the normal is the crossed cell face or the box
   face. Box axes come from `euc_math::det::{sin, cos}` once per blocker. Queries use only + − ×
   ÷ and `sqrt`.
4. `move_circle`: sub-steps of at most `radius / 2`; per sub-step, move x then y, and resolve
   against the solid cells the circle overlaps and the blockers by pushing out along the least
   penetration; report the last contact normal. A move needs at most 64 sub-steps. A longer
   `delta` is clamped to that length with `blocked` set, and a `debug_assert!` fires.
5. Everything on the fixed tick: no hashing, no clock, no allocation in queries.

**Tests.** `from_channel_reads_one_channel_exactly` (every byte value); `unknown_values_are_solid`;
`missing_chunks_read_as_outside`; `chunks_insert_and_remove`; `move_circle_slides_along_a_wall`;
`move_circle_does_not_tunnel` (a step ten cells long against a one-cell wall);
`move_circle_stops_at_a_rotated_blocker`; `slow_cells_scale_speed`;
`raycast_hits_the_first_solid_cell_with_its_normal`; `raycast_hits_a_blocker`;
`raycast_misses_return_none`; `sight_ignores_cells_that_do_not_block_rays`;
`path_cost_skips_cells_under_blockers`; `queries_repeat_exactly` (the same sequence twice gives
bit-identical positions); `from_layer_uses_tile_flags`; `move_circle_clamps_an_overlong_step`;
`classes_round_trip_through_ron`. All maps are generated in the tests.

**Settings.** None.

**Done when.** `cargo test -p euc_tilemap`; `cargo clippy -p euc_tilemap -- -D warnings` (the
crate is shared, so the determinism lints apply); `cargo run -p xtask -- check-server`;
`cargo run -p xtask -- ci`.

**Review.** No game's class names (walk, slow, water) in the crate; queries do not allocate;
unknown values and missing chunks fail closed; `move_circle` never ends inside a solid cell in the
tests. The spec calls these kinematic queries; nothing here is a rigid-body engine.

### TILE-07 A spatial index for blockers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | TILE-06 | review |

**Scope.** `CollisionWorld`'s `move_circle`, `raycast`, `line_of_sight` and `path_cost` scan
every blocker, and `path_cost` runs once per cell during a search, so a map with hundreds of
props as blockers is slow. Keep a list of blocker slots per collision chunk (the grid is already
chunked), updated on add, move and remove, and query only the chunks a shape, ray or cell
touches, in slot order so results do not change. Tests: every existing collision test passes
unchanged; a randomised comparison against the linear scan on a seeded map; a budget in
`euc_verify` for `path_cost` with 500 blockers.

**Spec.** The tilemap spec's collision section; `collision.rs`.

**Built (review).** Provisional on: TILE-06 (review).
- **Buckets, not chunks.** The index uses square buckets of `INDEX_BUCKET_CELLS` (8) cells
  rather than the collision chunks: a map loaded with `CollisionWorld::single` is one chunk, so
  indexing by chunk would not help the common 2D case. A blocker is listed in every bucket its
  bounds cover (padded by 1% of a cell); one covering more than 256 buckets goes in a list every
  query tests, so a huge box cannot fill thousands of buckets.
- **Move.** `move_blocker(id, blocker)` is new: it re-lists the blocker and keeps its id.
- **Same results.** `path_cost` reads one bucket; contacts read the buckets a circle's bounds
  cover, each blocker once; rays walk buckets along the ray, clipped to the indexed area, and
  stop when a bucket starts past the nearest hit. Equal depths and distances go to the lower
  slot, so results equal the slot-order scan wherever the buckets are visited from.
- **Tests:**
  - every existing collision test, unchanged;
  - a seeded comparison against the scan (a test-only copy with every blocker in the
    tested-by-all list): 4 streamed 64 × 64 maps with 320 blockers, copies, huge boxes,
    removals, moves and reused slots, and 1,500 rays, sight lines, path costs and circle moves
    each, including rays along bucket edges and through bucket corners;
  - ties across buckets for rays and contacts, which fail if the slot rule is dropped;
  - the index after moves, removals, a stale id and a huge box.
- **Budget.** `bench_path_cost_500_blockers` (`tests/bench_path_cost.rs`) calls `path_cost` on
  every cell of a 128 × 128 map with 500 blockers: 1.4 ms median optimised here, against a
  2 ms target and 10 ms hard limit in the spec's new Performance budgets table, with the
  baseline from `budgets-sync --write`.

### TILE-08 Exploration masks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | review |

**Scope.** Fog of war and "seen" maps are common across genres and each 2D game writes its own.
Add `ExploreMask`: a chunked grid of 0..=255 values at a chosen cell size, `reveal_circle(center,
radius, falloff)` that only raises values, optional line-of-sight through the collision grid,
`value_at`, chunk iteration of changed chunks since a mark (so a renderer uploads only those), and
snapshot and restore for saves. It is data only; drawing it (a dither, a darkening) is the game's
or the canvas's job. Tests: values never fall, a wall stops a sight-limited reveal, changed-chunk
tracking, a snapshot round trip.

**Spec.** The tilemap spec's visibility queries and collision section.

**Built (review).** `explore.rs`, with `TilemapError::Explore` for bad layouts and snapshots.
- **Change counter.** A chunk records the mask's counter when it last changed. `mark` returns
  the counter and then bumps it, so `changed_since(mark)` is a filter over the chunks, in key
  order.
- **Sight test.** "Optional line of sight" is a second method, `reveal_visible(.., &world)`. It
  raycasts to the cell's nearest point, pulled 1% of a cell inside, and accepts a hit within two
  insets of the end, so wall faces count as seen.
- **Restore.** `restore` treats every chunk as changed from `ExploreMark::START`. A mark from
  before the load does not carry over.
- **Tests:**
  - a falloff value checked by hand, negative chunks, and bad input;
  - values never fall under weaker or overlapping reveals, and a later hard reveal raises a soft
    edge;
  - a wall column: face seen, behind it not, and seen without sight;
  - changed-chunk tracking across marks, with re-reveals changing nothing;
  - a RON snapshot round trip, plus refused wrong-size and repeated chunks.

### TILE-09 Arc and cone overlap queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TILE-07 | todo |

**Scope.** Melee and area attacks ask "what is in this arc in front of me". Add `overlap_circle`
and `overlap_arc(origin, facing, half_angle, radius)` over blockers (through TILE-07's index),
returning blocker ids in slot order, with an option to drop those behind a wall by
`line_of_sight`. Tests: inside, outside and edge cases for the angle and radius, wall
occlusion, deterministic order.

**Spec.** The tilemap spec's collision section.

## Module rules for implementers

1. The engine never names a game's tile meanings; flags are the game's.
2. Draw output is sorted and stable, so goldens do not churn.
3. No game's content enters the engine; tests generate their tile sets.
4. Collision queries are kinematic and run on the fixed tick: only + − × ÷ and `sqrt`, fixed
   iteration order, no allocation, and unknown values and missing chunks fail closed.
