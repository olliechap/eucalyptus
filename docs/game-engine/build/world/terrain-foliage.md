# Terrain and foliage build spec (`euc_terrain`)

| | |
|---|---|
| Module spec | [world/terrain-foliage.md](../../modules/world/terrain-foliage.md) |
| Crates | `euc_terrain`, `euc_terrain_cook` |
| Level now | cooked tiles and sampling (TERR-01, review) |
| Next level | v1 (P4), v2 (P5 to P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

The cooked tile is built (TERR-01, review): `HeightfieldTile` with its `MTRT` payload writer and
reader, the `Terrain` resource with `sample` and `sample_batch`, and the cook's `SourceSet`, which
quantises float source tiles so neighbours agree on their shared edge bit for bit. Nothing
streams, collides or draws yet. The other work packages are outlines; each is expanded into a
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
| P4 | L | TERR-01, MATH-04 | todo |

**Scope.** Spline sampling, height conform, paint, mesh extrusion, junction templates and lane
metadata for vehicles' lane graph. Gate: the road conform property test.

**Spec.** Task slicing step 8.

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
