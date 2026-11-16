# Terrain and foliage build spec (`euc_terrain`)

| | |
|---|---|
| Module spec | [world/terrain-foliage.md](../../modules/world/terrain-foliage.md) |
| Crates | `euc_terrain`, `euc_terrain_cook` |
| Level now | cooked tiles and sampling (TERR-01, review), roads (TERR-07, review) |
| Next level | v1 (P4), v2 (P5 to P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

The cooked tile is built (TERR-01, review): `HeightfieldTile` with its `MTRT` payload writer and
reader, the `Terrain` resource with `sample` and `sample_batch`, and the cook's `SourceSet`, which
quantises float source tiles so neighbours agree on their shared edge bit for bit. Roads are
built at cook time (TERR-07, review): `SplineRoad` and its curve, the height conform and paint
on source tiles, junctions, road and junction meshes per cell, and the `MTRD` road data (lane
runs and junctions) per cell. Nothing streams, collides or draws yet. The other work packages are outlines; each is expanded into a
full WP against the code as it stands when it starts.

Settings: 10 keys, none live. Each WP makes the keys it reads live.

## Work packages

### TERR-01 API skeleton, tile format and sampling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-01 | review |

**Goal.** Both crates exist. A float source tile cooks to a quantised `HeightfieldTile` whose
shared edge samples decode to the same bits as its neighbours', the tile round-trips through its
cooked payload, and `Terrain::sample` returns the height, normal and layer of the ground under a
world position from resident tiles.

**Read first.** Module spec: What to build items 1, 4 (weight packing), 5 (the hole mask) and 13
to 15 (what the tile must carry), "Heightfield and LOD" (first paragraph), "Height sampling on
CPU", the API sketch (Terrain resource, Tiles), "Data formats and schemas" (source tiles, cooked
tile payload), TERRAIN-D1 and TERRAIN-D7, invariants 1, 3, 4 and 7, Testing (the unit and the
first property rows, the cook determinism row and the fuzz row) and the first Known trap.
`CellId` and `GridDesc` in `euc_world/src/grid.rs`; `WorldPos`, `OctNormal16`, `mix64` and `Rng`
in `euc_math`; `Resource` in `euc_ecs/src/lib.rs`; `engine/layers.ron`; `euc_world`'s
`Cargo.toml`; `euc_tilemap/tests/bench_path_cost.rs` for the form of a bench.

**Change.**
- New crate `crates/world/euc_terrain` (`side = "shared"`, `ships = true`, `unsafe_code =
  "forbid"`, the shared-crate clippy bans; dependencies `euc_math`, `euc_ecs`, `euc_world`,
  `thiserror`; dev-dependency `euc_verify_harness`): `src/lib.rs`, `src/types.rs`, `src/tile.rs`,
  `src/format.rs`, `src/terrain.rs`, `tests/reader_robustness.rs`, `tests/bench_sample.rs`.
- New crate `crates/world/euc_terrain_cook` (same metadata; dependencies `euc_math`, `euc_world`,
  `euc_terrain`, `thiserror`): `src/lib.rs`, `tests/edge_agreement.rs`.
- Workspace members and `[workspace.dependencies]` entries; `layers.ron`: both crates at L3 and
  the peer edges `("euc_terrain", "euc_world")`, `("euc_terrain_cook", "euc_terrain")` and
  `("euc_terrain_cook", "euc_world")`.
- `verify/baselines/reference/euc_terrain.json`: the rows of `bench_sample` and
  `bench_sample_batch`, from `budgets-sync --write`.

**API.**

```rust
// euc_terrain
pub const TILE_RESOLUTION: u16 = 129;
pub const HERO_TILE_RESOLUTION: u16 = 513;
pub const MAX_TILE_LAYERS: usize = 8;
pub const MIN_HEIGHT_SCALE_LOG2: i8 = -10; // 2^-10 m steps: 63 m of range
pub const MAX_HEIGHT_SCALE_LOG2: i8 = 0;   // 1 m steps: 65 km of range
pub const TILE_MAGIC: [u8; 4] = *b"MTRT";
pub const TILE_VERSION: u16 = 1;
pub fn payload_len(resolution: u16) -> Option<usize>;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct TerrainLayerId(pub u16);
impl TerrainLayerId { pub const NONE: TerrainLayerId; } // 0xFFFF: an unused tile slot

/// n = resolution, q = n - 1. Row-major with Z as the row.
pub struct TileParts {
    pub cell: CellId,               // level 0, slab 0
    pub resolution: u16,            // 129 or 513
    pub spacing_m: f32,             // leaf size / q
    pub height_scale_log2: i8,      // the height step is 2^e metres
    pub height_offset_steps: i32,   // world height of quantised 0, in steps
    pub heights: Vec<u16>,          // n * n
    pub normals: Vec<OctNormal16>,  // n * n
    pub weights: Vec<[u8; 4]>,      // 2 * n * n: plane 0 (slots 0..4), then plane 1
    pub layer_ids: Vec<TerrainLayerId>, // heaviest first, at most 8, no repeats
    pub holes: Vec<u8>,             // q * q / 8, bit qz * q + qx
    pub quad_material: Vec<u8>,     // q * q layer slots
}

pub struct HeightfieldTile { /* private: every tile is valid */ }
impl HeightfieldTile {
    pub fn new(parts: TileParts) -> Result<HeightfieldTile, TerrainError>;
    pub fn cell(&self) -> CellId;
    pub fn resolution(&self) -> u16;
    pub fn quads_per_side(&self) -> u16;
    pub fn spacing_m(&self) -> f32;
    pub fn size_m(&self) -> f64;
    pub fn height_scale_log2(&self) -> i8;
    pub fn height_offset_steps(&self) -> i32;
    pub fn height_scale_m(&self) -> f64;
    pub fn height_offset_m(&self) -> f64;
    pub fn heights(&self) -> &[u16];
    pub fn normals(&self) -> &[OctNormal16];
    pub fn weights(&self, plane: usize) -> &[[u8; 4]];
    pub fn layer_ids(&self) -> &[TerrainLayerId];
    pub fn holes(&self) -> &[u8];
    pub fn quad_material(&self) -> &[u8];
    pub fn height(&self, i: u16, j: u16) -> Option<f64>;
    pub fn is_hole(&self, qx: u16, qz: u16) -> bool;
    pub fn quad_layer(&self, qx: u16, qz: u16) -> Option<TerrainLayerId>;
    pub fn height_at_local(&self, x_m: f64, z_m: f64) -> f64;
    pub fn sample_local(&self, x_m: f64, z_m: f64) -> LocalSample;
    pub fn sample_grid(&self, gx: f64, gz: f64) -> LocalSample; // in sample units
    pub fn encode(&self) -> Vec<u8>;
    pub fn decode(bytes: &[u8]) -> Result<HeightfieldTile, TerrainError>;
}
pub struct LocalSample { pub height_m: f64, pub normal: Vec3, pub quad_x: u16, pub quad_z: u16 }

pub struct Terrain { /* grid, tile table */ }
impl Resource for Terrain {}
impl Terrain {
    pub fn new(grid: GridDesc) -> Terrain;
    pub fn grid(&self) -> &GridDesc;
    pub fn insert_tile(&mut self, tile: HeightfieldTile)
        -> Result<Option<HeightfieldTile>, TerrainError>;
    pub fn remove_tile(&mut self, cell: CellId) -> Option<HeightfieldTile>;
    pub fn tile(&self, cell: CellId) -> Option<&HeightfieldTile>;
    pub fn tile_count(&self) -> usize;
    pub fn resident_cells(&self) -> Vec<CellId>; // ascending
    pub fn sample(&self, pos: WorldPos) -> TerrainSample;
    /// Writes min(positions.len(), out.len()) results and returns that count.
    pub fn sample_batch(&self, positions: &[WorldPos], out: &mut [TerrainSample]) -> usize;
}

pub struct TerrainSample {
    pub height_m: f64,
    pub normal: Vec3,
    pub layer: Option<TerrainLayerId>,
    pub precision: SamplePrecision,
    pub hole: bool,
}
impl TerrainSample { pub const MISSING: TerrainSample; }
pub enum SamplePrecision { Tile, Hlod(f32), Missing }

pub struct FoliageInstanceId { pub cell: CellId, pub index: u32 }
pub enum FoliageTier { GroundCover, Persistent }
pub enum CollisionClass { None, Soft, Solid }
pub enum ShadowMode { None, Near, All }
pub enum SplineKind { Road, River, Path, Rail }
pub struct SplinePoint { pub pos: WorldPos, pub width_m: f32, pub bank_rad: f32 }
pub enum TerrainError {
    TileUnavailable(CellId),
    TooManyLayers { cell: CellId, count: usize },
    BadTile(&'static str),
    PayloadDecode(&'static str),
}

// euc_terrain_cook
pub const MAX_SOURCE_HEIGHT_M: f32; // GridDesc::VERTICAL_HALF_EXTENT_M
pub struct SourceLayer { pub id: TerrainLayerId, pub weights: Vec<u8> }
pub struct SourceTile {
    pub cell: CellId,
    pub resolution: u16,
    pub heights: Vec<f32>,        // n * n world heights
    pub layers: Vec<SourceLayer>,
    pub holes: Vec<bool>,         // q * q, or empty
}
impl SourceTile {
    pub fn from_fn(cell: CellId, resolution: u16, height: impl FnMut(usize, usize) -> f32)
        -> SourceTile;
}
pub struct SourceSet { /* grid, tiles by cell */ }
impl SourceSet {
    pub fn new(grid: GridDesc, tiles: Vec<SourceTile>) -> Result<SourceSet, TerrainCookError>;
    pub fn grid(&self) -> &GridDesc;
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_;
    pub fn tile(&self, cell: CellId) -> Option<&SourceTile>;
    pub fn cook(&self, cell: CellId) -> Result<HeightfieldTile, TerrainCookError>;
    pub fn cook_all(&self) -> Result<Vec<HeightfieldTile>, TerrainCookError>; // ascending cells
}
pub enum TerrainCookError {
    BadGrid(String),
    BadSource { cell: CellId, reason: &'static str },
    DuplicateSource(CellId),
    NoSource(CellId),
    TooManyLayers { cell: CellId, count: usize },
    HeightRange { cell: CellId, range_m: f64 },
    Tile { cell: CellId, source: TerrainError },
}
```

**Steps.**
1. The crates, the workspace and layer rows, and the plain-data types of the API sketch that need
   no other crate. `TerrainLayer`, `FoliageType`, `ScatterRule`, `SplineRoad`, `TerrainEditor`,
   `BrushStroke`, `TerrainPlugin`, `surface_at`, `remove_foliage_instance` and
   `TerrainError::BadSpline` come with the WPs that build them, because they name types of
   `euc_asset_db`, `euc_reflect`, `euc_physics` and `euc_kernel`. No `Reflect` derives yet, as
   in WPART-01.
2. `HeightfieldTile`: private fields behind `new`, which checks every length and index, so
   sampling never needs a bounds decision. Heights are on a **lattice**: a sample's world height
   is `(height_offset_steps + q) × 2^e` metres, exact in `f64`, with `e` from −10 to 0.
3. Sampling: the surface of a quad is its two triangles, split along the diagonal from
   `(i + 1, j)` to `(i, j + 1)`; the normal is the triangle's. Points outside the tile read its
   nearest edge and NaN reads sample 0.
4. The payload (`format.rs`): little-endian, fixed size for a resolution, the layout in the
   module comment. `decode` checks the magic, version, resolution, exact length, the reserved
   bytes and the layer slots, then goes through `HeightfieldTile::new`, so it never panics and
   `encode(decode(b)) == b`. Not compressed here: the package compresses each payload.
5. `Terrain`: tiles in slots behind an open-addressed table keyed by the cell's bits (fixed
   hash, tombstones, re-hashed at three-quarters full), so a lookup allocates nothing and costs
   the same on every run. `sample` finds the leaf cell from the position's X and Z, reads the
   tile and reports `Missing` when none is resident or the position is outside the world; the
   world's far edge belongs to the last cell. `sample_batch` remembers the last tile.
6. The cook (`SourceSet`), with the three edge rules in the crate comment: one owner per shared
   sample (the holder with the greatest `(y, x)`); the height rounded to the coarsest step among
   the tiles that hold the sample; a hero tile's extra samples on an edge shared with a standard
   tile put on the line between the shared samples. A tile's step is the finest whose range
   holds the tile with room for that rounding. Normals are central differences of the final
   heights, reaching into neighbours. Layers with any weight are sorted heaviest first (ties by
   id) into the two planes; nine is `TooManyLayers`. Each quad's material is the layer slot with
   the greatest summed weight on its four corners.
7. The two benches, as ignored tests on `euc_verify_harness::bench`, and their baseline rows.

**Tests.** In `euc_terrain/src/tile.rs`: `heights_decode_on_the_lattice`,
`sampling_at_a_sample_returns_its_height`, `sampling_is_the_two_triangles_of_the_quad`,
`sampling_never_reads_outside_the_tile` (infinity and NaN included),
`local_metres_scale_by_the_spacing`, `holes_and_quad_layers_read_by_quad` and
`new_refuses_parts_that_do_not_make_a_tile`. In `format.rs`: `payload_sizes_match_the_layout`,
`a_tile_round_trips_through_its_payload` (both resolutions), `the_header_is_laid_out_as_documented`
and `decode_refuses_damaged_headers`. In `terrain.rs`:
`sample_reads_the_tile_under_the_position`, `sample_is_missing_without_a_tile_or_outside_the_world`,
`the_far_edge_of_the_world_belongs_to_the_last_cell`, `hero_tiles_sample_at_their_own_spacing`,
`insert_replace_and_remove`, `insert_refuses_tiles_that_do_not_fit_the_grid`,
`the_table_survives_many_inserts_and_removes` (4,000 seeded operations against a `BTreeSet`) and
`sample_batch_matches_sample`. In `euc_terrain/tests/reader_robustness.rs`:
`random_bytes_never_panic_the_reader` (3,000 seeded cases, half past the magic) and
`damaged_payloads_are_refused_or_read_safely` (bit flips, overwritten runs, truncation and
extension of valid payloads; whatever decodes is sampled and re-encoded). In
`euc_terrain/tests/bench_sample.rs`: `the_bench_points_all_land_on_tiles`, and the ignored
`bench_sample` and `bench_sample_batch`. In `euc_terrain_cook/src/lib.rs`:
`a_flat_tile_cooks_to_one_height`, `heights_round_to_the_nearest_step`,
`the_scale_is_the_finest_that_holds_the_range`, `normals_follow_the_slope`,
`layers_pack_heaviest_first_and_quads_take_the_dominant_layer`,
`nine_used_layers_is_an_error_and_eight_fill_both_planes`, `holes_pack_one_bit_per_quad` and
`new_refuses_bad_sources`. In `euc_terrain_cook/tests/edge_agreement.rs` (seeded regions of up
to 4 × 4 cells with missing tiles, height ranges from centimetres to kilometres and, in half the
cases, sources that disagree on their edges): `shared_edge_samples_decode_to_the_same_bits`
(heights and normals, 100 regions), `hero_and_standard_tiles_agree_on_their_shared_edge`,
`cooked_heights_stay_within_the_coarsest_neighbours_half_step_of_the_source`,
`sampling_agrees_across_tile_edges`, `sample_is_the_lod0_triangle_surface` (against barycentric
interpolation of the triangle's corners) and
`cooking_one_tile_matches_cooking_them_all_in_any_order` (byte-identical payloads).

**Settings.** None change. No key is live: the tile pool, LOD and virtual-texture keys are read
by TERR-04 and TERR-06.

**Done when.** `cargo test -p euc_terrain -p euc_terrain_cook` and `cargo run -p xtask -- ci`
pass; `cargo test --release -p euc_terrain --test bench_sample -- --ignored --nocapture` prints
both medians.

**Review.** No `HashMap` in either crate. `decode`, `sample` and `sample_grid` cannot panic,
overflow or return NaN on any input. The edge property test fails if the cook drops the owner
rule or rounds a shared sample to the tile's own step. `euc_terrain` has no dependency on a
renderer, window or audio crate (`xtask check-server`).

**Built (review).** As above. Provisional on: WPART-01 (review).
Choices the module spec leaves open or that differ from its text, made here and for a person to
confirm:
- **Triangles, not bilinear.** The spec says `sample` is bilinear and also that it matches the
  rendered LOD-0 triangles exactly; the two differ inside a quad by up to a quarter of its twist.
  `sample` is the triangle surface, with the diagonal from `(i + 1, j)` to `(i, j + 1)`, which
  is the split physics' height field uses by default, so invariant 1 holds exactly instead of
  within a tolerance. TERR-03 and TERR-04 must use the same diagonal.
- **Heights on a power-of-two lattice.** The spec gives each tile a free `f32` offset and scale;
  with those, two tiles cannot store the same edge height. The payload stores the scale as an
  exponent (`i8`, the step is `2^e` m, e from −10 to 0) and the offset as whole steps (`i32`),
  so shared samples are bit-identical by construction, and heights are absolute world heights
  (the cell record's base height does not exist yet). The finest step is 0.98 mm with 63 m of
  range; 1.95 mm holds 127 m.
- **Edge ownership.** A shared sample takes the source height of the holder with the greatest
  `(y, x)`, so sources that disagree on an edge cook without a crack and without an error.
  Layer weights are not reconciled across edges yet (TERR-05, which draws them, decides).
- **Hero tiles** (513²) cook, encode and sample; their seam with a standard tile follows the
  standard tile's straight edge to within half a hero height step.
- `HeightfieldTile` has private fields and accessors instead of the sketch's public fields, and
  carries `spacing_m`, so a tile samples in metres without the grid. `height_at_local` takes and
  returns `f64`.
- `TerrainSample` has `hole`: a cut-out quad still reports the surface it was cut from.
- `sample_batch` returns the count written instead of requiring equal lengths.
- The payload has no zstd of its own: the package compresses each payload (world partition
  spec). A 129² tile is 218,168 bytes before compression.
- The source tile here is in memory. Its files (`height.r32f.zst`, `meta.ron`) and the
  asset-pipeline processor that wraps `SourceSet` come with the WP that first reads them from
  disk; `euc_terrain_cook` has no `tools` feature until it has a dependency to gate.
- The benches: `bench_sample` follows a path in steps of under a metre, `bench_sample_batch`
  reads a 100 × 100 block of positions a metre apart. On the build container (a 2.1 GHz Xeon
  VM) the medians were 40 ns a sample and 0.24 ms a batch, inside the hard limits (60 ns,
  0.3 ms) and over the targets (30 ns, 0.15 ms).

Still open:
- Person check: approve `verify/baselines/reference/euc_terrain.json`, the baseline rows for
  `bench_sample` and `bench_sample_batch` that `budgets-sync --write` made when the crate
  appeared; `verify/baselines` is a protected path.
- Person check: run both benches on the reference machine and record their samples; the targets
  were not met on the build container.
- Person check: the `MTRT` version 1 layout and the edge rules (the module spec asks for human
  review of tile and payload format changes).

### TERR-02 Terrain cell payloads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-01, WPART-06 | todo |

**Scope.** The `terrain`, `foliage` and `terrain_hlod` payload kinds on world partition's fake IO.
Gate: the activation budget bench.

**Spec.** Task slicing step 3.

### TERR-03 Physics collider export

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TERR-02, PHYS-06 | todo |

**Scope.** Height-field colliders per tile through physics' height-field shape. Gate: the sphere-drop
integration test.

**Spec.** Task slicing step 4.

### TERR-04 CDLOD render feature

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-01, REND-06 | todo |

**Scope.** GPU tile pool, quadtree selection and morphing as a renderer feature. Gate: crack-free
golden views and the GPU budget.

**Spec.** Task slicing step 5.

### TERR-05 Material layers and weight maps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-04 | todo |

**Scope.** Eight weighted layers shaded directly (no virtual texture yet). Gate: golden views.

**Spec.** Task slicing step 6.

### TERR-06 Virtual texture composer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-05, REND-04 | todo |

**Scope.** Terrain layers and persistent marks composed into the renderer's virtual texture. Gate: VT
budgets and miss ratio in `drive_300`.

**Spec.** Task slicing step 7.

### TERR-07 Splines, roads and junctions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-01, MATH-04 | review |

**Goal.** A `SplineRoad` cooks into the world: the source tiles under it are flattened to its
banked surface and painted, roads that meet get a junction, each cell gets its chunk of the road
and junction meshes, and each cell gets a road data payload with its lane runs and junctions for
navigation's lane graph.

**Read first.** Module spec: What to build items 6 and 7, "Splines", the API sketch (Splines),
"Data formats and schemas" (spline assets), the navigation row of Integration points,
TERRAIN-D6, Testing (the road conform property row), invariant 4 and the first Known trap; the
navigation spec's "Lane and sidewalk graphs". `Spline` in `euc_math/src/spline.rs` and
`det::soft` in `euc_math/src/det.rs`; `SourceSet` in `euc_terrain_cook/src/lib.rs`;
`euc_terrain/src/format.rs` for the form of a payload reader.

**Change.**
- `euc_terrain`: `src/road.rs` (the spline types and the road data payload), `TerrainError::BadSpline`,
  and road data cases in `tests/reader_robustness.rs`.
- `euc_terrain_cook`: `src/roads.rs` (`RoadCurve`, `SourceSet::apply_roads`), `src/junctions.rs`,
  `src/road_mesh.rs` (meshes and road data), `TerrainCookError::Spline`, `tests/road_conform.rs`.
- No new crate, dependency or layer edge.

**API.**

```rust
// euc_terrain
pub const MAX_SPLINE_POINTS: usize = 4096;
pub const MAX_SPLINE_WIDTH_M: f32 = 256.0;
pub const MAX_SPLINE_BANK_RAD: f32 = 0.6;
pub enum LaneDirection { Forward, Backward, Both }
pub enum LaneKind { Car, Bus, Bike, Tram, Rail, Sidewalk, Parking }
pub struct LaneDesc {
    pub offset_m: f32, // lane centre, metres right of the spline
    pub width_m: f32,
    pub direction: LaneDirection,
    pub speed_limit_mps: f32,
    pub kind: LaneKind,
}
pub struct ProfilePoint { pub edge: f32, pub offset_m: f32, pub height_m: f32, pub u: f32 }
pub struct RoadProfile { pub points: Vec<ProfilePoint>, pub v_length_m: f32 }
impl RoadProfile { pub fn flat(lift_m: f32) -> RoadProfile; }
pub struct SplineRoad {
    pub id: u32,
    pub kind: SplineKind,
    pub points: Vec<SplinePoint>,
    pub profile: RoadProfile,
    pub lanes: Vec<LaneDesc>,
    pub surface_layer: TerrainLayerId,
    pub shoulder_layer: Option<TerrainLayerId>,
    pub flatten_falloff_m: f32,
    pub priority: i16,
}
impl SplineRoad { pub fn validate(&self) -> Result<(), TerrainError>; }

pub const ROAD_DATA_MAGIC: [u8; 4] = *b"MTRD";
pub const ROAD_DATA_VERSION: u16 = 1;
pub struct LaneRecord {
    pub spline_id: u32, pub lane: u8, pub kind: LaneKind, pub direction: LaneDirection,
    pub width_m: f32, pub speed_limit_mps: f32, pub s_start_m: f32, pub s_end_m: f32,
    pub points: Vec<[f32; 3]>, // the lane's centre line, offsets from the cell origin
}
pub struct JunctionArmRecord { pub spline_id: u32, pub s_m: f32, pub leaves: bool }
pub struct JunctionRecord { pub id: u32, pub pos: [f32; 3], pub radius_m: f32, pub arms: Vec<JunctionArmRecord> }
pub struct RoadCellData { pub cell: CellId, pub lanes: Vec<LaneRecord>, pub junctions: Vec<JunctionRecord> }
impl RoadCellData {
    pub fn origin(cell: CellId, grid: &GridDesc) -> WorldPos; // cell centre on the ground, height 0
    pub fn encode(&self) -> Vec<u8>;
    pub fn decode(bytes: &[u8]) -> Result<RoadCellData, TerrainError>;
}
// TerrainError gains BadSpline { id: u32, reason: &'static str }

// euc_terrain_cook
pub const STATION_SPACING_M: f32 = 0.5;
pub struct Station {
    pub s_m: f32, pub pos: WorldPos, pub dir_x: f64, pub dir_z: f64,
    pub half_width_m: f64, pub tan_bank: f64,
}
impl Station {
    pub fn right(&self) -> (f64, f64);
    pub fn surface(&self, lateral_m: f64) -> WorldPos;
}
pub struct RoadCurve { /* the road and its stations */ }
impl RoadCurve {
    pub fn new(road: SplineRoad) -> Result<RoadCurve, TerrainCookError>;
    pub fn road(&self) -> &SplineRoad;
    pub fn stations(&self) -> &[Station];
    pub fn length_m(&self) -> f32;
    pub fn at(&self, s_m: f32) -> Station;
    pub fn max_half_width_m(&self) -> f64;
    pub fn reach_m(&self) -> f64;
    pub fn bounds(&self) -> DAabb;
    pub fn conforms_height(&self) -> bool; // every kind but Path
}
impl SourceSet {
    /// Returns the cells whose tiles changed, ascending.
    pub fn apply_roads(&mut self, roads: &[RoadCurve]) -> Vec<CellId>;
}

pub struct JunctionParams { pub max_height_gap_m: f32 } // default 1.5
pub struct JunctionArm { pub road: usize, pub s_m: f32, pub leaves: bool, pub angle_rad: f64 }
pub struct JunctionSpan { pub road: usize, pub from_m: f32, pub to_m: f32 }
pub struct Junction {
    pub pos: WorldPos, pub radius_m: f32, pub dominant_road: usize,
    pub arms: Vec<JunctionArm>, pub spans: Vec<JunctionSpan>,
}
pub fn find_junctions(roads: &[RoadCurve], params: &JunctionParams) -> Vec<Junction>;
pub fn open_spans(road: usize, length_m: f32, junctions: &[Junction]) -> Vec<(f32, f32)>;

pub struct RoadMeshParams { pub spacing_m: f32 } // default 2.0
pub struct RoadMeshChunk {
    pub cell: CellId, pub positions: Vec<[f32; 3]>, pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>, pub indices: Vec<u32>,
}
pub fn extrude_roads(grid: &GridDesc, roads: &[RoadCurve], junctions: &[Junction],
    params: &RoadMeshParams) -> Vec<RoadMeshChunk>; // ascending cells
pub fn cook_road_data(grid: &GridDesc, roads: &[RoadCurve], junctions: &[Junction],
    params: &RoadMeshParams) -> Vec<RoadCellData>;  // ascending cells
// TerrainCookError gains Spline(TerrainError)
```

**Steps.**
1. The data types and `SplineRoad::validate` (2 to 4,096 finite points, no two in a row above
   one another, widths up to 256 m, banks up to 0.6 rad, sane lanes and profile).
2. `RoadCurve`: a centripetal Catmull-Rom `euc_math::Spline` through the points, built relative
   to the first point, sampled into evenly spaced stations at most 0.5 m apart; width and bank
   run linearly between control points; the bank's tangent comes from `det::soft`, so the cook
   is the same on every machine. Everything between stations is linear.
3. `apply_roads`: roads in ascending `(priority, id)`. For each tile the road's bounds touch,
   every sample finds its nearest centre-line point, then: under the road and for 1.5 samples
   beyond its edge and ends the height is the road surface (centre height minus lateral distance
   times the bank's tangent); beyond that it blends back to the ground over `flatten_falloff_m`
   with a smoothstep. The shoulder layer is painted with the same weight, then the surface
   layer over the road's width with a one-sample soft edge; painting scales the other layers
   down. A `Path` paints only.
4. `find_junctions`: only `Road` splines meet. Centre-line segments are sorted into 8 m squares;
   crossings of different roads and road ends inside another road's width are meetings, unless
   the surfaces are more than `max_height_gap_m` apart; meetings within 1.5 half-widths join
   one junction. Arms are sorted by angle (`det::soft::atan2_64`); the radius is the half width
   over the tangent of half the narrowest gap between arms, between one and six half widths,
   plus 0.5 m. No extra conform: the higher-priority road already wins the ground.
5. `extrude_roads`: the profile placed every `spacing_m` along each stretch outside junctions,
   cut where the centre line crosses a cell edge, with face normals that include grade and
   bank and hard edges where two profile points coincide; a fan pad per junction from its
   centre to the arms' mouth cross-sections. Rivers get no mesh.
6. `cook_road_data`: per cell, each lane's run (centre line points every `spacing_m`, cut at
   cell edges, stopped at junction mouths) and the junctions centred in the cell; and the
   `MTRD` payload with a reader that checks every count against the bytes left.

**Tests.** In `euc_terrain/src/road.rs`:
`validate_accepts_a_plain_road_and_names_what_is_wrong_with_others`,
`road_data_round_trips_through_its_payload`, `every_lane_kind_and_direction_has_a_code`,
`decode_refuses_damaged_road_data` and `the_origin_is_the_cell_centre_on_the_ground`. In
`euc_terrain/tests/reader_robustness.rs`: `random_bytes_never_panic_the_road_data_reader`
(5,000 seeded cases and a count of `u32::MAX`) and
`damaged_road_data_is_refused_or_read_back_the_same`. In `euc_terrain_cook/src/roads.rs`:
`stations_are_evenly_spaced_along_the_curve`, `width_and_bank_run_linearly_between_points`,
`new_refuses_roads_it_cannot_sample`, `a_straight_road_flattens_the_ground_under_it`,
`a_banked_road_tilts_across_its_width`,
`paint_puts_the_surface_under_the_road_and_the_shoulder_beside_it`,
`a_path_paints_but_does_not_move_the_ground`,
`the_higher_priority_road_wins_where_two_overlap` and `roads_off_the_tiles_change_nothing`. In
`junctions.rs`: `two_roads_that_cross_make_one_junction_with_four_arms`,
`a_road_that_ends_on_another_makes_a_tee`, `roads_at_different_heights_pass_without_meeting`,
`parallel_roads_and_other_kinds_do_not_meet`, `a_skew_crossing_sets_its_mouths_further_out` and
`three_roads_through_one_point_share_a_junction`. In `road_mesh.rs`:
`cuts_fall_on_the_ends_and_on_whole_spacings`,
`a_road_extrudes_to_a_strip_on_its_surface_cut_at_cell_edges`,
`a_profile_with_a_kerb_gets_hard_edges_and_side_faces`,
`a_crossing_gets_a_pad_that_meets_the_roads_at_their_mouths` (every triangle faces up, every pad
ring vertex is a road vertex), `rivers_get_no_mesh`,
`lanes_are_cut_at_cell_edges_and_stop_at_junction_mouths` and
`roads_without_lanes_write_no_lane_records`. In `euc_terrain_cook/tests/road_conform.rs`, the
gate: `the_ground_under_a_road_is_the_road_surface_to_a_centimetre` (24 seeded roads of four to
seven points with grades up to 7%, banks up to 0.08 rad and widths of 5 to 12 m over bumpy
tilted ground; 400 probes each anywhere across the width, sampled through `Terrain` after the
cook, plus the centre line at stations and the painted layer) and
`applying_roads_twice_gives_the_same_tiles_and_far_ground_is_untouched`.

**Settings.** None change; no terrain setting is about roads.

**Done when.** `cargo test -p euc_terrain -p euc_terrain_cook` and `cargo run -p xtask -- ci`
pass.

**Review.** No `HashMap`, `f32::sin`/`cos`/`tan`/`atan2` or other platform maths in the cook
(only `det::soft`). `RoadCellData::decode` cannot panic or allocate from an unchecked count. The
conform test fails if the flat margin beyond the road's edge is removed or the bank's sign is
flipped. Road meshes hold no vertex inside a junction's radius.

**Built (review).** As above. Provisional on: TERR-01 (review), MATH-04 (review).
Choices the module spec leaves open or that differ from its text, made here and for a person to
confirm:
- **Flat margin.** The ground is kept on the road's surface for 1.5 samples beyond the road's
  edge and ends before the falloff starts. Without it the outer strip of the road sits on quads
  that already slope away to the untouched ground (the gate test failed by 1.5 cm there), and
  the road mesh would float or sink along its edges.
- **Bank sign.** Positive `bank_rad` lowers the right edge, facing the way the spline was drawn.
- **Curve.** Centripetal Catmull-Rom only. The spec also names Bézier; `SplineRoad` has no
  field to choose it and no author needs it yet. The curve is `f32` relative to its first
  point, about 1 mm at 8 km from the start; longer roads should be split.
- **`SplineRoad`** carries an `id` (lane records name it) and its `RoadProfile` inline instead
  of an `AssetId` of a profile mesh; `lanes` is a `Vec`. The asset wrapper, its RON source and
  `terrain.spline_create` come with the editor data model (TERR-12). No `Reflect` derives yet.
- **Junctions are generated, not templates.** A junction is a fan pad between the arms' mouths,
  enough for T, cross and star junctions between `Road` splines. Authored templates
  (roundabouts, slip roads, multi-level interchanges) and hand overrides are not built; the
  spec's Risks lists junction complexity as open. Roads more than 1.5 m apart in height where
  they cross are taken to pass over one another, but the conform still flattens the ground
  under both: a bridge needs a way to switch the conform off for a stretch, which is not built.
- **Junction ids** are indices in the cook's junction list, which depends on the roads and
  their order: stable for one cook, not across edits.
- **Road data payload** (`MTRD` v1): lane runs carry their centre line as points, so
  navigation can build lanes from the payload alone with no crate edge and no spline maths.
  The spec's `lane_id` is the pair `(spline_id, lane)`. Lane change permissions, signal slots
  and parking spots are navigation's and population's to add.
- **Meshes** are plain indexed triangles per cell (`RoadMeshChunk`), not cluster meshes:
  geometry's cook does that when a WP wires it in. Nothing simplifies them (`meshopt` is not a
  dependency); `spacing_m` sets the density.
- **Rivers** conform and paint like roads (the spline is the bed) and get no mesh; emitting
  `WaterBody` input is environment rendering's and is not built. Rail conforms and extrudes
  like a road.
- **Incremental re-cook.** `apply_roads` returns the cells it changed; nothing yet diffs two
  versions of a road. The asset-pipeline processor that owns that comes with the WP that reads
  sources from disk.
- The payload kind's name and registration with world partition are TERR-02's.

Still open:
- Person check: the `MTRD` version 1 layout (the module spec asks for human review of payload
  format changes), with navigation's lane graph build (NAV) as its first reader.
- Person check: look at a cooked road in a viewport once TERR-04 draws terrain; no test here
  judges how the paint edge, the shoulder or a junction pad look.

### TERR-08 Persistent foliage

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-02, GEOM-05 | todo |

**Scope.** Cook-time scatter, instance payloads, geometry instancing and geometry-baked impostors.
Gate: `forest_dense` performance.

**Spec.** Task slicing step 9.

### TERR-09 GPU ground cover

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-08 | todo |

**Scope.** Grass and small plants scattered on the GPU with deterministic hashing. Gate: the
cross-vendor determinism test.

**Spec.** Task slicing step 10.

### TERR-10 Interaction field and foliage removal

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-09 | todo |

**Scope.** Bending and flattening from players and vehicles; removing foliage instances with a
replicated event.

**Spec.** Task slicing step 11.

### TERR-11 Nav and surface exports

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TERR-02, NAV-02 | todo |

**Scope.** Terrain into the navmesh builder's inputs and surface types for audio, VFX and tyres.
Gate: the nav integration test.

**Spec.** Task slicing step 12.

### TERR-12 Editor data model, agent surface and debug views

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-05, TERR-07 | todo |

**Scope.** Strokes, undo and re-cook as data (the brushes are world-editor WPs), `terrain.*` tools,
debug views of tiles, LODs and layers.

**Spec.** Task slicing steps 13 and 14.

### TERR-13 v2: mesh shaders, virtual foliage, deformation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | TERR-12 | todo |

**Scope.** Mesh-shader terrain path, GPU-ranked VT requests, cluster-based foliage, snow and mud
deformation with persistent tyre tracks.

**Spec.** Evolution path v2.

### TERR-14 v3: voxel patches and micro-displacement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | TERR-13 | todo |

**Scope.** Sparse voxel or SDF patches for caves and craters, streamed micro-displacement, seasonal
foliage from time and weather.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Terrain sampling is deterministic on CPU and agrees across tile edges.
2. GPU scatter uses deterministic hashing; the same seed gives the same instances on every vendor.
3. Terrain never blocks on IO; it arrives as world partition payloads.
