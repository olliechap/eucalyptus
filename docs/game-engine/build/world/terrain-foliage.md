# Terrain and foliage build spec (`euc_terrain`)

| | |
|---|---|
| Module spec | [world/terrain-foliage.md](../../modules/world/terrain-foliage.md) |
| Crates | `euc_terrain`, `euc_terrain_cook`, `euc_terrain_render` |
| Level now | cooked tiles and sampling (TERR-01, done), cell payloads (TERR-02, done), CDLOD drawing (TERR-04, done), layers drawn (TERR-05, done), roads (TERR-07, done), nav and surface exports (TERR-11, done), the persistent foliage cook (TERR-08, done), GPU ground cover (TERR-09, done), ground cover by splines and competitive clamps (TERR-19, review), ground cover shaded by a Foliage-domain material, with shadows (TERR-21, done), ground cover drawn as meshes (TERR-22, done), the interaction field and foliage removal (TERR-10, done), the editor data model, debug views and agent surface (TERR-12, done), its edit log's reader bounded by its input (TERR-30, done), source tiles on disk (TERR-20, done), torn saves refused (TERR-31, done), overlapping junctions merged (TERR-32, done), the cook through the derived-data cache (TERR-23, done), erosion (TERR-25, done), debug views captured as images (TERR-24, done), tiles and foliage in the cell arena (TERR-29, done) |
| Next level | v1 (P4), v2 (P5 to P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

The cooked tile is built (TERR-01, done): `HeightfieldTile` with its `MTRT` payload writer and
reader, the `Terrain` resource with `sample` and `sample_batch`, and the cook's `SourceSet`, which
quantises float source tiles so neighbours agree on their shared edge bit for bit. Roads are
built at cook time (TERR-07, done): `SplineRoad` and its curve, the height conform and paint
on source tiles, junctions, road and junction meshes per cell, and the `MTRD` road data (lane
runs and junctions) per cell. Terrain draws (TERR-04, done): `euc_terrain_render`'s
`TerrainFeature` mirrors resident tiles into a GPU tile pool and draws CDLOD patches into the
G-buffer and shadow depth. Layers are drawn (TERR-05, done): a world's `TerrainLayer`
table and each tile's weight maps blend per pixel into colour and roughness. The blend is drawn
by a material (MAT-10, review, in materials' build spec): `TerrainFeature` takes the material
runtime, its shader is the terrain domain's stage, layers can have colour, normal and surface
maps, and the ground is drawn with a Terrain-domain material or `standard.terrain`. Terrain streams (TERR-02,
review): the `terrain`, `terrain_hlod` and `foliage` payload kinds put tiles, far heightfields
and foliage instances into the world with their cells. The nav and surface exports are built
(TERR-11, done): a tile as a `TerrainNavGrid` of heights and per-quad areas that navigation's
`HeightGrid` source bakes from with no crate edge, a layer's `surface` and `nav_area`, and
`Terrain::surface_at`. Persistent foliage is cooked (TERR-08, done): `FoliageType`,
`ScatterRule` and `FoliagePlacement` as data, and the cook's `FoliageScatter`, a world-lattice
scatter thinned to each type's spacing that writes each cell's `MTFL` list the same alone or with
the whole world; `forest_dense` is its test world. Editing (TERR-12, done): a
`TerrainDocument` of authored sources, splines and foliage takes strokes, spline and foliage
edits with undo and redo, saves them as the `MTED` edit log and cooks only the stale region
again; debug views read the cooked ground as numbers and lines; the `terrain_*` agent surface
drives it in a headless session, and draws the level and weights views as pictures
(TERR-24, done). Generators write source tiles through `TerrainSourceWriter` (PROC-21, in
procedural generation's build spec, review), which replaces only the parts it wrote and nobody has
changed since. Characters and vehicles bend and flatten ground cover through an
interaction field around the camera, and trees, bushes and rocks are removed by a
position-keyed event kept through world partition's cell deltas (TERR-10, done). Nothing
collides yet, and no plugin wires
the kinds or the render feature into a client. The other work packages are outlines; each is expanded into a
full WP against the code as it stands when it starts.

Settings: 14 keys, 11 live (`terrain.lod_ranges_m`, `terrain.morph_ratio`,
`terrain.tile_pool_slots`, `terrain.layer_map_size`, `terrain.nav_steep_grade_pct`,
`foliage.impostor_distance_m`, `foliage.groundcover_distance_m`,
`foliage.groundcover_density_scale`, `foliage.groundcover_shadow_distance_m`,
`foliage.interaction_window_m`, `foliage.interaction_decay_s`). Each WP makes the keys it reads live.

## Work packages

### TERR-01 API skeleton, tile format and sampling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-01 | done |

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

**Built (review).** As above.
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
- Person check (delegated, Decision Maker, 2026-11-20): baseline met, rows equal the spec's budget rows (reviews/done-sweep/batch9-ruling-b.md B1).
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): bench_sample and bench_sample_batch medians on the reference machine against 30 ns / 0.15 ms targets.
- Person check (delegated, Decision Maker, 2026-11-20): the MTRT version 1 layout, the edge rules and the Built paragraph's choices: met, reviews/done-sweep/batch9-ruling-b.md B1.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-b.md` B1, with its release bench logged (`ci-logs/done-sweep/extra-b9.log`), the architect's and qa-lead's sign-offs (delegated) for its `layers.ron` rows and baseline rows, and the reference-machine benches carried to VER-20; record `reviews/done-sweep/TERR-01.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### TERR-02 Terrain cell payloads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-01, WPART-06 | done |

**Goal.** Terrain arrives and leaves with its cells. World partition streams three kinds of
terrain payload: a leaf cell's tile, a far heightfield over a cell of a higher level, and a leaf
cell's persistent foliage. While a cell is active its tile is a resident tile of the world's
`Terrain`, and `sample` reads the finest far heightfield where no leaf tile is resident.

**Read first.** Module spec: "Data flow", "Height sampling on CPU", "Foliage and scatter"
(persistent foliage), "Data formats and schemas" (foliage payload, HLOD heightfields), the
world-partition row of Integration points, the tile activation row of the budget table, module
rule 3 (terrain never blocks on IO) and the fuzz row of Testing. `CellPayloadKind` and
`Activation` in `euc_world/src/activate.rs`; `ScriptedIo` and the rig in
`euc_world/tests/activation.rs`; `ManifestBuilder` in `euc_world_cook`; `SourceSet` in
`euc_terrain_cook/src/lib.rs`.

**Change.**
- `euc_terrain`: `src/payload.rs` (the kinds), `src/foliage.rs` (instances, the `MTFL` payload,
  `FoliageInstances`); far heightfields in `src/terrain.rs`; `HeightfieldTile` accepts a cell of
  any level and gains `into_parts`; `tests/bench_activation.rs`; foliage cases in
  `tests/reader_robustness.rs`.
- `euc_terrain_cook`: `src/far.rs` (`SourceSet::cook_far`), `tests/payloads.rs`, and
  dev-dependencies on `euc_asset_db`, `euc_ecs` and `euc_world_cook` for that test.
- Module spec: the tile activation budget row names `bench_tile_activation`;
  `verify/baselines/reference/euc_terrain.json` gains its row.

**API.**

```rust
// euc_terrain
pub const TERRAIN_KIND: &str = "terrain";
pub const TERRAIN_HLOD_KIND: &str = "terrain_hlod";
pub const FOLIAGE_KIND: &str = "foliage";
pub struct TerrainTileKind { /* grid, staged tiles */ }
impl TerrainTileKind {
    pub fn tiles(grid: GridDesc) -> TerrainTileKind;     // "terrain", server-relevant
    pub fn far_tiles(grid: GridDesc) -> TerrainTileKind; // "terrain_hlod", client only
    pub fn staged(&self) -> usize;
}
impl CellPayloadKind for TerrainTileKind {}
pub struct FoliageKind { /* staged instance lists */ }
impl FoliageKind { pub fn new() -> FoliageKind; pub fn staged(&self) -> usize; }
impl CellPayloadKind for FoliageKind {}                  // "foliage", server-relevant
pub fn register_payload_kinds(activation: &mut Activation, grid: GridDesc)
    -> Result<(), WorldError>;

impl HeightfieldTile { pub fn into_parts(self) -> TileParts; } // cell: any level, slab 0
impl Terrain {
    pub fn insert_far_tile(&mut self, tile: HeightfieldTile)
        -> Result<Option<HeightfieldTile>, TerrainError>;
    pub fn remove_far_tile(&mut self, cell: CellId) -> Option<HeightfieldTile>;
    pub fn far_tile(&self, cell: CellId) -> Option<&HeightfieldTile>;
    pub fn far_cells(&self) -> impl Iterator<Item = CellId> + '_;
}

pub const FOLIAGE_MAGIC: [u8; 4] = *b"MTFL";
pub const FOLIAGE_VERSION: u16 = 1;
pub struct FoliageInstance {
    pub type_index: u16,
    pub offset: [f32; 3],   // from the cell's centre on the ground plane, height 0
    pub rotation_bits: u32, // smallest-three quaternion, 32 bits
    pub scale_code: u8,     // 2^((code - 128) / 32)
    pub flags: u8,
}
impl FoliageInstance {
    pub fn new(type_index: u16, offset: [f32; 3], rotation: Quat, scale: f32) -> FoliageInstance;
    pub fn rotation(&self) -> Quat;
    pub fn scale(&self) -> f32;
    pub fn position(&self) -> Vec3;
}
pub fn encode_scale(scale: f32) -> u8;
pub struct FoliageCellData { pub cell: CellId, pub instances: Vec<FoliageInstance> }
impl FoliageCellData {
    pub fn encode(&self) -> Vec<u8>;
    pub fn decode(bytes: &[u8]) -> Result<FoliageCellData, TerrainError>;
}
pub struct FoliageInstances { /* instance lists by cell */ }
impl Resource for FoliageInstances {}
impl FoliageInstances {
    pub fn insert(&mut self, data: FoliageCellData) -> Option<FoliageCellData>;
    pub fn remove(&mut self, cell: CellId) -> Option<FoliageCellData>;
    pub fn cell(&self, cell: CellId) -> &[FoliageInstance];
    pub fn instance(&self, id: FoliageInstanceId) -> Option<&FoliageInstance>;
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
}

// euc_terrain_cook
impl SourceSet {
    /// One far tile for every cell of `level` (1 to the top level, at most 7) over a source.
    pub fn cook_far(&self, level: u8) -> Result<Vec<HeightfieldTile>, TerrainCookError>;
}
```

**Steps.**
1. The kinds follow the callbacks' contract: `on_loaded` decodes and stages (a payload that
   does not decode, is for another cell, or is on the wrong level for its kind fails the cell
   with `WorldError::PayloadDecode`); `on_activate` moves the staged data into the world's
   resource, making the `Terrain` on the kind's grid or the `FoliageInstances` on first use;
   `on_deactivate` takes it out; `on_unloaded` drops what is still staged. Nothing reads a
   file or waits.
2. A far heightfield is a `HeightfieldTile` whose cell is of level 1 or higher: 129² samples
   at that cell's size over 128, the same payload. `Terrain` keeps far tiles apart from leaf
   tiles; `sample` walks up from the leaf cell to the first level with a resident far tile
   and reports `Hlod(spacing)`.
3. `cook_far(level)` builds, for each cell of the level over any source, a source tile from
   the leaf sources at every `2^level`-th sample (the owner's height, as for shared leaf
   samples), holes over leaf cells with no source, and at most the eight heaviest layers; then
   runs the leaf cook over a grid whose leaves are cells of that level, so far tiles of one
   level share their edges bit for bit.
4. Foliage: 20 bytes an instance as the module spec lays it out, sorted by type; the reader
   checks the exact length, finite offsets and the type order. The scale table is built from
   constants so it is the same on every machine.
5. The bench, and the budget row that names it.

**Tests.** In `euc_terrain/src/terrain.rs`: `sample_falls_back_to_the_finest_far_heightfield`.
In `tile.rs`: `new_refuses_parts_that_do_not_make_a_tile` also covers a far cell and
`into_parts`. In `foliage.rs`: `scales_are_log_encoded_to_within_two_percent`,
`an_instance_keeps_its_rotation_and_scale_through_quantising`,
`foliage_round_trips_through_its_payload`, `decode_refuses_damaged_foliage` and
`the_resource_holds_cells_and_finds_instances_by_id`. In
`euc_terrain/tests/reader_robustness.rs`:
`random_and_damaged_bytes_never_panic_the_foliage_reader` (6,000 seeded cases). In
`euc_terrain/tests/bench_activation.rs`:
`the_bench_cycle_makes_the_tile_resident_and_takes_it_out` and the ignored
`bench_tile_activation`. In `euc_terrain_cook/src/far.rs`:
`far_tiles_follow_the_ground_at_their_spacing`,
`far_tiles_share_their_edges_and_have_holes_over_missing_leaves`,
`a_coarser_level_covers_more_with_fewer_tiles_and_feeds_sampling` and
`levels_outside_the_grid_are_refused`. In `euc_terrain_cook/tests/payloads.rs`, on
`ScriptedIo` with a cooked manifest: `the_three_kinds_are_registered_under_their_names`,
`tiles_and_foliage_arrive_with_their_cells_and_leave_with_them`,
`a_far_heightfield_stands_in_until_the_leaf_tile_arrives`,
`a_server_loads_tiles_and_foliage_but_not_far_heightfields` and
`a_payload_that_is_not_a_tile_of_its_cell_fails_the_cell_and_leaves_nothing`.

**Settings.** None change.

**Done when.** `cargo test -p euc_terrain -p euc_terrain_cook` and `cargo run -p xtask -- ci`
pass; `cargo test --release -p euc_terrain --test bench_activation -- --ignored --nocapture`
prints a median under 0.3 ms.

**Review.** No kind reads a file, sleeps or blocks. A failed `on_loaded` leaves nothing in
the world or staged. `FoliageCellData::decode` cannot panic or allocate past the bytes given.
`euc_terrain` gained no dependency.

**Built (review).** As above.
Choices the module spec leaves open or that differ from its text, made here and for a person to
confirm:
- **A far heightfield is the tile format on a higher-level cell**, not a format of its own:
  one reader, one cook path, and shared edges for free. The spec's baked albedo and normal
  thumbnail (the virtual texture's mip tail) is not in it; it belongs with the virtual texture
  (TERR-06). `HeightfieldTile` therefore no longer refuses cells above level 0; `Terrain`
  keeps the two apart.
- **Levels**: `cook_far` takes any level from 1 to the top (at most 7, where a far quad is one
  leaf cell). The spec names 4, 16 and 64 m spacing on L2 to L7 cells; which levels a world
  cooks is the caller's choice.
- **Servers** load `terrain` and `foliage` and skip `terrain_hlod`.
- **Foliage scale** is `2^((code − 128) / 32)`: 1/16 to just under 16 in steps of 2.2%.
  **Instance ids** are indices in the cell's list, so a re-cook that reorders a cell changes
  them; TERR-08, which writes the lists (by type, then Morton order), owns keeping them stable.
- **Data layers**: a kind takes its payload from any layer; if a cell has the same kind in two
  loaded layers the last one loaded wins. Nothing cooks terrain into a data layer yet.
- **A tile that does not fit the world's grid** at activation is left out rather than failing
  the cell, because the cell's entities already exist by then; `on_loaded` cannot check it
  without the world's grid being the kind's, which it is in every correct cook.
- **No plugin.** `register_payload_kinds` is a function on `Activation`; a `TerrainPlugin`
  that calls it and adds the render feature waits for world partition's own plugin (its
  runtime wiring is not built yet) and for the client's feature list.
- **The render feature does not draw far heightfields** yet: it mirrors leaf tiles only.
- The bench covers decode, staging and the `Terrain` insert and removal; the collider half of
  the budget row came with TERR-03. No `euc.terrain.activate` span is emitted: the kinds are
  called on the thread that runs activation, and a span needs a diagnostics dependency the
  shared crate does not have. On the build container the median was 0.011 ms.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): the bench_tile_activation row in verify/baselines/reference/euc_terrain.json (0.15 ms target, 0.3 ms hard limit, equal to the module row) and the budget row naming it: met (qa-lead sign-off), ci-logs/done-sweep/extra-b13.log L19; reviews/done-sweep/batch13-ruling-b.md B2.
- Person check (delegated, Decision Maker, 2026-11-21): MTFL version 1 (20-byte header with zero reserved field, 20-byte instances as the module spec lays them out, exact length, types ascending, finite offsets): met, reviews/done-sweep/batch13-ruling-b.md B2.
- The terrain kinds do not implement the data-layer callbacks (WPART-10): a terrain payload in a data layer that arrives on a live cell replaces the base tile through `on_activate` until the cell goes. Nothing cooks terrain into a layer yet.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-b.md` B2, with the qa-lead sign-off (delegated) for `verify/baselines/reference/euc_terrain.json` and both person checks met (delegated); the release bench is `ci-logs/done-sweep/extra-b13.log`:15 to :24 (median 0.0087 ms against 0.3 ms); record `reviews/done-sweep/TERR-02.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### TERR-03 The ground's colliders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-02, PHYS-06b, PHYS-84 | review |

**Goal.** Things stand on streamed terrain. While a cell is active, its ground is a height field in the session's
`PhysicsWorld`: the same surface that `Terrain::sample` reads and LOD 0 draws, with its holes, and with each
quad's physics material on every query hit.

**Read first.** `reviews/terr03-ruling.md` and `reviews/terr03-addendum-ruling.md`. Module spec: "Collision, nav and surface exports", "Threading and
memory", invariants 1, 3 and 7. `euc_terrain/src/payload.rs` and `tile.rs`. `euc_world_physics/src/kind.rs`, whose
pattern this follows. `euc_physics_format`'s `HeightField`. `euc_physics/src/cooked.rs`, `static_batch.rs`, and
`material_of` in `query.rs`. PHYS-02 and PHYS-06b in the physics build spec.

**Change.**
- `euc_physics`: `src/cooked.rs`, `src/query.rs`, `src/world.rs`, `src/static_batch.rs`: a cooked height field's
  cell materials reach query hits. `tests/materials.rs`.
- `euc_terrain/Cargo.toml`: feature `physics = ["dep:euc_kernel", "dep:euc_physics", "dep:euc_physics_format",
  "dep:tracing"]`, not a default. The crate names itself in its dev-dependencies with the feature on, as
  `euc_physics` does for `test-faults`.
- `euc_terrain/src/collider.rs` (new, under the feature): the tile's batch, the preparing job, `TerrainColliders`
  and `StreamedGround`. `src/payload.rs`: the kind drives them. `src/types.rs`: `TerrainError::NoSurfaceMaterial`.
- `euc_terrain/tests/colliders.rs` (new), `tests/bench_activation.rs`.
- `euc_terrain_cook/tests/colliders.rs` (new): cells streamed with their ground. The feature and `euc_physics` are
  dev-dependencies there.

**API.**

```rust
// euc_terrain, feature `physics`
/// How the ground is put into physics.
#[derive(Clone, Debug)]
pub struct TerrainColliders { /* private */ }

impl TerrainColliders {
    /// Every quad has the default material.
    pub fn new() -> TerrainColliders;
    /// Each layer's material is the one with the lowest id whose `surface` is the layer's.
    /// A layer with a surface that no material has is refused.
    pub fn from_layers(layers: &[TerrainLayer], materials: &MaterialTable)
        -> Result<TerrainColliders, TerrainError>;
    #[must_use]
    pub fn with_material(self, layer: TerrainLayerId, material: PhysicsMaterialId) -> Self;
    /// The collision layer of the ground: 0 unless set.
    #[must_use]
    pub fn on_layer(self, layer: CollisionLayer) -> Self;
    /// The `user_tag` of every hit on the ground: 0 unless set.
    #[must_use]
    pub fn with_user_tag(self, tag: u32) -> Self;
}

impl TerrainTileKind {
    /// Leaf tiles also bring their colliders. A far tile never does.
    #[must_use]
    pub fn with_colliders(self, colliders: TerrainColliders) -> TerrainTileKind;
}

/// `register_payload_kinds`, with the ground in physics.
pub fn register_payload_kinds_with_colliders(
    activation: &mut Activation, grid: GridDesc, colliders: TerrainColliders,
) -> Result<(), WorldError>;

/// The resource that says which cells have their ground in physics.
#[derive(Debug, Default)]
pub struct StreamedGround { /* private */ }
impl StreamedGround {
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_;     // ascending
    pub fn batch(&self, cell: CellId) -> Option<StaticBatchId>;
    pub fn memory_bytes(&self) -> usize;
    /// Times physics refused a tile's batch, each logged with why.
    pub fn refused(&self) -> u64;
}

// euc_terrain, always
TerrainError::NoSurfaceMaterial { layer: String, surface: u16 }
```

**Steps.**
1. **Cell materials in `euc_physics`.** `CookedShapeRef::decode` also keeps a height field's `materials`, one per
   cell, in the backend's order: cell `(row, col)` at `col * (rows - 1) + row`. Attaching a cooked field and
   preparing a batch both pass them to the query entry. `QueryEntry::material_of(id)` reads `id % cells` for a
   height field, which covers both triangles and their back faces, and `id` for a mesh as now.
   `exact_hit` and `ray_hit` take a field's material from the triangle's number. In `ray_hit`'s fallback to the
   backend's own ray, that number is `hit.subshape`. `RayHit::feature` does not change.
   `CookedShapeRef::triangle_materials` stays a mesh's only. A `ColliderDesc` that gives a field
   `triangle_materials` is still refused.
2. **`SceneQuery::triangles`** passes a field's own triangle number instead of the running count. The order of the
   triangles does not change: columns outside, rows inside, first triangle then second.
3. **The tile's batch.** Rows are the tile's Z and columns its X. `scale` is `[size, 1, size]`, heights are the
   tile's `u16`s, `height_min` is 0 and `height_step` is `height_scale_m`. The hole bytes go into words, or `None`
   when nothing is cut. The materials are each quad's layer looked up in `TerrainColliders`. The batch's origin is
   the cell's middle on X and Z and `height_offset_m` on Y. The part has no offset or turn, and `layer_ids[0]`'s
   material. When every quad has one same material, the part takes that one and the field's `materials` is `None`.
4. A layer that `TerrainColliders` does not know gets the default material, with one warning per layer id that
   names it.
5. **`on_loaded_staged`.** The tile is decoded and staged as now. With colliders on, a missing `PhysicsWorld` fails
   the load and says so. The kind copies what step 3 needs, about 50 KB, and a `Background` job tagged
   `MemTag::Physics` builds, encodes and prepares the batch for that world's region grid, or for its origin when
   it has no grid. With no workers, or in an ordered job mode, it is done on the spot.
6. **`staged_ready`** says yes when the job has ended. An error fails the cell. One about regions names
   `physics.region_size_m`. A panicked job is an error too.
7. **`on_activate`.** The tile goes into `Terrain`. Only if `Terrain` took it does its batch go in, after the batch
   the cell already has comes out: a data layer's tile replaces both. A batch that physics refuses is logged and
   counted, and the tile stays.
8. **`on_deactivate`** takes the batch out with the tile. `on_unloaded` cancels a job that has not started, and a
   job frees the batch where one can.
9. Docs, below.

**Tests.** Seeded, and each with the control named here.

In `euc_physics/tests/materials.rs`, on a field of 5 by 8 samples, so that rows and columns cannot be swapped
unnoticed, with a different material in every cell and one hole:
- `a_height_fields_hits_report_the_cells_material`: a ray and a ball's sweep in both triangles of every cell, and
  a capsule's sweep over 5 cells, for a collider and for a batch part. The hole's cell is missed.
- `triangle_queries_carry_each_cells_material`: every triangle's material is that of the cell its middle is in,
  with the hole before most of them.
- `a_height_field_without_cell_materials_keeps_one`.

In `euc_terrain/tests/colliders.rs`:
- `the_collider_is_the_sampled_surface`: a tile whose heights go up and down by 1 m from sample to sample, 150 km
  out on a region grid. 2,000 rays straight down, on quad middles, on edges and at random: each is within 1 mm of
  `Terrain::sample`. Control: at every quad's middle the other diagonal's height is at least 0.1 m away.
- `neighbours_leave_no_gap`: 500 rays on the edge that two tiles share and 1 on the corner that four do, all hit,
  within 1 mm.
- `every_quad_reports_its_layers_material`: 4 layers, 16,384 rays, one a quad at its middle. Cut quads are
  missed. The material's `surface` equals `Terrain::surface_at`.
- `a_layers_material_is_found_by_its_surface`: the lowest id wins, `with_material` overrides it, and an unknown
  surface is refused by the layer's name.
- `a_hero_tile_gets_its_collider`: 513 samples, 200 rays within 1 mm.
- `spheres_rest_on_the_ground` (the gate): 1,000 balls of 0.25 m dropped from 1 m on four tiles of seeded ground
  with grades up to 20%. Balls do not touch each other, and have an angular damping of 5. After 300 steps at
  60 Hz, the distance from each ball's middle to the nearest of the triangles around it, worked out by the test
  from the tiles, is the radius within 1 cm, and no ball is under the ground. Measure it as this distance, not
  as a height above `sample`: on a slope the two differ. Control: the test fails with the batch 2 cm lower.

In `euc_terrain_cook/tests/colliders.rs`, on `ScriptedIo`:
- `the_ground_comes_and_goes_with_its_cell`, with 0 and 2 workers: no hit before the cell is `Active`, a hit in
  the tick it is, none after it leaves, and the physics state hash is the one from before. Both runs' hits are
  equal.
- `a_server_has_the_ground_and_far_tiles_have_none`.
- `a_cell_without_a_physics_world_fails`, and without `with_colliders` it loads as today.
- `a_layers_tile_replaces_the_base_tiles_collider`: one batch after the switch, at the new height.
- `unloading_while_the_job_waits_leaves_nothing`.

`bench_tile_activation` now includes the collider, prepared on the spot, so that one number is the row's.

**Settings.** None. **Goldens.** None change. If a physics golden or state hash moves, stop: step 1 changes only
what a hit reports.

**Done when.**
- `cargo test -p euc_physics -p euc_terrain -p euc_terrain_cook -p euc_world_physics`.
- `cargo check -p euc_terrain`, and `cargo tree -p euc_terrain -e normal` shows no `rapier3d`.
- `cargo test --release -p euc_terrain --test bench_activation -- --ignored --nocapture`, with its figures in
  **Built**. Over the row's 0.3 ms limit this may go to `review` and not to `done`
  (`reviews/terr03-addendum-ruling.md`).
- `cargo run -p xtask -- ci --affected --test-jobs 4`.

**Review.** The tick thread copies and inserts, and nothing else that grows with the tile. No hit on a mesh or on
a field without cell materials changes. The gate measures distance to triangles. Nothing in the default build of
`euc_terrain` names physics.

**Not in scope.** Colliders for trees and rocks (TERR-44). Friction and restitution per quad (PHYS-83). Far tiles.
A tile edited while its cell is live. Water. Turning the feature on in a game or in the engine tools.

**Built (review).** `bench_tile_activation`, the whole cycle with the collider prepared on the spot, takes 0.15 to
0.20 ms, the median in release on a 4-core container over four runs, for a target of 0.15 ms and a limit of 0.3. It
took 0.58 ms until PHYS-85. With 2 workers the thread that ticks pays 0.021 ms at the load and 0.010 ms from activate
to unload. A hero tile takes 3.1 ms on the spot (9.7 before PHYS-85); no row covers it. The reference runner has
measured none of this. A browser build, which has no workers, pays all of it in the tick that loads the cell.

Where it differs from the text above, or adds to it (`reviews/terr03-addendum-ruling.md`):
- **Contact forms** were made on the thread that ticks at every insert. PHYS-84 mended that first.
- **A shape sweep's hit** on a height field carries triangle 0 whatever it met, so the cell comes from the hit's own
  point, and only where a field has cell materials. Rays carry the number that the ruling describes.
- **A data layer's tile** replaces the ground only when that layer goes live, and only by that layer's own tile. One
  given up before then is dropped, and the heap charge is the resident tile's again. A layer's tile that did go live
  stays until the cell goes, as TERR-02 recorded.
- **The job starts last,** so a tile that fails to load leaves no batch behind.
- The gate's worst error is 0.34 mm over 1,000 balls, for a limit of 1 cm.
- Tests beyond the list: `a_sweep_that_starts_in_the_ground_reports_a_cell_it_touches`,
  `a_kind_without_colliders_puts_none_in_physics`, `a_character_stands_on_the_cells_material` (`euc_physics`), and
  `euc_terrain/tests/layer_ground.rs` for the data layers and the failed load.

Still open:
- Person check: the reference runner gives `bench_tile_activation`, which PHYS-85 brought under its limit here.
- A layer's staged tile that another layer's tile replaces is lost, even if the newer one is then given up: the first
  layer goes live without its tile (TERR-02's "the last one loaded wins").

**Spec.** Terrain-foliage: Task slicing step 4, the physics row of Integration points, invariants 1 and 7.

### TERR-04 CDLOD render feature

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-01, REND-06 | done |

**Goal.** A renderer with the terrain feature draws the resident tiles of a `Terrain`: one
instanced draw per view of patches whose level of detail follows distance, blended between
levels so nothing pops and no crack opens where levels meet, into the G-buffer and the shadow
depth, with holes cut out.

**Read first.** Module spec: What to build items 2, 5 and 18, "Heightfield and LOD", "Threading
and memory", the renderer row of Integration points, the terrain GPU and CPU rows of the budget
table, TERRAIN-D2 and TERRAIN-D7, invariants 1, 5 and 7 and the first Known trap; Strugar's
CDLOD paper (2010). `RenderFeature`, `PrepareContext` and `BuildContext` in
`euc_renderer/src/feature.rs`; the G-buffer layout in `euc_renderer/src/deferred.rs`;
`euc_char_render/src/feature.rs` (a feature that draws into the G-buffer and the shadow depth
with raw `euc_rhi` pipelines); `euc_env_render/tests/gpu.rs` (a headless GPU test);
`euc_terrain/src/tile.rs`; `xtask/src/sides.rs` (why the feature is a crate of its own).

**Change.**
- New crate `crates/rendering/euc_terrain_render` (`side = "client"`, `ships = true`,
  `unsafe_code = "forbid"`; dependencies `euc_ecs`, `euc_math`, `euc_reflect`, `euc_renderer`,
  `euc_rhi`, `euc_terrain`, `euc_world`): `src/lib.rs`, `src/select.rs`, `src/shader.rs`,
  `src/feature.rs`, `tests/gpu.rs`.
- Workspace member and `[workspace.dependencies]` entry; `layers.ron`: the crate at L3 with
  peer edges to `euc_terrain`, `euc_world` and `euc_renderer`.
- `euc_terrain`: `Terrain::revision` and `Terrain::tile_revision`, so a mirror of the tiles
  can tell what changed.
- Module spec: `euc_terrain_render` in Crate(s), which is also where the settings check looks
  for the crates that read the module's settings.

**API.**

```rust
// euc_terrain
impl Terrain {
    pub fn revision(&self) -> u64;                         // grows on every insert and remove
    pub fn tile_revision(&self, cell: CellId) -> Option<u64>;
}

// euc_terrain_render
pub const PATCH_QUADS: i32 = 16;
pub const LEAF_NODE_SAMPLES: i32 = 32;
pub const MAX_LOD_LEVELS: usize = 8;
pub struct LodConfig { /* ranges, levels, morph ratio */ }
impl Default for LodConfig { /* the settings' defaults */ }
impl LodConfig {
    pub fn new(ranges_m: &[f32], morph_ratio: f32) -> Option<LodConfig>;
    pub fn parse(text: &str, morph_ratio: f32) -> Option<LodConfig>; // "[32, 64, 128]"
    pub fn levels(&self) -> usize;
    pub fn ranges_m(&self) -> &[f32];
    pub fn morph_ratio(&self) -> f32;
    pub fn with_morph_ratio(self, morph_ratio: f32) -> LodConfig;
    pub fn range_m(&self, level: usize) -> f32;
    pub fn top_node_samples(&self) -> i32;
    pub fn morph(&self, level: usize, distance_m: f32) -> f32;
}
pub struct Patch { pub x: i32, pub z: i32, pub level: u32 }
impl Patch { pub fn size(&self) -> i32; }
pub trait PatchSource {
    fn height_bounds(&self, x: i32, z: i32, size: i32) -> Option<(f32, f32)>;
    fn visible(&self, min: [f32; 3], max: [f32; 3]) -> bool { true }
}
pub fn select_patches<S: PatchSource>(cfg: &LodConfig, spacing_m: f32, eye: [f32; 3],
    window_samples: i32, source: &S, out: &mut Vec<Patch>);
pub fn morphed_vertex(cfg: &LodConfig, spacing_m: f32, eye: [f32; 3], level: u32, x: i32,
    z: i32, height: &impl Fn(i32, i32) -> Option<f32>) -> Option<[f32; 3]>;

pub const TERRAIN_PASS: &str = "terrain.draw";
pub const TERRAIN_SHADOW_PASS: &str = "terrain.shadow_depth";
pub const KEYS: &[&str]; // the settings the feature reads
pub const PATCH_VERTICES: u32 = 1536;
pub const TERRAIN_WGSL: &str;
pub enum TerrainDebugView { Off, Lod }
pub struct TerrainRenderConfig {
    pub pool_slots: u32, // default 1024
    pub lod: LodConfig,
    pub debug_view: TerrainDebugView,
}
pub struct TerrainFeature { /* the pool mirror, this frame's window, scratch buffers */ }
impl TerrainFeature {
    pub fn new(config: TerrainRenderConfig) -> TerrainFeature;
    pub fn config(&self) -> &TerrainRenderConfig;
    pub fn set_lod(&mut self, lod: LodConfig);
    pub fn set_debug_view(&mut self, view: TerrainDebugView);
    pub fn sync(&mut self, terrain: &Terrain); // extract calls it with the world's Terrain
    pub fn pooled_tiles(&self) -> usize;
    pub fn dropped_tiles(&self) -> u64;
}
impl RenderFeature for TerrainFeature { /* name "terrain" */ }
```

**Steps.**
1. The crate. It is separate from `euc_terrain` because the side check refuses a shared crate
   any dependency on a client crate, optional ones included, so the module spec's `client`
   feature cannot be built as written.
2. Selection (`select.rs`), on the CPU as in Strugar's paper. The terrain around the eye is a
   window of samples. A patch is 16 × 16 quads of `2^level` samples; a level-`L` node is 2 × 2
   patches. From each coarsest node down: a node beyond its level's range is refused; a node
   within the finer level's range hands each quarter to that level, and any quarter that level
   refuses is drawn as one patch of this level. Bounds come from each tile's lowest and highest
   height, so a patch of level `L` lies wholly beyond range `L - 1`. A frustum test drops
   patches out of view.
3. Morphing (`morphed_vertex`, and the same code in WGSL). A vertex blends towards the vertex
   it merges into on the next level's grid by how far its distance from the eye is through
   the last `morph_ratio` of its level's band. Once fully blended it **is** that coarser
   vertex and blends on by that vertex's own distance. A vertex's place therefore depends on
   its sample and its distance alone, not on the patch that draws it, which is what closes the
   seams between levels whatever the ranges are. The blend ends at 0.999 of the range so
   rounding cannot leave a boundary vertex a hair short.
4. The tile pool: three texture arrays with one layer per tile (`R16Uint` 129² heights,
   `Rg8Unorm` 129² octahedral normals, `R8Unorm` 128² quad flags: layer slot and hole bit).
   `sync` diffs the terrain against the pool by revision and stages changed tiles; `prepare`
   uploads them. A hero tile is drawn at the standard density (every fourth sample).
5. Each frame `prepare` places the window (whole coarsest nodes and whole cells around the
   main view's cell, at most 128 cells a side), writes the tile table (window cell to pool
   slot) and each slot's height offset relative to the scene origin, so the shader works in
   small `f32` numbers anywhere in the world. Levels are measured from the main view for
   every view of the frame.
6. `build`, per view: select into a reused vector, write the patches after the previous
   view's in one buffer, and add one raster pass at `VisibilityBuffer` that draws
   `PATCH_VERTICES` vertices per instance with no vertex buffer. The vertex shader finds a
   sample's tile through the table (a sample on a tile edge belongs to any resident tile it
   touches) and loads its height. The fragment shader discards off-tile and hole fragments,
   blends the four cooked normals around the fragment and writes the G-buffer; shadow views
   use a depth-only pipeline with the same discards.
7. Settings: `terrain.lod_ranges_m`, `terrain.morph_ratio` and `terrain.tile_pool_slots`
   through `apply_setting`; the pool size is fixed once the feature is registered.

**Tests.** In `select.rs`: `ranges_parse_from_the_settings_text`,
`morph_is_zero_before_the_zone_and_one_at_the_range`,
`patches_cover_the_terrain_in_range_exactly_once` (40 seeded eyes over hills with missing
tiles, against an independent count), `a_patch_is_no_coarser_or_finer_than_its_distance_allows`,
`patches_out_of_view_are_dropped`,
`neighbouring_patches_share_their_edge_vertices_after_morphing` (the crack proof: 30 seeded
cases over 60 m hills with three sets of ranges, some far shorter than the nodes; every border
vertex of every patch must be, bit for bit, where a no-finer patch that touches it puts one of
its own) and `a_vertex_far_inside_its_level_does_not_move`. In `feature.rs`:
`sync_mirrors_the_terrain_and_reuses_slots`, `a_full_pool_drops_tiles_and_counts_them`,
`tiles_are_staged_as_the_pool_stores_them` (hero tiles included),
`the_window_is_whole_nodes_around_the_eye_relative_to_the_origin`,
`the_default_window_fits_the_tile_table` and
`settings_change_the_levels_and_the_pool_until_it_exists`. In `tests/gpu.rs`, on whatever
adapter is present (lavapipe here; they return early with none):
`terrain_fills_the_view_without_gaps_across_levels_of_detail` (five views over hills that
cross all four levels and their blend zones: no empty pixel, and at least four level colours
in the level view), `holes_and_missing_tiles_are_where_the_terrain_says` (world points
projected on the CPU: a hole and a missing tile are empty to their edges, the ground around
them is drawn), `a_view_from_below_and_an_empty_terrain_draw_nothing` and
`a_shadow_view_beside_the_main_view_renders`. In `euc_terrain/src/terrain.rs`:
`insert_replace_and_remove` also checks the revisions.

**Settings.** `terrain.lod_ranges_m`, `terrain.morph_ratio` and `terrain.tile_pool_slots`
become `live: true`. `terrain.debug_view` stays as it is: only its level view is drawn, and
only through `set_debug_view`.

**Done when.** `cargo test -p euc_terrain_render -p euc_terrain` and `cargo run -p xtask --
ci` pass, with the GPU tests run on an adapter, not skipped.

**Review.** `euc_terrain` and `euc_terrain_cook` gained no dependency (`xtask check-server`,
the side check). `terrain_vertex` in WGSL and `morphed_vertex` are the same steps in the same
order. The crack test fails if a vertex blends by its patch's level only (drop the loop) or if
the distance is not taken again from the coarser vertex. Nothing in `prepare` or `build`
allocates once the scratch buffers have grown, except the pass closure the graph requires
and the seven-entry binding list it owns.

**Built (review).** As above.
Choices the module spec leaves open or that differ from its text, made here and for a person to
confirm:
- **A client crate, not a `client` feature**, for the reason in step 1; it follows
  `euc_weather` and `euc_env_render`.
- **Selection on the CPU.** The spec has the quadtree walked on the GPU. The walk is a few
  hundred nodes a view, written into a reused buffer and drawn with one instanced call, which
  is how the CDLOD paper does it; a GPU walk would need a compute pass and an indirect count
  for no gain at this size. If the CPU budget (0.2 ms) is ever at risk it can move.
- **Continuous morph.** The paper blends a vertex by its patch's level only, which is
  crack-free only when every range is much longer than its nodes; the settings' defaults
  (32 m range, 32 m nodes) break that. Blending on through the levels by distance holds for
  any ranges, at the cost of a few more height loads for far vertices.
- **Triangle split** is TERR-01's (from `(i + 1, j)` to `(i, j + 1)`), so LOD 0 is the surface
  `sample` returns. Normals come from the cooked normal map, blended per pixel, so shading
  does not change with the level.
- **The ground is plain grey** (albedo 0.35, roughness 0.9) until TERR-05 draws layers. The
  G-buffer id is 0: terrain is not an instance of the GPU scene, so picking does not see it.
- **Hero tiles** draw at 1 m: the pool holds 129² layers only. Their finer samples wait for a
  second pool or the mesh-shader path (TERR-13).
- **The pool is first come, first served.** Tiles past `terrain.tile_pool_slots` are not
  drawn and are counted (`terrain.tiles_dropped`); evicting by distance comes with streaming
  (TERR-02), which decides what is resident.
- **Far terrain stops at the last range**: HLOD heightfields that carry the quadtree to the
  horizon come with TERR-02's `terrain_hlod` kind.
- **No client wiring.** Nothing adds the feature to `euc_client` or a plugin yet, because no
  world has a `Terrain` resource until TERR-02 streams one; `TerrainPlugin` does both. Until
  then the lean-build table in `xtask check-server` needs no row for the crate.
- **Motion vectors** take the ground as still, and do not account for a scene origin rebase
  between two frames (REND-10 owns rebasing).
- A few triangles at the very end of a blend zone are almost collapsed and can face
  backwards; they are hidden by back-face culling from above and can show as single pixels
  from under the ground.
- The window is rebuilt every frame (a table of at most 16,384 entries and one entry per pool
  slot), which keeps origin changes and tile changes out of the bookkeeping.

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): measure terrain.draw on the reference GPU against the budget (0.6 ms, hard limit 1.0 ms) and the CPU cost of prepare and build against 0.2 ms; a software adapter cannot.
- Carried to TERR-15 (delegated review, Decision Maker, 2026-11-20): golden views of the CDLOD terrain across levels (goldens is a protected area). The gate's "crack-free golden views" is met here by the crack proof on the CPU and the no-empty-pixel GPU test.
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-20): look at the blend between levels in motion; popping is a matter of the eye, not of a test.
- Person check (delegated, Decision Maker, 2026-11-20): the `layers.ron` rows for `euc_terrain_render`: met, reviews/done-sweep/batch10-ruling-b.md B2.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-b.md` B2 (sample, passed), with the architect's `layers.ron` sign-off (delegated), TERR-16 filed, and its checks carried to VER-20, TERR-15 and VER-23; record `reviews/done-sweep/TERR-04.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### TERR-05 Material layers and weight maps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-04 | done |

**Goal.** Painted ground shows. A world has a table of up to 16 `TerrainLayer`s, each tile
blends up to eight of them by its weight maps, and the terrain feature writes the blend's
colour and roughness into the G-buffer for every pixel, with no virtual texture.

**Read first.** Module spec: What to build item 4, "Terrain virtual texture" (what this WP
does without), the API sketch (Layers), TERRAIN-D3 and the eight-layer Known trap. The layer
slots of `HeightfieldTile` in `euc_terrain/src/tile.rs`; the cook's layer packing in
`euc_terrain_cook/src/lib.rs`; `euc_terrain_render/src/feature.rs` and `shader.rs`.

**Change.**
- `euc_terrain`: `src/layer.rs` (`TerrainLayer`), the layer table on `Terrain`,
  `TerrainError::BadLayer`.
- `euc_terrain_render`: `src/layers.rs` (`blend_layers`, the shader's CPU twin); two weight
  texture arrays and a layer table buffer in the feature; the blend in the fragment shader;
  `TerrainDebugView::Weights`; layer cases in `tests/gpu.rs`.

**API.**

```rust
// euc_terrain
pub const MAX_WORLD_LAYERS: usize = 16;
pub struct TerrainLayer {
    pub id: TerrainLayerId,
    pub name: String,
    pub base_color: [f32; 3],          // linear RGB, 0 to 1
    pub roughness: f32,                // 0 to 1
    pub tiling_m: f32,
    pub height_blend_contrast: f32,    // 0 to 1
    pub accepts_wetness: bool,
    pub accepts_snow: bool,
}
impl TerrainLayer {
    pub fn new(id: TerrainLayerId, name: &str, base_color: [f32; 3]) -> TerrainLayer;
    pub fn validate(&self) -> Result<(), TerrainError>;
}
impl Terrain {
    pub fn set_layers(&mut self, layers: Vec<TerrainLayer>) -> Result<(), TerrainError>;
    pub fn layers(&self) -> &[TerrainLayer];
    pub fn layer(&self, id: TerrainLayerId) -> Option<&TerrainLayer>;
}
// TerrainError gains BadLayer(&'static str)

// euc_terrain_render
pub const UNPAINTED_COLOUR: [f32; 3] = [0.35, 0.35, 0.35];
pub const UNPAINTED_ROUGHNESS: f32 = 0.9;
pub const CONTRAST_POWER: f32 = 8.0;
pub fn blend_layers(weights: [f32; 8], layers: [Option<&TerrainLayer>; 8]) -> ([f32; 3], f32);
// TerrainDebugView gains Weights
```

**Steps.**
1. `TerrainLayer` as plain data and the world's table on `Terrain` (at most 16 valid layers,
   no id twice; setting it moves the revision on).
2. The blend: each layer counts with its weight raised to `1 + 8 × contrast`, and the surface
   is the average of the layers' colours and roughnesses by those shares; no weight at all is
   the unpainted grey. A slot whose layer the table lacks counts for nothing.
3. The feature: two more texture arrays in the pool (`Rgba8Unorm` 129², one per weight plane),
   uploaded with the tile; the layer table in a uniform buffer written every frame; each
   slot's eight layer indices into the table packed as bytes into the spare half of its
   parameters, rewritten every frame, so a new table needs no tile to be uploaded again.
4. The fragment shader blends each weight plane's four texels around the fragment, as it does
   normals, and reads the second plane only for tiles that use it.
5. `TerrainDebugView::Weights` shows the first plane's first three slots as red, green, blue.

**Tests.** In `euc_terrain/src/layer.rs`:
`a_plain_layer_is_valid_and_bad_numbers_are_named` and
`a_table_holds_sixteen_layers_with_different_ids`. In `terrain.rs`:
`the_layer_table_is_checked_and_found_by_id`. In `euc_terrain_render/src/layers.rs`:
`layers_without_contrast_blend_by_their_weights`,
`contrast_holds_a_layer_back_until_its_weight_is_high` and
`unpainted_ground_and_layers_the_world_lacks_are_grey`. In `feature.rs`:
`layers_reach_the_shader_by_their_place_in_the_worlds_table`, and
`tiles_are_staged_as_the_pool_stores_them` also checks the weights. In `tests/gpu.rs`:
`layers_blend_by_their_weights_into_the_albedo` (a tile painted in both weight planes, with
slots the table lacks; seven points against `blend_layers` in sRGB),
`contrast_sharpens_a_layers_edge` and `the_weights_view_shows_the_first_plane`.

**Settings.** None change. `terrain.debug_view` stays not live: its `weights` and `lod` views
are drawn but only through `set_debug_view`, and its `surface` and `density` views are not
built.

**Done when.** `cargo test -p euc_terrain -p euc_terrain_render` and `cargo run -p xtask --
ci` pass, with the GPU tests run on an adapter.

**Review.** The WGSL `blend_layers` and the Rust one are the same sum. A tile whose layer the
world lacks draws without it and without reading past the table. The pool's memory: the two
weight arrays add 133 KB a slot.

**Built (review).** As above.
Choices the module spec leaves open or that differ from its text, made here and for a person to
confirm:
- **A layer's surface is a colour and a roughness.** The spec's `TerrainLayer` has a material
  and a physics material by asset reference. The terrain material domain is MAT-10 (not
  built) and the physics material comes with the collider export (TERR-03), so the layer
  carries inline surface values until then; `tiling_m` is kept and uploaded but nothing
  samples a texture yet. It is plain data on `Terrain`, not an asset, and has no `Reflect`
  derive.
- **Blend contrast by weight, not by a height texture.** The spec's height-based blending
  needs each layer's height map. Until layers have textures, contrast raises the layer's
  weight to a power, which sharpens its edge the same way and is the same on every machine.
- **Weights are not reconciled across tile edges** (TERR-01 left this here): a tile shades
  with its own weights, so two tiles agree on an edge when their sources do, which the road
  paint and any one writer guarantee. Taking the owner's weights, as heights do, could add a
  ninth layer to a tile.
- **The pool costs 218 KB a slot** with the weights (224 MB at 1,024 slots), inside the
  module's GPU budget; the second plane is stored for every tile though most use four layers
  or fewer.
- **Golden views** are again not taken here: the gate's images need a lit scene and a
  person's approval. The albedo is checked against the CPU blend instead.

Still open:
- Carried to TERR-15 (delegated review, Decision Maker, 2026-11-21): golden views of painted terrain under lighting (goldens is a protected area); TERR-15's Goal already names painted layers.
- Person check (delegated, Decision Maker, 2026-11-21): the inline layer surface as the stand-in until MAT-10's terrain domain, and the weight-power contrast until layers have height maps: met, reviews/done-sweep/batch11-ruling-b.md B14. On main, MAT-10 has taken the blend over, and a layer without maps is its flat surface at middle height, where the share is the weight power.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B14, with one person check met (delegated) and the golden views carried to TERR-15; record `reviews/done-sweep/TERR-05.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### TERR-06 Virtual texture composer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-05, REND-04, REND-44 | done |

**Goal.** Terrain shading reads its blended layers from runtime virtual textures instead of
blending up to eight layers per pixel every frame. Terrain is a producer on the renderer's
`VirtualTextureSystem` (REND-44): the system decides which pages are wanted, terrain draws each
missing or stale page on the GPU with the same layer blend `fs_terrain` uses today, and the
G-buffer pass samples the result and writes VT feedback. Tile, paint and road changes
invalidate the pages they touch. Persistent marks are TERR-38. At 300 km/h the pages missing for more than 3 frames stay under the
budget row, measured on a CPU twin of the drive as REND-04's drive test does.

**Read first.** Module spec: "Terrain virtual texture" (all of it, persistent marks included),
What to build item 7, the API sketch and Integration points rows for the renderer and vfx,
Performance budgets (`terrain.vt_compose`, `terrain.vt_miss_ratio`, GPU memory), invariant 5,
TERRAIN-D3. Renderer build spec REND-44 (the producer contract, `VtPageRequest`,
`VtComposeContext`, stamps, take-back) and REND-04's drive test (`euc_renderer_vt/tests/drive.rs`).
`euc_terrain_render`: `src/shader.rs` (`fs_terrain`, `shade_layers`), `src/feature.rs` (the pool
mirror and the G-buffer pass), `src/layers.rs`, `src/maps.rs`; `euc_materials`' terrain domain
(`terrain_pipeline`, `mat_terrain_*` in `src/shader.rs`); `euc_renderer_vt`: `src/runtime.rs`,
`src/shader.rs` (`vt_sample`, `vt_feedback`), `src/feature.rs` (`VirtualTextures`).

**Change.** `euc_terrain_render`: new `src/vt.rs` (the composer and its producers), new
`src/vt_shader.rs` (the compose pass and the VT read of `fs_terrain`), `tests/vt.rs`,
`tests/vt_gpu.rs` (lavapipe), `tests/vt_drive.rs`; changed `src/feature.rs`, `src/shader.rs`,
`src/lib.rs`, `Cargo.toml` (`euc_renderer_vt`, a same-layer edge added to `layers.ron`). The
settings file (`terrain.vt_pages_per_frame` made live; `terrain.vt` and
`terrain.vt_texels_per_m` new). The spec's Implementation status and `progress.md`. No new
crate or third-party dependency.

**API.**

```rust
// euc_terrain_render
pub const TERRAIN_VT_NAMES: [&str; 3] = ["terrain.vt.albedo_height", "terrain.vt.normal", "terrain.vt.orm"];
pub struct TerrainVtStats { pub composed: u64, pub recomposed: u64, pub recentres: u64 }
impl TerrainFeature {
    pub fn vt_stats(&self) -> TerrainVtStats;
    pub fn invalidate_ground(&self, min: WorldPos, max: WorldPos);   // paint, roads, re-cook
}
```

**Steps.**
1. Three runtime textures, one per channel group: albedo with height in alpha (`Rgba8Srgb`),
   normal (`Rgba8Unorm`, tangent-space xy), occlusion, roughness and metallic (`Rgba8Unorm`).
   Each covers a square ground area at `terrain.vt_texels_per_m` (default 128, about 1.3 texels
   a centimetre) at mip 0, so a side is at most `VT_MAX_PAGES_PER_SIDE` pages; mip 7 is about
   one texel a metre. The area is anchored on a grid of half its side and moves when the eye
   leaves its central half: the three textures are made again at the new anchor (every page
   stale), counted in `recentres`. With `terrain.vt` off, nothing is created and `fs_terrain`
   blends per pixel as today.
2. The composer. One `VtPageProducer` per texture, sharing the terrain feature's GPU state (the
   tile pool, slot table and layer table) behind an `Arc`. For each `VtPageRequest` it draws one
   quad into the page's atlas slot, border included: each texel's world position from
   `texel_uv` and the area, the tile and weights under it, and the same `shade_layers` blend as
   `fs_terrain` (the material's `mat_terrain_layer` with the texel's own uv differences), then
   road paint (already in the weights). One WGSL source holds the
   blend for both paths, so the per-pixel and composed results cannot drift. A page over ground
   with no resident tile is drawn as the layer table's unpainted surface and stays stale until
   a tile arrives. At most `terrain.vt_pages_per_frame` pages a texture a frame (the renderer's
   cap still applies).
3. Shading. With `terrain.vt` on, `fs_terrain` samples the three textures (`vt_sample`) at the
   ground position and writes the VT feedback for the albedo texture only (the other two ask
   for the same pages through the same keys: the composer composes a page in all three
   whenever any asks for it). The G-buffer output is unchanged in form.
4. Invalidation. A tile arriving, leaving or changing revision and a paint or road re-cook
   (`invalidate_ground`) invalidate the pages over their ground rectangle in all three textures.
5. Marks. The producers refuse stamps (`accept_stamps` is `false`) until TERR-38.
6. The drive. `tests/vt_drive.rs` runs REND-04's CPU twin of the feedback pass at 1080p over a
   terrain-sized area at 300 km/h for 90 s, with composition completing in the frame it is
   asked for up to the cap; it reports `terrain.vt_miss_ratio` (the share of screen pixels whose
   wanted mip has not been composed for more than 3 frames) against the 1% row and 3% limit.
7. Counters and stats: `terrain.vt_composed`, `terrain.vt_recomposed`, `terrain.vt_recentres`;
   a `terrain.vt_compose` GPU timestamp scope
   around the compose passes.

**Tests.**
- Units (`src/vt.rs`): the area's anchor and recentring, and a request's ground rectangle.
- `tests/vt.rs`: `pages_over_resident_tiles_compose_once`, `a_paint_edit_recomposes_only_its_pages`,
  `a_tile_arriving_recomposes_its_unpainted_pages`, `recentring_makes_every_page_stale`,
  `vt_off_creates_nothing`.
- `tests/vt_gpu.rs` (lavapipe): `composed_pages_match_the_per_pixel_blend`: a painted hill drawn
  with `terrain.vt` on and off; the G-buffer's albedo and roughness agree within 2 codes where
  the wanted mip is resident, and the composed atlas texels match a CPU evaluation of the blend.
- `tests/vt_drive.rs`: `drive_300_miss_ratio_is_under_its_limit` (the gate) and the figure
  printed against the target.

**Settings.** `terrain.vt` (bool, default on, restart), `terrain.vt_texels_per_m` (16 to 256,
default 128, restart); `terrain.vt_pages_per_frame` made `live: true`. `terrain.vt_cache_size`
stays unread: the atlas is the renderer's, shared with cooked textures (REND-44); a person
decides whether to retire it or read it as terrain's share.

**Done when.** `cargo test -p euc_terrain_render -p euc_terrain`; the drive's miss ratio under
the 3% limit; `cargo run -p xtask -- ci`.

**Review.** The composed and per-pixel paths share one blend source. No per-frame CPU allocation
in the composer (invariant 5). `terrain.vt_compose` on reference hardware is REND-43's run, not
this WP's.

**Built.** As the steps say, with these changes, each for a reason found in the build:
- Step 1's area. A texture of 2^20 texels a side (8 km at 128 texels a metre) has a page table
  of 8,192² entries, 256 MB on the GPU and twice that on the CPU for each of the three, so each
  texture is 2^17 texels (`VT_TEXELS`, 1,024 pages, about 5 MB of table) and covers 1,024 m at
  the default. Remaking all three at every recentre would blank the ground every 3 s at
  300 km/h, so the textures wrap (`VtAddress::Wrap`) and the area moves in steps of an eighth of
  its side (`VtArea`): only the strips that came in are composed again, counted in
  `terrain.vt_recentres`. Ground outside the area, and a band of `VT_EDGE` (1/32 of the side)
  along its edge where the wrap puts the far side beside the near, blends per pixel.
- Step 3's feedback. Each texture's pages are asked for only by its own feedback, so the three
  write it in turn, frame by frame (as a material with several virtual textures does), not the
  albedo alone.
- Step 2's cap. The renderer had only its own cap, so `VirtualTextureDesc` gains
  `max_composed_per_frame` (`with_compose_cap`), which `terrain.vt_pages_per_frame` sets;
  changing it makes the textures again at the next frame.
- The normal texture holds the blend's tangent-space normal as xyz, not xy, so the G-buffer
  normalises the same vector the per-pixel path does.
- Composed pages see the ground from straight above at time 0 (`compose_surface`): a Terrain
  material that reads the view direction, the time or the world position other than through
  the ground's uv shades differently in the two paths.
- Stages: `cdlod_vt` (the G-buffer read, both paths, `info.w` choosing) and `vt_albedo`,
  `vt_normal`, `vt_orm` (the compose stages, the material runtime's new `TerrainStage::targets`
  for their one colour target and no depth). With `terrain.vt` off the feature registers
  `cdlod` as before. `terrain_vt_stages()` gives a cook the four.
- The two `tests/vt.rs` files the steps name are one, `tests/vt.rs`, on the GPU: the composer
  runs only in a renderer. It holds `composed_pages_match_the_per_pixel_blend` (named in the
  tests list as the `vt_gpu.rs` test), compose-once and a paint edit, a tile arriving, moving a
  step, and `vt_off_creates_nothing`; `recentring_makes_every_page_stale` became
  `moving_the_eye_a_step_recomposes_only_the_strip_that_came_in`. The composed atlas is checked
  through the G-buffer against the per-pixel blend (albedo within 2 codes on flat colour, 12 on
  the ramp; roughness within 0.02), not texel by texel against a CPU blend.

**Measured.** `tests/vt_drive.rs` (CPU twin, 1080p, resolve feedback read 2 frames late,
64 pages a frame, 90 s at 300 km/h on a weaving road): `terrain.vt_miss_ratio` 0.58% (row 1%,
limit 3%); the area moved 77 times; 98,121 pages composed, 179 composed again. The worst single
frame is 35%, at a step of the area. The test takes about 90 s in a debug build.

**Still open.** `terrain.vt_compose` on reference hardware (REND-43). `terrain.vt_cache_size`
stays unread: a person decides whether to retire it or read it as terrain's share of the
renderer's atlas. Persistent marks (TERR-38). The far terrain past the area blends per pixel;
a clipmap of coarser textures past it is not planned yet.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1088. `terrain.vt_compose` on reference hardware is REND-43; whether `terrain.vt_cache_size` is retired stays a person's choice. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### TERR-38 Persistent marks in the terrain virtual texture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-06 | todo |

**Scope.** Filed by TERR-06's expansion. Terrain's producers take vfx's stamps
(`accept_stamps`), store each in the cell under its centre (in stamp order, capped per cell),
draw a cell's marks with their decals' textures after the layer blend whenever a page is
composed, and save them with the cell's persistence patches, so a tyre track or scorch survives
page eviction and a cell reload as the module spec says. Gate: a mark stamped, its cell unloaded
and loaded again, and its pages drawn with it.

**Spec.** "Terrain virtual texture" (persistent marks); world partition's persistence patches.

### TERR-07 Splines, roads and junctions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | TERR-01, MATH-04 | done |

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

**Built (review).** As above.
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
- Person check (delegated, Decision Maker, 2026-11-20): the `MTRD` version 1 layout: met, reviews/done-sweep/batch10-ruling-b.md B8; non-finite floats are TERR-17.
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-20): look at a cooked road in a viewport now that TERR-04 draws terrain; no test judges how the paint edge, the shoulder or a junction pad look.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-b.md` B8, with the MTRD v1 layout check made (delegated), TERR-17 filed, and the viewport look carried to VER-23; record `reviews/done-sweep/TERR-07.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### TERR-08 Persistent foliage: types, scatter rules and the cook-time scatter

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-02, TERR-07 | done |

**Goal.** Trees, bushes and rocks are cooked: a world's foliage types and scatter rules, plus
hand and procgen placements, become each leaf cell's `MTFL` instance list (TERR-02's payload),
deterministically and with no seams at cell edges. A cell's list is the same bytes whether it is
cooked alone or with the whole world, on any machine and in any order, so a cook farm can split
the world freely. The instances sit on the cooked LOD-0 ground, follow the rules' layer, slope,
altitude, noise and road-distance curves, keep their types' spacing (across types and across
cells), avoid holes and exclusion zones, and are sorted by type and then Morton order. A
`forest_dense` test world (4 km², about 2M instances) is cooked from seeds for this WP's numbers
and TERR-18's drawing gate.

**Split.** The outline held two reviewable pieces. This WP is the data and the cook (shared
crates only; the payload and its streaming exist since TERR-02). Drawing them through
geometry's instancing (GEOM-15) and impostors (GEOM-16, GEOM-22), the client plugin side, and
the `forest_dense` performance gate are **TERR-18** (outline, below). GEOM-24 (the per-instance
switch to an impostor) and GEOM-23 (impostor placements culled on the GPU) are geometry's and
are not built here.

**Read first.** Module spec: What to build items 8, 9, 11 and 17, "Foliage and scatter",
the `FoliageType` and `ScatterRule` sketch, "Data formats and schemas" (foliage payload), the
foliage rows of Performance budgets, Testing (the cook determinism row), invariants 2 and 4,
TERRAIN-D4. TERR-02 above (`FoliageInstance`, `FoliageCellData`, ids by index) and TERR-07
(`RoadCurve`, `Station`). `euc_procgen/src/nodes/scatter.rs` (`scatter.poisson@1`: the lattice
scatter this follows, so procgen's placements and the cook's agree in kind);
`euc_math::det::soft` (transcendentals that give the same bits everywhere), `mix64`,
`Noise`; `CellId::bounds`.

**Change.**
- `euc_terrain`: `src/foliage_type.rs` (new: `FoliageType`, `DensityCurve`, `ScatterRule`,
  `ScatterNoise`, `FoliagePlacement`, `FOLIAGE_FLAG_PLACED`), `lib.rs` exports,
  `TerrainError::BadFoliage`.
- `euc_terrain_cook`: `src/foliage.rs` (new: `FoliageScatter`, the scatter),
  `src/forest.rs` (new: the `forest_dense` test world), `lib.rs`,
  `TerrainCookError::Foliage`; `tests/foliage_scatter.rs` (new) and a streaming case in
  `tests/payloads.rs`.
- No new crate, dependency or layer edge. The cook does not depend on `euc_procgen` (procgen
  writes terrain's inputs, so the edge would run the wrong way); a procgen `Placement` becomes
  a `FoliagePlacement` in the caller.

**API.**

```rust
// euc_terrain
pub struct FoliageType {
    pub name: String,
    pub tier: FoliageTier,          // the cook scatters Persistent types only
    pub scale_range: (f32, f32),    // uniform between, both in 1/16..16
    pub align_to_normal: f32,       // 0 upright, 1 along the ground normal
    pub min_spacing_m: f32,         // 0.25..=32; two types keep their mean apart
    pub cull_distance_m: f32,       // for TERR-18's draw distance; 0 is none
    pub collision: CollisionClass,
    pub shadows: ShadowMode,
}
impl FoliageType { pub fn new(name: &str, tier: FoliageTier, min_spacing_m: f32) -> Self;
                   pub fn validate(&self) -> Result<(), TerrainError>; }
pub struct DensityCurve { /* points (x, y), x ascending, y in 0..=1 */ }
impl DensityCurve {
    pub fn one() -> Self;                                   // 1 everywhere
    pub fn new(points: Vec<[f32; 2]>) -> Result<Self, TerrainError>;
    pub fn at(&self, x: f32) -> f32;                        // linear, held at the ends
}
pub struct ScatterNoise { pub seed: u64, pub scale_m: f32, pub curve: DensityCurve }
pub struct ScatterRule {
    pub type_index: u16,
    pub density_per_m2: f32,
    pub layer_weights: Vec<(TerrainLayerId, DensityCurve)>, // max over the list; empty = 1
    pub slope_deg: DensityCurve,
    pub altitude_m: DensityCurve,
    pub spline_distance: Option<(SplineKind, DensityCurve)>, // metres from the spline's edge
    pub noise: Option<ScatterNoise>,
    pub seed: u64,
}
impl ScatterRule { pub fn new(type_index: u16, density_per_m2: f32, seed: u64) -> Self; }
pub struct FoliagePlacement { pub type_index: u16, pub position: WorldPos, pub rotation: Quat, pub scale: f32 }
pub const FOLIAGE_FLAG_PLACED: u8 = 1;

// euc_terrain_cook
pub const SCATTER_ROUNDS: u32 = 3;
pub struct ScatterExclusion { pub min: [f64; 2], pub max: [f64; 2] } // world X, Z
pub struct FoliageScatter { /* grid, types, rules, placements, splines, exclusions, seed */ }
impl FoliageScatter {
    pub fn new(grid: GridDesc, types: Vec<FoliageType>, rules: Vec<ScatterRule>, seed: u64)
        -> Result<Self, TerrainCookError>;
    pub fn with_placements(self, placements: Vec<FoliagePlacement>) -> Result<Self, TerrainCookError>;
    pub fn with_roads(self, roads: &[RoadCurve]) -> Self;
    pub fn with_exclusions(self, zones: Vec<ScatterExclusion>) -> Self;
    pub fn reach_m(&self) -> f64;  // how far outside a cell its list depends on
    pub fn cook_cell(&self, ground: &Terrain, cell: CellId) -> Result<FoliageCellData, TerrainCookError>;
    pub fn cook_all(&self, ground: &Terrain) -> Result<Vec<FoliageCellData>, TerrainCookError>;
}
pub mod forest { pub struct ForestDense { .. } pub fn forest_dense(cells_per_side: u32) -> ForestDense; }
```

**Steps.**
1. The types and rules are plain data with `validate`; `FoliageScatter::new` refuses a rule
   whose type is missing, a non-finite or negative density, and a type outside its ranges.
   Rules of `GroundCover` types are kept but not scattered here (TERR-09 runs them on the GPU).
2. **A lattice in world metres per rule**, as `scatter.poisson@1` lays one out: cells
   `min_spacing_m / √2` across, anchored at the world origin, each offering one candidate at a
   hashed place (24-bit fractions, so the position is exact in `f64`) with a hashed 64-bit
   priority, from `mix64` of the scatter seed, the rule's seed, its type and the lattice cell.
3. A candidate is dropped where there is no cooked ground, over a hole, in an exclusion zone,
   and by chance against its density: `density_per_m2` times the product of the rule's curves
   (the layer curve is the greatest over its listed layers' weights, bilinear between samples;
   slope in degrees from the LOD-0 normal; altitude; noise; distance from the nearest station
   of a spline of the rule's kind, minus its half width) times the lattice cell's area,
   compared as a 32-bit fixed-point fraction.
4. **Spacing**: hand placements are kept as given and suppress candidates within their pair
   spacing (the mean of the two types' spacing). Then `SCATTER_ROUNDS` rounds: a candidate with
   no live or kept neighbour of higher priority within the pair spacing is kept, and live
   candidates within the pair spacing of a newly kept one are dropped; what is still live after
   the last round is dropped. A cell's result depends only on candidates within
   `reach_m = (2·rounds + 1) · max spacing`, so the cook of a cell reads the ground and
   candidates of that margin around it and keeps the kept points inside its half-open bounds.
5. **The instance**: offset from the cell's centre at height 0, height from the cooked LOD-0
   surface (what TERR-04 draws, so a trunk meets the ground); yaw hashed, turned towards the
   ground normal by `align_to_normal`; scale uniform in the type's range; all with `f64`
   basic operations and `euc_math::det::soft` sine and cosine, so every machine gets the same
   bits. Hand placements carry `FOLIAGE_FLAG_PLACED`.
6. **Order**: by type, then Morton order of the offset quantised to 1/65536 of the cell, then
   priority; ids are indices (TERR-02), so a cell's ids are stable for as long as its inputs
   within reach are.
7. `forest_dense(n)`: an `n` × `n` block of leaf cells (16 for the spec's 4 km²) of rolling
   hills from `euc_math::Noise` with a fixed seed, three layers painted by height and slope, a
   road through the middle, five persistent types (two trees, a bush, a fern, a rock) and a
   ground-cover grass the cook skips, tuned to about 8,000 instances per 128 m cell (the spec's
   dense forest cell, ≈ 160 KB of `MTFL`).

**Tests.** `euc_terrain/src/foliage_type.rs`: `curves_are_linear_and_held_at_their_ends`,
`curves_and_types_out_of_range_are_refused`. `euc_terrain_cook/src/foliage.rs`:
`yaw_and_tilt_quaternions_are_unit_and_lean_to_the_normal`, `morton_interleaves_x_in_the_even_bits`. `euc_terrain_cook/tests/foliage_scatter.rs`:
`the_scatter_is_the_same_bytes_twice_and_in_any_order`,
`a_cell_cooks_the_same_alone_as_with_the_whole_world`,
`no_two_instances_are_closer_than_their_spacing_even_across_cells`,
`density_follows_the_rule_on_flat_ground`,
`slope_altitude_and_layer_curves_shape_where_instances_grow`,
`no_instance_grows_on_a_road_in_a_hole_or_in_an_exclusion_zone`,
`hand_placements_are_kept_and_clear_their_spacing`,
`instances_sit_on_the_cooked_ground_and_follow_their_type`,
`instances_are_sorted_by_type_then_morton_order`,
`ground_cover_rules_are_not_cooked`, `bad_rules_and_placements_are_refused`,
`forest_dense_cells_hold_about_eight_thousand_instances` (3 × 3 cells), and the ignored
`forest_dense_whole_world` (16 × 16 cells: at least 2M instances; prints the cook time).
`tests/payloads.rs`: `cooked_foliage_streams_in_with_its_cells`.

**Settings.** None. `foliage.impostor_distance_m` is TERR-18's.

**Done when.** `cargo test -p euc_terrain -p euc_terrain_cook`, `cargo run -p xtask -- ci`;
`cargo test --release -p euc_terrain_cook --test foliage_scatter -- --ignored --nocapture`
prints at least 2,000,000 instances.

**Review.** Cook code uses no wall clock, unseeded RNG or hashed containers, and no platform
transcendental. The scatter's reach covers every input a cell's list depends on (the
alone-versus-whole test). `MTFL` is unchanged. No crate edge.

**Built (review).** As above. `forest_dense(16)` (the spec's 4 km²) cooks to 2,138,724
instances in 256 cells, 42.8 MB of `MTFL` (8,354 instances and about 167 KB a cell), in 84 ms a
cell on the build container in release; its 3 × 3 block averages 8,230 a cell. A cell cooked
with only the 3 × 3 tiles around it gives the same bytes as with the whole world, and no two
instances are nearer than their pair spacing across 4 × 4 cells.
Provisional on: nothing (TERR-02 and TERR-07 are done). Choices the module spec leaves open,
made here for a person to confirm:
- **Split.** TERR-08 is the data and the cook; drawing through geometry and the `forest_dense`
  performance gate are TERR-18 (outline, above). The `MTFL` payload and its streaming were
  already TERR-02's, so the first piece is the scatter.
- **Types and rules are plain data in `euc_terrain`**, not assets: like `TerrainLayer`
  (TERR-05) they wait for the asset pipeline's processors. `FoliageType` has no mesh, wind or
  interaction yet: the mesh and impostor are bound to a type by TERR-18's client table, wind and
  interaction come with ground cover and the interaction field (TERR-09, TERR-10). A rule's
  biome mask is not here: procgen's biome classification (PROC-07) can weight a layer or hand
  over placements until masks are assets. Curves are `DensityCurve`s (piecewise linear, at most
  16 points, factors 0 to 1).
- **One lattice scatter, the same scheme as procgen's `scatter.poisson@1`**, written again in
  the cook rather than called: procgen writes terrain's inputs (rules, tiles, splines), so an
  edge from `euc_terrain_cook` to `euc_procgen` would run against that flow. A procgen
  `Placement` becomes a `FoliagePlacement`.
- **Spacing across types is the mean of the two types' spacings** (a tree of 4 m and a fern of
  0.8 m keep 2.4 m apart), and hand placements always win and are never thinned against each
  other. The layer factor is the greatest over the rule's listed layers, so "on forest floor or
  meadow" is one rule.
- **Determinism by construction**: candidates are keyed by world lattice cell, not by cell or
  order; slope uses `det::soft::atan2_64`, yaw `det::soft::sin64` and `cos64`; the density test
  is a 32-bit fixed-point compare. Instances sit on the cooked LOD-0 surface (sampled from the
  `Terrain` of cooked tiles), not the float source, so a trunk meets the ground TERR-04 draws.
- **Spline distance** is to the nearest road station (0.5 m apart) less its half width, so it is
  good to a quarter of a metre; stations are indexed in 16 m buckets.
- **Ids**: an instance's id is its index (TERR-02), and the list is sorted by type, Morton order
  of the offset at 1/65,536 of the cell, then priority. Ids hold across re-cooks while the
  inputs within `reach_m` of the cell are unchanged; an edit nearer than that renumbers the
  cell's list.
- **Cells with no instances get no payload** (`cook_all` leaves them out).
- **`forest_dense` lives in `euc_terrain_cook::forest`**, public, so TERR-18's draw tests and
  bench can build the same world; it is generated from seeds, not content.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): met, `reviews/done-sweep/batch26-ruling.md` P1. The scatter determinism rules (module spec, "Human review required"): world
  lattice per rule, the rounds and reach, the mean pair spacing, the fixed-point density test,
  soft transcendentals.
- Person check (delegated, Decision Maker, 2026-11-28): met, `reviews/done-sweep/batch26-ruling.md` P2. `forest_dense`'s make-up (five persistent types tuned to about 8,000 instances
  per 128 m cell, a ground-cover grass, three layers and one road) as the spec's worst-case
  foliage world.
- Removed instances (felled trees) are recorded by id (TERR-10); a re-cook that renumbers a
  cell's list would leave a persistence patch pointing at other instances. TERR-10 should key
  removals with the cell list's content hash, or by position, when it records them.
- Not built: the asset processors that read types and rules from files, incremental re-cook by
  `ContentHash`, biome masks, and the `foliage.density_report` and `foliage.rule_preview` agent
  tools (TERR-12).
- The `eucalyptus` MCP server does not connect in this container, so the board was not
  updated. cargo-deny and Miri are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch26-ruling.md` #1, with #607 retro-reviewed and clear (`reviews/done-sweep/retro-607.md`) and the release run in `ci-logs/done-sweep/extra-b26.log` (2,138,724 instances); person checks met (P1, P2); record `reviews/done-sweep/TERR-08.md`, on the ci at 488f5297 that batch 25 accepted (`ci-logs/done-sweep/main-ci-488f5297.log` and `-tail.log`; no file of its crates changed up to df3cce6e). Every dependency is `done`.

### TERR-09 GPU ground cover

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-08 | done |

**Goal.** Grass and small plants grow around the camera without being cooked or stored: a
compute pass scatters each `GroundCover` rule over the ground near the camera from the cooked
tile's heights, layer weights and holes, keeps what it scatters while the camera stays near,
and draws it into the G-buffer as tufts of blades that sway with the world's wind. What grows
is a pure function of the cooked tile, the rules and the world seed, decided in integers, so
every machine and GPU grows the same set (module invariant 2, the spec's competitive fairness
row), and a CPU twin computes the same set bit for bit.

This WP was "GPU ground cover" (M). It is the scatter, its cache and a procedural tuft drawn by
the feature. Mesh ground cover (flowers and stones through geometry), a grass material in the
materials crate, shadows, the spline-distance factor, the competitive clamps and
the budget run are TERR-19 (meshes, material and shadows since split to TERR-21); bending by the interaction field is TERR-10.

**Read first.** Module spec: What to build 8 to 10 and 18, "Foliage and scatter" (the ground
cover paragraph), the CVars `foliage.groundcover_distance_m` and
`foliage.groundcover_density_scale`, the ground-cover budget row, invariants 2, 5 and 6, the
known trap on floating point in GPU scatter, "Risks and open questions" (cross-vendor
determinism) and TERRAIN-D4. TERR-08 above (the rules, their curves and the lattice scheme).
`HeightfieldTile` and `sample_grid` (the triangle split) in `euc_terrain/src/tile.rs`;
`foliage_type.rs`; `euc_terrain_render`'s `feature.rs` (the tile window, `build`, the G-buffer
pass) and `foliage.rs`. ENV-12 and ENV-13 (the wind texture and `wind_bounds`) and VFX-12 (how
`euc_vfx` takes the wind volume as data, with no edge to the environment crates). `euc_rhi`'s
`draw_indirect` and `DeviceCaps::indirect_first_instance`.

**Change.**
- `euc_terrain`: `src/ground_cover.rs` (new): the point set, the integer tile view, the baked
  rules and the CPU scatter; `lib.rs` exports. No new dependency.
- `euc_terrain_render`: `src/ground_cover.rs` (new): `GroundCoverFeature`, its shaders (the
  `foliage.scatter` compute pass and the `foliage.ground_cover` G-buffer pass), the ring of
  chunks and the tile pool; `lib.rs`. `tests/ground_cover.rs` (new, GPU).
- `terrain-foliage.settings.ron`: `foliage.groundcover_distance_m` and
  `foliage.groundcover_density_scale` become live.
- No crate edge, no new crate, no `layers.ron` change.

**API.**

```rust
// euc_terrain
pub const GROUND_COVER_CHUNK_M: f64 = 64.0;          // a chunk; leaf cells are whole chunks
pub const GROUND_COVER_FIXED: i32 = 1024;            // positions and heights in 1/1024 m
pub const MAX_GROUND_COVER_RULES: usize = 16;
pub const MAX_GROUND_COVER_RULE_LAYERS: usize = 4;
/// The toroidal blue-noise point tile every chunk is scattered from (built once, in integers).
pub struct GroundCoverPoints { /* [x, z] in 1/1024 m within the chunk */ }
impl GroundCoverPoints { pub fn get() -> &'static GroundCoverPoints;
    pub fn points(&self) -> &[[u16; 2]]; pub fn per_m2(&self) -> f64; pub fn min_spacing_q(&self) -> u32; }
/// A chunk: 64 m of a leaf cell, `(x, z)` counted from the world's minimum corner.
pub struct GroundCoverChunk { pub x: u32, pub z: u32 }
impl GroundCoverChunk { pub fn cell(self, grid: &GridDesc) -> CellId; pub fn min_corner(self, grid: &GridDesc) -> WorldPos;
    pub fn offset_in_cell(self, grid: &GridDesc) -> Option<[u32; 2]>;
    pub fn containing(pos: WorldPos, grid: &GridDesc) -> GroundCoverChunk; }
/// A leaf tile as the scatter reads it: plain `u32` words, uploaded to the GPU as they are.
pub struct GroundCoverTile { /* params, heights, weights, quads */ }
impl GroundCoverTile { pub fn new(tile: &HeightfieldTile, grid: &GridDesc) -> Result<Self, TerrainError>;
    pub fn words(&self) -> &[u32]; pub fn params(&self) -> [u32; 8];
    pub const WORDS: usize; pub const WEIGHTS_AT: usize; pub const QUADS_AT: usize; }
pub const GROUND_COVER_RULE_WORDS: usize = 240; pub const GROUND_COVER_RULES_HEADER: usize = 4;
/// The world's ground-cover rules in the integer form both scatters evaluate.
pub struct GroundCoverRules { /* … */ }
impl GroundCoverRules {
    pub fn new(world_seed: u64, types: &[FoliageType], rules: &[ScatterRule]) -> Result<Self, TerrainError>;
    pub fn set_density_scale(&mut self, scale: f32);   // 0..=2, foliage.groundcover_density_scale
    pub fn rule_words(&self) -> Vec<u32>; pub fn chunk_hash(&self, chunk: GroundCoverChunk) -> u32;
    pub fn len(&self) -> usize; pub fn type_index(&self, rule: usize) -> u16;
}
/// One plant: 16 bytes, the GPU's instance layout.
pub struct GroundCoverInstance { pub xz: u32, pub y: i32, pub kind: u32, pub hash: u32 }
impl GroundCoverInstance { pub fn offset_m(&self) -> Vec3; pub fn type_index(&self) -> u16;
    pub fn yaw(&self) -> f32; pub fn scale_t(&self) -> f32; }
pub fn scatter_ground_cover(tile: &GroundCoverTile, rules: &GroundCoverRules,
    chunk: GroundCoverChunk, grid: &GridDesc, out: &mut Vec<GroundCoverInstance>);

// euc_terrain_render
pub const SCATTER_PASS: &str = "foliage.scatter";
pub const GROUND_COVER_PASS: &str = "foliage.ground_cover";
pub struct GroundCoverTypeDraw { pub height_m: f32, pub width_m: f32, pub scale_range: (f32, f32),
    pub base_colour: [f32; 3], pub tip_colour: [f32; 3], pub stiffness_m_s: f32, pub cull_distance_m: f32 }
impl GroundCoverTypeDraw { pub fn new(ty: &FoliageType) -> Self; }
pub struct GroundWindVolume { pub texture: Texture, pub min_corner: WorldPos, pub extent_m: Vec3 }
pub struct GroundCoverWind { pub velocity_m_s: Vec3, pub volume: Option<GroundWindVolume> }
pub struct GroundCoverHandle { /* shared: wind */ }
impl GroundCoverHandle { pub fn set_wind(&self, wind: GroundCoverWind); pub fn wind(&self) -> GroundCoverWind;
    pub fn chunks(&self) -> Vec<GroundCoverChunk>;            // scattered on the GPU
    pub fn read_instances(&self, device: &Device, chunk: GroundCoverChunk) -> Option<Vec<GroundCoverInstance>>; }
pub struct GroundCoverFeature { /* … */ }
impl GroundCoverFeature {
    pub const NAME: &str = "terrain.ground_cover";
    pub fn new(grid: GridDesc, rules: GroundCoverRules, draw: Vec<Option<GroundCoverTypeDraw>>) -> Result<Self, TerrainError>;
    pub fn handle(&self) -> GroundCoverHandle;
    pub fn sync(&mut self, terrain: &Terrain, eye: Option<WorldPos>);  // at extract, with the last eye
    pub fn counters(&self) -> GroundCoverCounters;
}
pub fn scatter_wgsl() -> String;
pub fn ground_cover_sway(wind: Vec3, gust: f32, stiffness: f32, time_s: f32, phase: f32) -> Vec2;
pub fn ground_cover_fade(distance_m: f32, cull_m: f32, threshold: f32) -> Option<f32>; // scale, or gone
```

**Steps.**
1. **The point tile.** A 64 m toroidal Poisson-disc tile of 15,244 points (3.7 a
   square metre), made once by Bridson's method in integers (positions in 1/1024 m, candidates
   from `mix64` of a fixed seed, distances compared squared in `u64`), so it is the same on
   every machine. Every chunk uses it unshifted, so spacing holds across chunk edges; chunks
   differ by their hashes.
2. **The tile view.** `GroundCoverTile` packs a leaf tile as `u32` words: the 129² heights two a
   word, the two weight planes, and a word per quad holding the slope of each of its two
   triangles (the split `sample_grid` uses) in 1/128 degree with the hole bit, computed on the
   CPU with `euc_math::det::soft::atan2_64`; and eight parameter words (the tile's height base
   in 1/1024 m, the height shift, the sample spacing in 1/1024 m, the layer ids). Only 129²
   tiles of a spacing that is a whole number of 1/1024 m, in a grid whose leaf is a whole number
   of chunks, are taken.
3. **The rules.** `GroundCoverRules::new` keeps the rules of `GroundCover` types (at most 16,
   each with at most 4 layers), refuses a ground-cover rule with a spline distance (TERR-19), and
   bakes each into words: its keep chance `density_per_m2 / points per m²` times the density
   scale, in 1/65,536 and at most 1; its seeds mixed with the world seed; and each curve as up to
   16 integer points (layer weight in 1/261,120, slope in 1/128 degree, altitude in 1/1024 m,
   noise in 1/32,768), factors in 1/32,768.
4. **The scatter**, the same in WGSL and Rust, integers only: for each point, the quad and its
   fraction in 1/1024; nothing over a hole; the height on the quad's triangle; the layer weights
   bilinear; the rule factors by integer curves; value noise on an integer lattice with an
   integer smoothstep; the chance the product of the factors. One 16-bit draw per point picks at
   most one rule by the running sum of chances, so rules share points and never stack. A kept
   point is a `GroundCoverInstance`: its offset in the chunk (1/1024 m), its height (1/1024 m),
   its type, a yaw and a scale fraction from a second hash, and a hash for drawing.
5. **The ring.** Chunks within `foliage.groundcover_distance_m` plus 16 m of the main view
   (horizontally) are wanted, kept until they are 32 m further, generated nearest first, at most
   8 a frame; a chunk whose tile is not resident waits. Tiles of wanted chunks go into a small
   pool of the feature's own, uploaded once. A chunk is regenerated only when its tile's revision,
   the rules or the density scale change. Instance buffers hold a chunk a slot at the point
   tile's count; `draw_indirect` arguments are written by the pass (`atomicAdd`).
6. **The draw.** One `draw_indirect` a chunk in view (frustum-tested on the CPU), into the
   G-buffer after the terrain, main views only. A tuft is three blades of three segments, its
   height the type's times its scale; between 60 % and 100 % of the cull distance a tuft
   shrinks and, by its hash, drops out. Blades bend with the wind at the tuft: the handle's one
   velocity, or the wind volume read and blended like VFX's, the lean growing with the wind's
   speed over the type's stiffness and fluttering with the gust (`ground_cover_sway` is the
   CPU twin). Without `indirect_first_instance` nothing is drawn (counted).

**Tests.** `euc_terrain/src/ground_cover.rs`: `the_point_tile_is_blue_noise_and_fixed`
(count, toroidal spacing, a checksum held as a constant), `integer_curves_follow_their_density_curves`,
`density_follows_the_layer_weights`, `slope_and_altitude_shape_ground_cover`,
`noise_is_continuous_across_chunk_edges`, `nothing_grows_over_holes`,
`plants_sit_on_the_lod0_surface`, `rules_share_points_without_stacking`,
`the_density_scale_thins_and_is_clamped`, `a_chunk_scatters_the_same_alone_and_twice`,
`rules_that_ground_cover_cannot_read_are_refused`. `euc_terrain_render` unit tests: the sway and
the fade formulas, the ring's hysteresis and its order. `tests/ground_cover.rs` (GPU, any
adapter): `the_gpu_scatter_equals_the_cpu_scatter` (the determinism gate on this adapter: 100
chunks over 25 tiles of hills, painted layers, holes and a noise rule, every chunk's instance
set equal to the CPU's bit for bit), `a_still_camera_keeps_its_ground_cover`,
`the_ring_follows_the_camera`, `ground_cover_draws_near_and_fades_out_far`,
`ground_cover_leans_with_the_wind` (a uniform wind, and a volume blowing each half its own way).

**Settings.** `foliage.groundcover_distance_m` and `foliage.groundcover_density_scale` become
live.

**Done when.** `cargo test -p euc_terrain -p euc_terrain_render`; `cargo run -p xtask -- ci`.

**Review.** No float decides what grows (the WGSL scatter uses only integer arithmetic; floats
appear only in drawing). The GPU set equals the CPU twin's. No crate edge. Nothing a server
links gains a renderer.

**Built (review).** As above. On lavapipe, `the_gpu_scatter_equals_the_cpu_scatter` checks all 100
chunks of 25 hilly tiles with painted layers, a hole, a slope-, altitude- and layer-shaped grass
rule and a noise-patched flower rule (and a persistent rule left out): every chunk's GPU instance
set equals the CPU's bit for bit. Provisional on: TERR-08 (review). Choices the module spec
leaves open, made here for a person to confirm:
- **Split.** The scatter, its ring cache and a procedural tuft are this WP; meshes, a material,
  shadows, spline distance, the competitive clamps, the budget run and the second vendor are
  TERR-19 (meshes, material and shadows since split to TERR-21). Bending by the interaction
  field stays TERR-10.
- **Determinism by integers, not by care with floats.** Positions and heights are in 1/1024 m,
  weights, slopes and curves in fixed point, hashes are MurmurHash3's 32-bit finaliser; the WGSL
  scatter has no float type at all (a unit test holds that). Slopes are the one value from a
  transcendental: computed once per tile on the CPU with `det::soft::atan2_64` and uploaded.
  So "positions within 1e-4 m" holds as "identical", and the CPU twin is exact, not a bound.
- **Chunks of 64 m, not visible tiles.** The ring is camera-centred and cached, so a still camera
  scatters nothing (`a_still_camera_keeps_its_ground_cover`); at most 8 chunks a frame, nearest
  first; kept 32 m past where they are wanted. A chunk is a slot of the point tile's size, so its
  `draw_indirect` arguments are written by the pass with no compaction.
- **One point tile for every chunk, unshifted**, so the 0.4 m spacing holds across chunk edges;
  chunks differ by their hashes only. The spec's "jitters by tile seed" would break the spacing at
  the edges. At full density the positions repeat every 64 m (yaw, scale and tint do not).
- **Rules share points**: one 16-bit draw against the running sum of the rules' chances, so two
  rules never stack plants and the densest a world grows is the point tile's 3.7 a square metre;
  rule order is priority where the chances add past 1. Each point is one tuft of three blades.
- **Rules ground cover cannot read are refused**: a spline distance (roads paint layers, so a
  layer curve keeps grass off them), more than 16 rules or 4 layers a rule. Noise is integer value
  noise with an integer smoothstep, not `euc_math` noise.
- **The plant stands on the LOD-0 triangle** (`sample_grid`'s split). Where CDLOD draws a coarser
  level (past the first range, 32 m by default) the ground can be a few centimetres off.
- **Hero tiles (513²) are not scattered** (counted in `ground_cover.refused_tiles`); TERR-04 does
  not draw them at their density either.
- **Drawing**: main views only, no shadows; tufts are procedural (no mesh asset), shaded straight
  into the G-buffer (rough, standard model, id 0); the fade is drawing only, so the set stays a
  function of the tile, rules and seed. Without `indirect_first_instance` nothing is drawn.
- **Wind comes as data through `GroundCoverHandle`**, as VFX-12 takes it: a velocity or the
  environment's wind volume (`EnvironmentHandle::wind_texture` and `wind_bounds`), with no crate
  edge. The lean is `speed / (speed + stiffness)`, breathing at 0.7 Hz and fluttering with the
  gust at 1.9 Hz (`ground_cover_sway`); the volume is read at mid-blade.
- **The density scale enters the scatter** (it is not camera-dependent), clamped to the setting's
  0 to 2; changing it scatters every chunk again in place, the old one drawn until then.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): met, `reviews/done-sweep/batch26-ruling.md` P3. The ground cover determinism rules (module spec, "Human review required"): the
  integer scatter, the point tile and its checksum, rules sharing points, the refused rules.
- Person check (delegated, Decision Maker, 2026-11-28): carried, `reviews/done-sweep/batch26-ruling.md` P4: TERR-19's own person check. The cross-vendor determinism run (the spec's 100 tiles on two GPU vendors and
  wgpu backends): only lavapipe ran here. TERR-19 carries it.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, `reviews/done-sweep/batch26-ruling.md` P5. The ground-cover budget (`foliage.scatter` plus `foliage.ground_cover`, 80 m,
  dense meadow, at most 1.2 ms) on reference hardware: not measured; a dense meadow is up to
  25 chunks of 15,244 tufts (45 vertices each) inside the ring before the frustum and the fade.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, `reviews/done-sweep/batch26-ruling.md` P6. A look at the tufts in a lit scene in wind on real hardware (no golden was added).
- The `eucalyptus` MCP server does not connect in this container, so the board was not updated.
  cargo-deny and Miri are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch26-ruling.md` #2, with #625 retro-reviewed and clear (`reviews/done-sweep/retro-625.md`); the determinism rules met (P3); carries: the cross-vendor run stays TERR-19's (P4), the budget to VER-20 (P5), the lit-scene look to VER-23 (P6); record `reviews/done-sweep/TERR-09.md`, on the ci at 488f5297 that batch 25 accepted (`ci-logs/done-sweep/main-ci-488f5297.log` and `-tail.log`; no file of its crates changed up to df3cce6e). Every dependency is `done`.

### TERR-10 Interaction field and foliage removal

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-09 | done |

**Goal.** Characters and vehicles bend and flatten the grass they move through, and leave trails
that straighten over `foliage.interaction_decay_s`; trees, bushes and rocks can be removed (a
felled tree, a cleared bush) and stay removed when their cell unloads and loads again and through
a save. A removal is a small deterministic event, `FoliageRemoved`, that names the instance by its
cell, type and ground position, so a re-cook that renumbers the cell's list still removes the
same tree, and a game or the networking layer can carry it as bytes or as a reflected value.

**Split.** The outline's "replicated event" is the event and its encoding only: P4 does not
depend on multiplayer work, so registering `FoliageRemoved` as a reliable server event (module
spec, Integration points, the replication row) is a P4m follow-up, and nothing here touches
networking, replication or `euc_gameplay_net`. The `foliage.remove` agent tool (TERR-12's list)
and bending persistent foliage (bushes) are not built here.

**Read first.** Module spec: What to build items 8, 11 and 12, "Foliage and scatter" (the
Interaction paragraph), "Data formats and schemas" (Network), the CVar
`foliage.interaction_window_m`, Integration points (replication), invariants 2, 5 and 7. TERR-02
(`FoliageInstances`, `FoliageInstanceId`, the `"foliage"` payload kind), TERR-08's Built paragraph
(ids by index and the review note on keying removals), TERR-09, TERR-21 and TERR-22 (the tuft and
mesh stages, the type table, GEOM-27's rule) and TERR-18 (`FoliageFeature`'s mirror by
`FoliageInstances::generation`). World partition's WPART-13 (`CellDelta`, `CellDeltas`,
`Activation::adopt_entity`, `capture_deltas`, `load_deltas`; the order of activation: a cell's
adopted entities are spawned from its delta before the payload kinds' `on_activate`).
`euc_ecs`'s `EntityGuid::derive`, `World::guid_entity`, `register_reflect`, `send_event`.

**Change.**
- `euc_terrain`: `src/foliage_removal.rs` (new: `FoliageKey`, `FoliageRemoved`,
  `FoliageRemovals`, `FoliageRemoval`, `remove_foliage`, `apply_foliage_removals`,
  `foliage_removals_guid`, `register_foliage_removals`); `src/foliage.rs` (`FoliageInstances`
  keeps a removed set a cell: `is_removed`, `live`, `find`, `mark_removed`, `removal`,
  `removed_len`; a removal is a new generation); `src/payload.rs` (`FoliageKind` registers the
  component when a payload loads and applies the cell's removals as it activates); `lib.rs`.
- `euc_terrain_cook`: `tests/foliage_removal.rs` (new): removals through world partition's fake
  IO and cell deltas.
- `euc_terrain_render`: `src/interaction.rs` (new: `InteractionStamp`, `InteractionField`, the
  `foliage.interaction` compute pass's WGSL); `src/ground_cover.rs` (the field's buffer and pass,
  `GroundCoverHandle::set_interactions`, the two settings, the stage's group 2 gains the field and
  the draw uniform its window, the type table's fourth row the type's response,
  `GroundCoverTypeDraw::interaction`); `src/ground_cover_mesh.rs` (the mesh stage bends by the
  field too); `src/foliage.rs` (`FoliageFeature` draws only live instances); `lib.rs`;
  `tests/ground_cover.rs` and `tests/foliage.rs` (new cases).
- `terrain-foliage.settings.ron`: `foliage.interaction_window_m` becomes live;
  `foliage.interaction_decay_s` (new, live).
- No new crate, dependency or layer edge. `euc_world` is used only through its public API.

**API.**

```rust
// euc_terrain
/// Which instance of a cell's list: its type and the bits of its ground position (the offset's
/// x and z), which a re-cook keeps however the list is renumbered.
pub struct FoliageKey { pub type_index: u16, pub x_bits: u32, pub z_bits: u32 }   // Reflect, Ord
impl FoliageKey { pub fn of(instance: &FoliageInstance) -> FoliageKey;
                  pub fn matches(&self, instance: &FoliageInstance) -> bool; }
/// The event: one instance removed. 18 bytes: cell x, cell y (u32), type (u16), x, z (u32), LE.
pub struct FoliageRemoved { pub cell_x: u32, pub cell_y: u32, pub key: FoliageKey } // Reflect, Event
impl FoliageRemoved {
    pub const ENCODED_LEN: usize = 18;
    pub fn new(cell: CellId, key: FoliageKey) -> Option<FoliageRemoved>;   // leaf cells only
    pub fn cell(&self) -> CellId;
    pub fn encode(&self) -> [u8; 18];
    pub fn decode(bytes: &[u8]) -> Result<FoliageRemoved, TerrainError>;
}
/// A cell's removals as an entity's component, which the cell adopts, so world partition's
/// cell delta keeps it (`euc_terrain::FoliageRemovals`).
pub struct FoliageRemovals { pub cell_x: u32, pub cell_y: u32, pub keys: Vec<FoliageKey> }
pub fn foliage_removals_guid(cell: CellId) -> EntityGuid;
pub fn register_foliage_removals(world: &mut World);
pub enum FoliageRemoval { Removed(u32), AlreadyRemoved, NotFound }
pub fn remove_foliage(world: &mut World, activation: &mut Activation, event: FoliageRemoved)
    -> Result<FoliageRemoval, TerrainError>;
pub fn apply_foliage_removals(world: &mut World, cell: CellId) -> u32;   // instances removed
impl FoliageInstances {
    pub fn is_removed(&self, id: FoliageInstanceId) -> bool;
    pub fn live(&self, cell: CellId) -> impl Iterator<Item = (u32, &FoliageInstance)>;
    pub fn find(&self, cell: CellId, key: FoliageKey) -> impl Iterator<Item = u32>;
    pub fn mark_removed(&mut self, cell: CellId, key: FoliageKey) -> u32;  // newly removed
    pub fn removal(&self, id: FoliageInstanceId) -> Option<FoliageRemoved>;
    pub fn removed_len(&self) -> usize;
}

// euc_terrain_render
pub const INTERACTION_PASS: &str = "foliage.interaction";
pub const INTERACTION_WINDOW: &str = "foliage.interaction_window_m";
pub const INTERACTION_DECAY: &str = "foliage.interaction_decay_s";
pub const INTERACTION_TEXELS: u32 = 256;
pub const MAX_INTERACTION_STAMPS: usize = 64;
/// One thing bending ground cover this frame: a foot, a body, a wheel, swept from where it was.
pub struct InteractionStamp { pub from: WorldPos, pub to: WorldPos, pub radius_m: f32, pub strength: f32 }
impl InteractionStamp { pub fn at(pos: WorldPos, radius_m: f32, strength: f32) -> Self; }
/// The field's CPU twin: 256² texels of a bend vector each, centred on the camera.
pub struct InteractionField { .. }
impl InteractionField {
    pub fn new() -> Self;
    pub fn step(&mut self, eye: WorldPos, window_m: f32, dt_s: f32, decay_s: f32, stamps: &[InteractionStamp]);
    pub fn texels(&self) -> &[u32];  pub fn origin(&self) -> Option<[i64; 2]>;
    pub fn bend_at(&self, pos: WorldPos) -> Vec2;   // |v| <= 1
}
pub fn interaction_wgsl() -> String;
impl GroundCoverHandle {
    pub fn set_interactions(&self, time_s: f64, stamps: &[InteractionStamp]);
    pub fn read_interaction(&self, device: &Device) -> Option<(Option<[i64; 2]>, Vec<u32>)>;
}
pub struct GroundCoverTypeDraw { /* … */ pub interaction: f32 }  // 0 still, 1 grass
```

**Steps.**
1. **Keys, not indices.** A removal names its instance by `FoliageKey`: the type and the bits of
   the offset's x and z. The cook's lattice puts a tree at the same x and z whatever else changes
   within reach (its height follows the ground), so a re-cook that renumbers the list keeps the
   key; a key that matches nothing is kept and counted, never moved to another tree. Two instances
   with one key (hand placements on one spot) are removed together.
2. **The event** is plain data with a fixed 18-byte little-endian encoding and a derived
   `Reflect` pinned to `euc_terrain::FoliageRemoved`; `decode` refuses a wrong length and a cell
   outside the grid's range. It is an `euc_ecs::Event`: `remove_foliage` sends it after a removal,
   so an adapter (P4m) can replicate what the server removed.
3. **The resident set.** `FoliageInstances` keeps a set of removed indices a cell; ids stay as
   they are, `live` skips removed instances, a removal is a new generation (so the render
   mirror respawns the cell), and putting a cell's list in again clears the set.
4. **Persistence through cell deltas.** A cell's removals are a `FoliageRemovals` component on an
   entity whose guid is derived from the cell (`EntityGuid::derive` of a fixed namespace and the
   cell's bits). The first removal in a live cell spawns it and `Activation::adopt_entity` gives
   it to the cell, so WPART-13 saves it whole in the cell's delta (`added`), spawns it again when
   the cell loads (before the payload kinds activate), and a save carries it with
   `capture_deltas` and `load_deltas`. `FoliageKind` registers the component when a payload
   loads and, on activate, applies the entity's keys to the new list
   (`apply_foliage_removals`). A cell nobody felled anything in has no entity and no delta.
   `remove_foliage` records first and marks second: if the cell refuses the entity, nothing
   changes. With persistence off the entity is despawned with its cell, as a destroyed prop is.
5. **The interaction field** is a render-side buffer of 256² texels over
   `foliage.interaction_window_m` (0.25 m texels at the default 64 m), centred on the main
   view and addressed toroidally, so the window moves without copying. Each texel holds a bend
   vector as two `i16`. Each frame a compute pass (`foliage.interaction`) clears texels that
   entered the window, moves every texel toward zero by `32767 · dt / decay_s` a component, and
   applies the frame's stamps: a stamp is a segment from where it was to where it is, with a
   radius and a strength; a texel within the radius bends away from the segment by
   `strength · (1 − d / r)`, and keeps the stronger of what it had and this. All in integers
   (positions in quarter texels, an integer square root), so `InteractionField` is the pass's CPU
   twin bit for bit. A stamp swept more than 64 texels in a frame is taken at its end.
6. **Time and stamps** come from the game through the handle
   (`GroundCoverHandle::set_interactions(time_s, stamps)`, at most 64 a frame): no ECS component
   names a character or vehicle here, and the renderer's prepare has no clock. The field decays
   by the change in `time_s` since the last frame (clamped to 0..0.25 s), so a paused game keeps
   its trails.
7. **Bending.** The tuft and mesh stages read the field at the plant's root, scale it by the
   type's `interaction` (fourth row of the type table), and lay the plant over by up to 80° away
   from the push, and sway it less the more it is pushed; the read is branch-free and the draw
   uniform's window is read before any branch (GEOM-27).
8. **Felled trees are not drawn.** `FoliageFeature`'s mirror copies only live instances, so a
   removal (a new generation) respawns its cell without the tree.

**Tests.** `euc_terrain/src/foliage_removal.rs`: `keys_are_the_type_and_ground_position_bits`,
`the_event_round_trips_in_eighteen_bytes_and_refuses_damage`, `the_event_reflects_and_round_trips`,
`a_cells_guid_is_derived_and_fixed`. `src/foliage.rs`:
`removed_instances_keep_their_ids_and_leave_the_live_list`. `euc_terrain_cook/tests/foliage_removal.rs`:
`a_felled_tree_stays_felled_when_its_cell_reloads`, `removals_survive_a_save_through_cell_deltas`,
`a_recook_that_renumbers_the_list_removes_the_same_tree`,
`removals_are_deterministic_and_idempotent` (two worlds, the same events in another order: the
same live lists and the same delta bytes), `an_untouched_cell_leaves_no_delta`,
`removal_of_what_is_not_there_changes_nothing`. `euc_terrain_render/src/interaction.rs`:
`isqrt_is_exact`, `a_stamp_bends_grass_away_from_its_path`, `trails_fade_over_the_decay_time`,
`a_moving_window_clears_what_enters_and_keeps_what_stays`, `the_stronger_bend_wins`.
`tests/ground_cover.rs` (GPU): `the_gpu_interaction_field_equals_the_cpu_twin` (a moving window
and swept stamps over 12 frames, every texel equal), `ground_cover_flattens_where_a_stamp_passes`.
`tests/foliage.rs`: `a_felled_tree_is_no_longer_drawn`.

**Settings.** `foliage.interaction_window_m` becomes live (16..256 m; the field is always 256²
texels). `foliage.interaction_decay_s` (new): seconds a full bend takes to straighten, 1..120,
default 20 (the spec's "decays over ~20 s"), live.

**Done when.** `cargo test -p euc_terrain -p euc_terrain_cook -p euc_terrain_render`;
`cargo run -p xtask -- ci`.

**Review.** A removal is keyed by type and position, never by index alone; it persists only
through `euc_world`'s public delta API (no change to `euc_world`, the save code or networking).
Simulation code (`euc_terrain`) stays deterministic: no hashed containers, wall clock or RNG.
The field's WGSL is integers only and equals its twin. No crate edge. The ground-cover stages'
layouts change, so their pipelines (and a cooked PSO payload's ground-cover records) change;
no material module's hash does.

**Built (review).** As in Change, API and Tests. On lavapipe, the GPU interaction field after 12
frames of a moving window, a walker and a car swept across it equals `InteractionField` bit for
bit in all 65,536 texels; a wheel's path lays a meadow's tall blades over so the grass seen from
above covers more than 15 % more of that side of the screen while the other side stays within
5 %, and a type with `interaction: 0` is drawn pixel for pixel as before; a felled tree is
respawned out of its cell's batches (the cell is drawn again with two fewer instances, ids
unchanged). Through world partition's fake IO with persistence on, a felled tree stays felled
when its cell unloads and loads again, after a save of every cell delta as bytes into a new
session, and after a re-cook that inserts a tree first and moves another (the bush, now at the
next index, is still the one removed); the same events in another order give the same lists and
the same delta bytes, and a cell nobody touched leaves no delta.
Provisional on: TERR-09, TERR-18, TERR-21 and TERR-22 (review). Choices the specs leave open,
made here for a person to confirm:
- **Removals keyed by type and ground position**, as TERR-08's review asked: `FoliageKey` is the
  type and the bits of the offset's x and z. The cook's lattice keeps a tree's x and z whatever
  else changes within reach (its height follows the ground, so height is not in the key); a key
  that matches nothing is kept and does nothing, never moved to another tree; two hand
  placements on one spot go together. Not the list's content hash: any edit within reach changes
  the hash, so every removal in the cell would be lost.
- **Persistence through the cell delta's `added` entities**, using only `euc_world`'s public
  API: a cell's removals are a `FoliageRemovals` component on an entity whose guid is
  `EntityGuid::derive` of a fixed namespace and the cell's bits, adopted by the cell on its
  first removal. WPART-13 saves it whole, spawns it back before the payload kinds activate, and
  a save carries it with every other delta; nothing in `euc_world` or the save code changed.
  `remove_foliage` therefore takes the `Activation` (or a `WorldPartition`'s) alongside the
  world; the spec's sketch (`Terrain::remove_foliage_instance(id, cmds)`) has no way to reach
  the cell's delta. A removal in a cell that is not active is refused with nothing changed.
- **The event** `FoliageRemoved` is plain data: an 18-byte little-endian encoding and a derived
  `Reflect` pinned to `euc_terrain::FoliageRemoved`, and an `euc_ecs::Event` that
  `remove_foliage` sends after a removal. It names the cell by x and y (leaf cells of slab 0 are
  the only ones with foliage) and the key, not the id.
- **Removed instances keep their ids** in `FoliageInstances` (`is_removed`, `live`); a removal
  is a new generation, so `FoliageFeature` respawns the cell's batches without it. A felled tree
  in a dense cell costs a respawn of the cell (about 8,000 instances); a per-instance despawn in
  geometry's batches would be cheaper.
- **The interaction field is render-side and integer**: 256² texels of two `i16`s over
  `foliage.interaction_window_m` (so the texel is 0.25 m at the default, as the spec says),
  centred on the main view and addressed toroidally, stepped by a compute pass
  (`foliage.interaction`) whose CPU twin is exact. Not R8G8 as the spec sketches: eight bits
  cannot decay over 20 s at 60 frames a second (a frame's step is a tenth of a unit), so the
  field is 256 KB of storage buffer. It is drawing only; nothing in the simulation reads it.
- **Stamps are segments** from where a foot, body or wheel was to where it is, so a fast wheel
  leaves an unbroken track; a texel keeps the stronger bend; at most 64 stamps a frame, radius at
  most 32 texels. Plants bend away from the path, laid up to 80° at full strength, and sway less
  the more they are pushed.
- **Stamps and the clock come from the game through `GroundCoverHandle::set_interactions`**: no
  component in the engine names a character's feet or a vehicle's wheels, and the renderer's
  prepare has no clock. A frame with no call adds nothing and does not decay; a step is at most
  a quarter second, so a hitch does not wipe the trails.
- **`foliage.interaction_decay_s`** (new, 20 s, 1 to 120) is the spec's "decays over ~20 s" as a
  setting; `GroundCoverTypeDraw::interaction` (1 grass, 0 a stone) is a draw property beside the
  stiffness, not a `FoliageType` field, as the other draw properties are.
- **PSO change.** The tuft and mesh stages' group 2 gained the field's buffer and their draw
  uniform two rows, so their pipelines differ: a cooked PSO payload's
  `materials.<m>.foliage.ground_cover*` records must be cooked again. No material module's hash
  changes (nothing in `euc_materials` changed).

Still open:
- P4m: register `FoliageRemoved` as a reliable server event in the gameplay networking adapter
  (module spec, Integration points, the replication row), so a server's removals reach clients
  and a client joining late gets the removals of the cells it loads (they are in the server's
  cell deltas, which no message carries yet).
- Not built: the `foliage.remove` agent tool (TERR-12's list), restoring a removed instance (a
  regrowth mechanic), bending persistent foliage (bushes) in the field, colliders leaving with a
  felled tree (colliders are not built), a removal recorded for a cell that is not active, and
  a per-instance despawn instead of respawning the cell.
- Person check: the removal key (type and the offset's x and z bits) and the derived guid of a
  cell's removals entity are save-format choices (module spec, Human review: format changes).
- Person check: the interaction field's cost (`foliage.interaction`, 65,536 invocations and up
  to 64 stamps each) under the ground-cover budget on reference hardware: not measured.
- Person check: a look at trails and flattened grass in a lit scene on real hardware (no golden
  added), and the 80° lay and the response of meshes.
- Person check: the ground-cover stages' pipelines changed: a game's cooked PSO payload needs a
  new cook for its Foliage materials' ground-cover records.
- The `eucalyptus` MCP server does not connect in this container, so the board was not updated.
  cargo-deny and Miri are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/done-sweep/sweep11-ruling.md`. The removal key and the derived guid approved, on two conditions met in the marking change: the append-only rule for a shipped world's foliage type table is written down, and TERR-42 is filed. The guid is now pinned as a literal. The interaction field's cost is carried to VER-20 and the look to VER-23. Base: main `b7a0eda19`, gated as `73a1cd775` (same tree, `7a5468ad`). Every dependency is `done`.

### TERR-11 Nav and surface exports

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TERR-02, NAV-02 | done |

**Goal.** A cooked tile gives the navmesh builder its ground: the tile's triangles as plain
numbers, each quad marked road, sidewalk, grass or water from its dominant layer and steep from
its slope, with holes left out. A layer carries its surface type, and `Terrain::surface_at`
answers it for tools. Neither module depends on the other's crate.

**Read first.** Module spec: "Collision, nav and surface exports", items 14 and 15 of "What to
build", the navigation row of Integration points and the nav row of Testing. Navigation's module
spec: "Tile build pipeline" step 3 and the terrain row of its Integration points.
`NavGeometrySource` and `NavInput::gather` in `euc_nav_build/src/source.rs`; `PhysicsSource` in
`src/physics.rs` for how a source places itself; `HeightfieldTile::sample_grid` in
`euc_terrain/src/tile.rs` for the triangle split; `SourceSet::apply_roads` in
`euc_terrain_cook/src/roads.rs` for how a road paints its layer.

**Change.**
- `euc_terrain`: `src/nav.rs` (the area tag, the quad class, the grid and its config);
  `TerrainLayer` gains `surface` and `nav_area`; `Terrain::surface_at` and `Terrain::nav_grid`;
  a dependency on `euc_reflect` for the setting.
- `euc_nav_build`: `src/heightgrid.rs` (`HeightGrid`, a geometry source over a grid of heights).
- `euc_terrain_cook`: `tests/nav_export.rs`, the integration test, with dev-dependencies on
  `euc_nav` and `euc_nav_build`.
- `terrain-foliage.settings.ron`: `terrain.nav_steep_grade_pct`.

**API.**

```rust
// euc_terrain
/// What a layer is to navigation.
pub enum TerrainNavArea { Ground, Road, Sidewalk, Grass, Water }
impl TerrainNavArea {
    pub const fn code(self) -> u8;                  // 0 to 4, in the order above
    pub const fn from_code(code: u8) -> Option<TerrainNavArea>;
}

/// One quad of a nav grid: its area, whether it is steep, or a hole.
pub struct NavQuad(pub u8);
impl NavQuad {
    pub const HOLE: NavQuad;                        // 0xFF: no ground
    pub const STEEP_BIT: u8;                        // 0x40
    pub fn new(area: TerrainNavArea, steep: bool) -> NavQuad;
    pub fn is_hole(self) -> bool;
    pub fn is_steep(self) -> bool;
    pub fn area(self) -> Option<TerrainNavArea>;    // None for a hole
}

pub struct TerrainNavConfig {
    /// `terrain.nav_steep_grade_pct`: a quad rising more than this many metres per 100 m is steep.
    pub steep_grade_pct: f32,
}
impl Default for TerrainNavConfig { /* 60 */ }
impl TerrainNavConfig { pub fn from_values(values: &Values) -> TerrainNavConfig; }

/// A leaf tile as the navmesh builder wants it. `n` is `resolution`, `q` is `n - 1`.
pub struct TerrainNavGrid {
    pub cell: CellId,
    /// The cell's minimum corner; its `y` is the world height `heights` are measured from.
    pub origin: WorldPos,
    pub spacing_m: f32,
    pub resolution: u16,
    /// `n * n` heights above `origin.y`, row-major (Z rows); exact in `f32`.
    pub heights: Vec<f32>,
    /// `q * q` quads, row-major.
    pub quads: Vec<NavQuad>,
}

impl HeightfieldTile {
    pub fn nav_grid(&self, grid: &GridDesc, layers: &[TerrainLayer], config: &TerrainNavConfig)
        -> TerrainNavGrid;
}
impl Terrain {
    /// The nav grid of a resident leaf tile, with the world's layer table.
    pub fn nav_grid(&self, cell: CellId, config: &TerrainNavConfig) -> Option<TerrainNavGrid>;
    /// The surface type of the layer under `pos` (the value of physics' `SurfaceType`).
    pub fn surface_at(&self, pos: WorldPos) -> Option<u16>;
}
pub struct TerrainLayer { /* … */ pub surface: u16, pub nav_area: TerrainNavArea }

// euc_nav_build
/// Ground as a square grid of heights, two triangles a quad.
pub struct HeightGrid { /* private */ }
impl HeightGrid {
    /// `origin` is the grid's minimum corner in the bake's level-local metres, and its `y` is
    /// what `heights` are measured from. `heights` holds `resolution * resolution` values,
    /// row-major with Z as the row; `areas` holds one per quad, `AreaId::NULL` for no ground.
    pub fn new(origin: Vec3, spacing_m: f32, resolution: u32, heights: Vec<f32>, areas: Vec<AreaId>)
        -> Result<HeightGrid, NavError>;
}
impl NavGeometrySource for HeightGrid { /* … */ }
```

**Steps.**
1. `HeightGrid` first, with no terrain in sight: it is navigation's source for any height
   field. A quad splits along the diagonal from `(i + 1, j)` to `(i, j + 1)`, terrain's split,
   wound so both triangles face up. `triangles` visits only the quads whose columns and rows
   touch the bounds and skips a quad whose heights lie outside them.
2. `TerrainNavGrid` from a tile. Heights are the tile's quantised heights times its step, which
   `f32` holds exactly, above `origin.y`, the tile's height offset. A quad's area is its
   dominant layer's `nav_area`, `Ground` where the tile has no layers or the table lacks the
   layer. A quad is steep when either of its triangles rises more than the configured grade,
   compared as squared rise over run so no trigonometry is involved. A hole is `NavQuad::HOLE`.
3. The decision this WP makes: **no crate edge and no second format.** The two specs say
   navigation reads terrain as cooked data with no crate edge. The cooked tile and the world's
   layer table already are that data, so the export is a function of them, and the code that
   has both crates (a world's nav cook, a game, a test) copies the grid's numbers into a
   `HeightGrid`, mapping each `NavQuad` to the project's `AreaId`. Area ids stay the project's.
4. `surface_at` reads the dominant layer of the quad under the position from a resident leaf
   tile and returns the layer's `surface`; `None` with no tile, no layers or an unknown layer.
5. The integration test, then docs.

**Tests.**
- `euc_nav_build` `heightgrid.rs`: `height_grid_bakes_same_as_triangles` (a bumpy grid and the
  same triangles added by hand bake to the same `.mnav` bytes), `only_quads_in_bounds_are_emitted`,
  `null_quads_give_no_triangles`, `bad_grids_are_refused`.
- `euc_terrain` `nav.rs`: `the_nav_grid_is_the_sampled_surface` (every grid height plus the
  origin equals `Terrain::sample` there, bit for bit), `quads_take_their_layers_area`,
  `steep_quads_are_flagged_at_the_grade`, `holes_are_holes`, `the_config_reads_its_setting`,
  `surface_at_is_the_dominant_layers_surface`.
- `euc_terrain_cook` `tests/nav_export.rs` (the gate): `a_road_through_terrain_bakes_with_its_areas`.
  Rolling grass with a road and a footpath beside it is cooked, exported and baked. At least
  99% of probes along the road's centre line are on a polygon of the road area and likewise
  the footpath's; a path is found from one end of the road to the other; a probe on open
  ground has the grass area; the polygon heights at the probes are within the bake's height
  error of `Terrain::sample`. `the_export_is_the_same_twice`.

**Settings.** `terrain.nav_steep_grade_pct` (Float 5 to 200, default 60, unit %, scope Game,
phase 4, live).

**Done when.** `cargo test -p euc_terrain -p euc_terrain_cook -p euc_nav_build`;
`cargo run -p xtask -- check-deps` (no terrain and navigation edge); `check-settings`;
`cargo run -p xtask -- ci`.

**Review.** `euc_terrain` and `euc_nav_build` do not name each other outside dev-dependencies.
The grid's triangles are the sampled surface, same diagonal. Nothing reads a file or blocks.
The steep test uses no trigonometry.

**Built (review).** As above.
Choices the module spec leaves open or that differ from its text, made here and for a person to
confirm:
- **The export is a function of the cooked tile, not a second cooked blob.** Both specs say
  navigation reads terrain as cooked data with no crate edge. The tile payload and the world's
  layer table are that data; `HeightfieldTile::nav_grid` turns them into plain numbers and
  `euc_nav_build::HeightGrid` bakes from plain numbers, so neither crate names the other and
  no format exists twice. The code that owns both (a world's nav cook, NAV-07; a game; the
  test here) copies one into the other. A separate per-cell nav blob can still be added if a
  consumer without `euc_terrain` appears.
- **Triangles come from the tile, not from the collider.** The spec has nav triangles coming
  "from the cooked tiles and colliders"; the collider (TERR-03) is not built, and the tile is
  the same surface by invariant 1. Trees and rocks will reach the bake through
  `PhysicsSource` once they have colliders (TERR-08).
- **Area ids stay the project's.** Terrain tags a layer `Ground`, `Road`, `Sidewalk`, `Grass`
  or `Water` (`TerrainNavArea`); the caller maps those to its `AreaId`s. Steep is a bit beside
  the area, not an area, so a steep road is still a road.
- **Roads and sidewalks are areas because their layer says so**: a road spline paints its
  `surface_layer`, and that layer's `nav_area` is `Road`. A footpath is a `Path` spline with
  a `Sidewalk` layer. Nothing reads `LaneKind::Sidewalk` lanes for this; lanes are the lane
  graph's (NAV-06).
- **Steep is a grade in percent**, not an angle, so the test is squared rise over squared run
  with no trigonometry and the same quads are steep on every machine. The spec gives no
  threshold; 60% is chosen (`terrain.nav_steep_grade_pct`). A quad is steep if either of its
  triangles is.
- **`surface_at` returns `u16`**, the value of physics' `SurfaceType`, not the type: `euc_terrain`
  has no physics dependency until the collider export, and taking rapier into every terrain
  build for a newtype was not worth it. TERR-03 settled that it stays a number: a type that
  changed with the `physics` feature would be worse. `TerrainLayer::surface` is the same `u16`.
- **Per-quad physics materials are not here**: they are the collider's (TERR-03), which reads
  `TerrainLayer::surface`. TERR-03 built them: every query hit on the ground reports its quad's.
- **Water** is a tag a layer can carry; nothing cooks water bodies yet, so nothing sets it.
- **Far heightfields are not exported**: nav bakes from leaf tiles only.
- `euc_terrain` gained a dependency on `euc_reflect` (core) to read its setting.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): the terrain-and-navigation contract (nav_grid a function of the cooked tile and the layer table; HeightGrid of plain numbers; no crate edge, no second format; the world's nav cook names both): met, reviews/done-sweep/batch14-ruling-b.md B3.
- Person check (delegated, Decision Maker, 2026-11-21): terrain.nav_steep_grade_pct's default of 60% (about 31°, under the default agent's 45° walkable slope, so steep stays walkable and is a hint; range 5 to 200): met as a starting default, reviews/done-sweep/batch14-ruling-b.md B3.
- Nothing reads the steep bit or calls `TerrainNavConfig::from_values` outside tests until a world nav cook exists (NAV-07's Still open). That cook passes the game's resolved values and decides what a steep quad bakes as.
- The spec's `terrain_city_roads` test terrain does not exist (it needs procgen); the gate
  test builds two cells of rolling ground with one road and one footpath instead.
- The board was not updated: the `eucalyptus` MCP server does not connect in the build
  container.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-b.md` B3, with both person checks met (delegated); record `reviews/done-sweep/TERR-11.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### TERR-12 Editor data model, agent surface and debug views

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-05, TERR-07 | done |

**Goal.** A world's authored terrain can be edited as data: brush strokes (sculpt, smooth,
flatten, paint, holes), splines placed and removed, and persistent foliage placed and erased,
each a plain, undoable, serialisable command, with only the region an edit touched cooked
again, to the same bytes a whole-world cook gives. An agent (and the studio, which builds on
the agent surface) drives it in a headless session through `terrain_*` tools, and reads the
ground and its debug views as numbers and lines. The studio's brushes, gizmos and previews are
its own; this WP is the engine side.

This WP was the outline "Strokes, undo and re-cook as data, `terrain.*` tools, debug views of
tiles, LODs and layers". It is built as one piece; split out to TERR-20: source tiles on disk
and an edit's cook through the asset pipeline, captured debug images, `erode`, and the brush
and re-cook benches.

**Read first.** Module spec: What to build items 16 and 19, "Data formats and schemas" (source
tiles, brush stroke log), the API sketch's Editing section, "Agent surface", the brush and
re-cook rows of Performance budgets, the brush property row of Testing, invariants 3 and 4, and
the Known trap on a ninth layer. `euc_terrain_cook`'s `SourceSet` (the cook reads the sources
within two cells), `apply_roads`, `FoliageScatter` and `forest.rs`; `euc_terrain`'s `Terrain`
and `FoliageInstances`. The agent-surface pattern: WPART-21 (`euc_world_cook/src/agent_surface.rs`,
its tests and registration) and POP-05; WPART-14's `debug_cells` and `draw_debug_cells` for
debug views as data plus `DebugDraw` lines.

**Change.**
- `euc_terrain_cook`: `src/edit.rs` (new: `TerrainDocument`, `TerrainEdit`, `BrushStroke`,
  `BrushOp`, `StrokeSample`, `FoliageInputs`, `EditId`, `EditReceipt`, `RecookReport`),
  `src/edit_log.rs` (new: the `MTED` edit log), `src/debug.rs` (new: `draw_splines`),
  `src/agent_surface.rs` (new, feature `tools`), `src/forest.rs` (`forest_document`;
  `forest_dense` is that document cooked), `src/lib.rs` (`TerrainCookError::BadEdit` and
  `EditLogDecode`), `Cargo.toml` (the `tools` feature, `euc_diagnostics`),
  `tests/edit.rs` and `tests/agent_surface.rs` (new).
- `euc_terrain`: `src/debug.rs` (new: `TerrainDataView`, `DebugGrid`,
  `Terrain::debug_grid`, `draw_tiles`), `Cargo.toml` (`euc_diagnostics`).
- `euc_engine_mcp`: the registration and `tests/terrain.rs` (new); `euc_engine_mcp_client`:
  `catalogue.json`. `docs/agents.md`.

**API.**

```rust
// euc_terrain_cook
pub enum BrushOp { Raise, Lower, Smooth, Flatten { height_m: f32 },
                   Paint { layer: TerrainLayerId }, Hole { cut: bool } }
pub struct StrokeSample { pub x: f64, pub z: f64, pub pressure: f32 }
pub struct BrushStroke { pub op: BrushOp, pub samples: Vec<StrokeSample>,
                         pub radius_m: f32, pub falloff: f32, pub strength: f32 }
pub enum TerrainEdit { Stroke(BrushStroke), PlaceSpline(SplineRoad), RemoveSpline { id: u32 },
                       PlaceFoliage(Vec<FoliagePlacement>), EraseFoliage(ScatterExclusion) }
pub struct FoliageInputs { pub types, pub rules, pub seed: u64, pub placements, pub exclusions }
pub struct TerrainDocument { /* sources, layers, splines, foliage, history, stale sets */ }
impl TerrainDocument {
    pub fn new(sources: SourceSet, layers: Vec<TerrainLayer>, splines: Vec<SplineRoad>,
               foliage: Option<FoliageInputs>) -> Result<Self, TerrainCookError>;
    pub fn apply(&mut self, edit: TerrainEdit) -> Result<EditReceipt, TerrainCookError>;
    pub fn undo(&mut self) -> Option<EditReceipt>;
    pub fn redo(&mut self) -> Result<Option<EditReceipt>, TerrainCookError>;
    pub fn history(&self) / redo_list(&self) / stale_tiles(&self) / stale_foliage(&self);
    pub fn cook_tiles(&self, cells: &[CellId]) -> Result<Vec<HeightfieldTile>, TerrainCookError>;
    pub fn cook_all_tiles(&self) -> Result<Vec<HeightfieldTile>, TerrainCookError>;
    pub fn foliage_scatter(&self) -> Result<Option<FoliageScatter>, TerrainCookError>;
    pub fn recook(&mut self, terrain: &mut Terrain, foliage: &mut FoliageInstances)
        -> Result<RecookReport, TerrainCookError>;
}
pub fn encode_edits<'a>(edits: impl IntoIterator<Item = &'a TerrainEdit>) -> Vec<u8>;
pub fn decode_edits(bytes: &[u8]) -> Result<Vec<TerrainEdit>, TerrainCookError>;
pub fn draw_splines(roads: &[RoadCurve], origin: WorldPos, draw: &mut DebugDraw) -> usize;
pub fn forest::forest_document(cells_per_side: u32) -> TerrainDocument;
// feature `tools`
pub struct TerrainSurface; pub struct SessionTerrain { pub document: TerrainDocument }
pub fn install_document(world: &mut World, document: TerrainDocument) -> Result<bool, _>;
pub const TERRAIN_INVARIANTS: [&str; 7];

// euc_terrain
pub enum TerrainDataView { Height, Slope, Layer, Weight(TerrainLayerId), Surface, Holes,
                            Density(Option<u16>) }
pub struct DebugGrid { pub min: [f64; 2], pub spacing_m: f64, pub columns: u32, pub rows: u32 }
impl Terrain { pub fn debug_grid(&self, view, grid: &DebugGrid,
                                 foliage: Option<&FoliageInstances>, out: &mut Vec<f32>); }
pub fn draw_tiles(terrain: &Terrain, min: [f64; 2], max: [f64; 2], holes: bool,
                  origin: WorldPos, draw: &mut DebugDraw) -> usize;
```

Tools, all taking `session`: `terrain_setup` (`world.write`; the forest test world at 1 to 4
cells a side, with or without foliage), `terrain_info`, `terrain_sample`, `terrain_tile_info`,
`terrain_history`, `terrain_debug_view`, `terrain_debug_lines` (`world.read`),
`terrain_stroke`, `terrain_spline_place`, `terrain_spline_remove`, `terrain_foliage_place`,
`terrain_foliage_erase`, `terrain_undo`, `terrain_redo`, `terrain_recook` (`world.write`; the
edit tools cook the stale region again unless `recook` is false).

**Steps.**
1. The document and the commands; a stroke dabs each sample over every source tile it reaches
   on a copy, refuses a ninth layer, and keeps the prior tiles for undo.
2. Stale tracking: a changed tile stales the tiles within two cells and the foliage within the
   scatter's reach; a spline stales the tiles under it and the foliage its distance curves
   reach; foliage edits stale foliage only.
3. The region cook: the sources within two cells of each stale cell, the roads applied to that
   copy, each cell cooked; then the foliage of stale cells from the updated `Terrain`.
4. The `MTED` edit log writer and reader.
5. Debug views: `debug_grid`, `draw_tiles`, `draw_splines`.
6. The surface, its registration, the catalogue.

**Tests.** `euc_terrain_cook/tests/edit.rs`: random strokes (300, with undos between) then undo
give the sources back bit for bit; redo gives the same sources and keeps edit numbers; a raise
lifts the ground under the brush and nowhere else; the stale region cooks to the same tiles as
a whole-world cook through strokes and a moved road; removing the road gives back the ground as
authored; a ninth layer is refused with nothing changed; bad strokes are refused; holes are cut
and filled and drawn; the edit log round-trips, replays to the same document and refuses
damaged bytes without panicking; foliage edits cook the same as a whole-world cook and undo;
the debug views read the cooked ground. `tests/agent_surface.rs`, on a host that is not the MCP
server: nothing before setup; strokes, undo, redo, recook; splines paint and go; foliage edits
and the density view; debug views and tile info; bad arguments name their field; a host's own
document; every tool meets the contract and its permission. `euc_engine_mcp/tests/terrain.rs`:
the same edits give the same ground in two of the server's sessions.

**Settings.** None.

**Done when.** `cargo test -p euc_terrain -p euc_terrain_cook --features
euc_terrain_cook/tools`, `cargo test -p euc_engine_mcp --test terrain --test contract`,
`cargo test -p euc_engine_mcp_client` and `cargo run -p xtask -- ci` pass.

**Review.** An edit changes only the authored inputs and is a pure function of the document
and the command; undo is exact; the region cook equals the whole cook; the reader of the edit
log never panics or over-allocates.

**Built (review).** As above. Provisional on: TERR-08 and TERR-09 (review; the document holds
TERR-08's foliage inputs, and `forest_dense` is now this document cooked, to the same bytes).
Choices made here:
- **The document is in `euc_terrain_cook`, not a `TerrainEditor` trait in `euc_terrain`.**
  Edits change float source tiles (invariant 4), which only the cook has, and the cook's
  shared-edge rules decide what a region cook needs. A runtime crate never edits.
- **Splines are applied at cook, never baked into the sources** (TERRAIN-D6): the document
  keeps the sources as authored, so removing or moving a road gives the ground back.
- **Undo keeps whole prior tiles.** A stroke's undo is the prior source tile of each cell it
  changed (66 KB for a 129² tile, about 1 MB for a 513² one; at most 256 edits are kept).
  Exact by construction, which the property test holds; rectangle patches that keep only the
  touched samples are TERR-20's if memory needs them. Undo is a linear history, not a patch by
  id: collaboration needs ordering rules the studio has not decided.
- **Smoothing reads neighbours within the tile.** At a tile's edge the cook's owner rule
  decides the shared sample, so there is no crack either way, and an edit stays a function of
  each tile alone.
- **The edit log is binary (`MTED`), not RON.** `euc_terrain`'s types carry no serde (nor do
  `WorldPos` and `Quat`), floats round-trip exactly, and a reader of our own refuses damage the
  way the other terrain payloads do.
- **Tools change the session's document, so they need `world.write`, not `asset.write`.**
  Nothing touches project files until source tiles live on disk (TERR-20). Foliage tools are
  `terrain_foliage_*` in one namespace: they share the document's history.
- **Debug views read cooked data**, so a server or a headless session has them; the level view
  of the drawn terrain stays the render feature's (its `TerrainDebugView`; these are
  `TerrainDataView`). Values come on a grid of up to 65,536 points
  (4,096 through the tool); lines are `DebugDraw` lines in metres from an origin.
- **The region cook takes the sources within two cells**, applies every road to that copy and
  cooks the stale cells: the same bytes as the whole cook, which a test holds through strokes
  and a moved road.
- Not built (TERR-20): source tiles on disk and the cook of an edit through the asset
  pipeline, `terrain.capture_debug_view` as an image, `erode`, the brush (8 ms) and re-cook
  (1 s) benches, `foliage.rule_preview`, and `foliage.remove` (TERR-10's removal).

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): met, `reviews/done-sweep/batch25-ruling.md` P2. The tool descriptions, read as an agent would; `catalogue.json` grew by 15
  tools.
- Person check (delegated, Decision Maker, 2026-11-28): met, `reviews/done-sweep/batch25-ruling.md` P1; the count bound is TERR-30. The `MTED` edit log is a new format (module spec, Human review: format
  changes).
- Carried to TERR-30 (delegated review, Decision Maker, 2026-11-28): `reviews/done-sweep/retro-633.md` S1, the `MTED` reader's count reservation.
- The property test runs 300 random strokes, not the spec's 10k cases, to keep the debug test
  run short.
- The `eucalyptus` MCP server does not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch26-ruling.md` #3, with its person checks decided in `reviews/done-sweep/batch25-ruling.md` P1 and P2; carry: TERR-30 (the reader's reservation); record `reviews/done-sweep/TERR-12.md`, on the ci at 488f5297 that batch 25 accepted (`ci-logs/done-sweep/main-ci-488f5297.log` and `-tail.log`; no file of its crates changed up to df3cce6e). Every dependency is `done`.

### TERR-20 Editor: source tiles on disk

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-12 | done |

**Goal.** A world's authored terrain lives in the project as files a person can keep in version
control: per cell, the float heights, the layer weights, the holes and a small RON meta file,
as the module spec's Data formats lay out. A `TerrainDocument` opens from those files and saves
its edited sources back to them, writing only the cells whose bytes changed. The bytes are a
function of the sources alone, so two machines that save the same document write the same
files, and the reader refuses damaged or oversized files without panicking or allocating what
they claim.

This WP was the outline "Editor: source tiles on disk, cook, images and benches". It keeps the
first reviewable piece, the files and the document's open and save. The rest is split out:
TERR-23 (an edit's region cook through the asset pipeline), TERR-24
(`terrain_capture_debug_view` as an image), TERR-25 (`erode`), TERR-26 (the brush and re-cook
benches, and rectangle undo patches if whole-tile undo costs too much) and TERR-27 (scatter rule
preview).

**Read first.** Module spec: What to build items 16 and 19, "Data formats and schemas" (source
tiles, brush stroke log), invariant 4 (float sources, quantised only at cook) and the Human
review rule on format changes. `euc_terrain_cook`'s `SourceSet`, `SourceTile` and
`check_source` (`src/lib.rs`), `TerrainDocument` (`src/edit.rs`) and the `MTED` edit log
(`src/edit_log.rs`). `euc_compress`'s `compress_zstd`, `zstd_frame_content_size` and
`BlockDecoder` (the only way to zstd, IO-05).

**Change.**
- `euc_terrain_cook`: `src/source_files.rs` (new: the four files, a tile's encode and decode,
  the directory's read and write), `src/edit.rs` (`TerrainDocument::open`, `save`,
  `source_meta`, `stroke_hash`), `src/lib.rs` (exports, `TerrainCookError::SourceFile`),
  `Cargo.toml` (`euc_compress`, `serde`, `ron`, `blake3`, all in the workspace already),
  `tests/source_files.rs` (new).
- The module spec's Data formats (the exact layout) and Implementation status; `progress.md`.

**API.**

```rust
// euc_terrain_cook
pub const SOURCE_FILE_VERSION: u16;           // 1
pub const MAX_SOURCE_FILE_LAYERS: usize;      // 32 layers in one tile's weights file
pub struct SourceMeta { pub procgen_source: Option<String>, pub last_stroke_hash: Option<String> }
pub struct SourceTileFiles { pub height: Vec<u8>, pub weights: Vec<u8>,
                             pub holes: Option<Vec<u8>>, pub meta: String }
pub fn encode_source_tile(tile: &SourceTile, meta: &SourceMeta)
    -> Result<SourceTileFiles, TerrainCookError>;
pub fn decode_source_tile(files: &SourceTileFiles)
    -> Result<(SourceTile, SourceMeta), TerrainCookError>;
pub fn source_cell_dir(cell: CellId) -> String;                    // "<x>_<y>"
pub fn read_source_dir(dir: &Path, grid: GridDesc)
    -> Result<(SourceSet, BTreeMap<CellId, SourceMeta>), TerrainCookError>;
pub fn write_source_dir(dir: &Path, sources: &SourceSet, meta: &BTreeMap<CellId, SourceMeta>)
    -> Result<SaveReport, TerrainCookError>;
pub struct SaveReport { pub written: Vec<CellId>, pub unchanged: usize }
impl TerrainDocument {
    pub fn open(dir: &Path, grid: GridDesc, layers: Vec<TerrainLayer>,
                splines: Vec<SplineRoad>, foliage: Option<FoliageInputs>)
        -> Result<TerrainDocument, TerrainCookError>;
    pub fn save(&self, dir: &Path) -> Result<SaveReport, TerrainCookError>;
    pub fn source_meta(&self, cell: CellId) -> Option<&SourceMeta>;
    pub fn stroke_hash(&self) -> Option<String>;   // BLAKE3 of the history's MTED log
}
```

**Steps.**
1. The file layouts: `height.r32f.zst` and `weights.layers.zst` are one zstd frame each of a
   small header (magic, version, resolution, layer ids) and the raw little-endian planes;
   `holes.bits` is a header and a bitmask, written only for a tile with hole flags;
   `meta.ron` is `(version, cell, resolution, layers, procgen_source, last_stroke_hash)`.
2. The tile's encode and decode, with the reader's checks: magic, version, sizes from the frame
   header before decoding, padding bits, and the meta agreeing with the other files.
3. The directory: one `<x>_<y>` folder per level-0 cell; reading skips files and dot entries
   and refuses other folders; writing goes through a temporary file and a rename and leaves a
   file whose bytes are unchanged alone.
4. The document's open and save, keeping each cell's meta; save stamps the stroke hash.

**Tests.** `euc_terrain_cook/tests/source_files.rs`: a tile round-trips bit for bit (negative
zero, tiny and extreme heights, layers, holes, no holes) and encodes to the same bytes twice;
a document saved and opened has the same sources and cooks to the same tiles; after strokes a
save writes only the cells they changed, a second save writes nothing, and the meta carries the
stroke hash and keeps a procgen source; every truncation of each file, flipped bytes, a wrong
magic or version, a frame that claims more than a tile holds, set padding bits and a meta that
disagrees are refused without panicking; a stray folder and a missing file are refused, dot
entries are skipped.

**Settings.** None.

**Done when.** `cargo test -p euc_terrain_cook` and `cargo run -p xtask -- ci` pass.

**Review.** The bytes are a function of the sources alone (no time, path or machine in them);
the reader never panics or over-allocates; a save touches only the cells that changed; the
format is versioned, and is a new format for a person to read (module spec, Human review).

**Built (review).** As above. Provisional on: TERR-12 (review; the document and the `MTED`
log the stroke hash is taken over). Choices made here:
- **Blocks of 64 KiB, not one zstd frame a file.** `euc_compress` decodes a window of at most
  128 KiB (IO-05), and a 513² tile's heights are 1 MB, so each file is a small header, a block
  table and independent frames, as `.mpak` blocks are. Nothing in `euc_compress` changed. The
  files are not a bare zstd stream: `zstd -d` does not read them.
- **Heights split into byte planes.** The `f32` bits are stored as four planes (every height's
  low byte, then the next), which zstd compresses far better than floats in order; smooth hero
  ground comes to under 60% of the raw floats (a test holds it). Exact round trip: the bits are
  kept, negative zero and subnormals included.
- **`meta.ron` is written by hand and read with `ron`**, so its text does not move with `ron`'s
  pretty printer; unknown fields are refused. The meta repeats the cell, resolution and layer
  ids, and a file that disagrees with its folder or its other files is refused.
- **`holes.bits` only for a tile with hole flags**, so a tile without holes keeps an empty
  `holes`, as the cook's `SourceTile` has it; a save removes a stale one.
- **A save writes only changed files**, each through a temporary file and a rename; a folder's
  other entries are left alone. Reading skips files and dot entries (`.git`) and refuses any
  other folder not named for a cell, and checks file sizes before reading them.
- **The stroke hash is BLAKE3 over the history's `MTED` log**, stamped on every cell's meta at a
  save with edits; a save with no edits keeps each cell's opened hash. The edit log itself is
  not written: the spec's squash on save is the tiles.
- At most 32 layers in one tile's file (8.4 MB of weights at 513²); the cook draws at most 8.
- No new crates: `euc_compress`, `ron`, `serde` and `blake3` are in the workspace already; the
  new `euc_terrain_cook` → `euc_compress` edge is to a lower layer, so `layers.ron` is unchanged.
  zstd output is pinned by the exact libzstd version, so the bytes are stable on every machine
  with it.

Still open:
- Carried to TERR-31 (delegated review, Decision Maker, 2026-11-28): `reviews/done-sweep/retro-645.md` S1, detecting a torn save; due before any project keeps source tiles.
- Person check (delegated, Decision Maker, 2026-11-28): met, `reviews/done-sweep/batch25-ruling.md` P3; torn-save detection is TERR-31. The source tile files are a new format (module spec, Human review: format
  changes), version 1.
- Person check (delegated, Decision Maker, 2026-11-28): met, `reviews/done-sweep/batch25-ruling.md` P4. The folder layout (`<x>_<y>` per level-0 cell, the caller giving the grid) and
  where a project keeps it are the studio's and the asset pipeline's to place (TERR-23).
- The `eucalyptus` MCP server does not connect in this container, so the board was not updated.

**Spec.** What to build 16 and 19; Data formats (source tiles).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch26-ruling.md` #4, with its person checks decided in `reviews/done-sweep/batch25-ruling.md` P3 and P4; carry: TERR-31 (detect a torn save), due before any project keeps source tiles; record `reviews/done-sweep/TERR-20.md`, on the ci at 488f5297 that batch 25 accepted (`ci-logs/done-sweep/main-ci-488f5297.log` and `-tail.log`; no file of its crates changed up to df3cce6e). Every dependency is `done`.

### TERR-23 Editor: an edit's region cook through the asset pipeline

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-20 | done |

**Goal.** A world's terrain cooks from its source tiles through the derived-data cache: each
cell's `"terrain"`, `"terrain_hlod"` and `"foliage"` payload is a cook step keyed by exactly what
it reads, so a cook after an edit cooks only the payloads whose inputs changed, and reads every
other payload from the cache, local or shared, without decoding a source tile. A clean checkout
cooks from the cache a cook farm filled; the editor's re-cook of an unsaved edit goes through the
same steps and the same keys as the farm's cook of the saved files. The bytes are the ones the
in-memory cooks give (`SourceSet::cook_all`, `cook_far`, `FoliageScatter::cook_all` and
`TerrainDocument::recook`).

Split from TERR-20. Worked examples: WPART-19 (`HlodCooker`: a step a proxy, children by bytes,
meshes by checked hash), WPART-26 (`CellEntityCooker`) and GEOM-14.

**Read first.** Module spec: What to build 16 and 17, Data formats (source tiles, cooked tile
payload, foliage payload, HLOD heightfields), Integration points (asset-pipeline), the re-cook
row of Performance budgets, invariants 3 and 4. `euc_ddc/src/step.rs` (`CookStep`, `CookCtx`,
`StepInputs`, `StepRunner::run` and `double_cook`); `Cooker::step_runner` in the asset
pipeline's `cook.rs`; `euc_world_cook/src/hlod_cache.rs`. In `euc_terrain_cook`: `SourceSet::cook`
(the two-cell rule), `apply_roads` and `RoadCurve::bounds`, `cook_far` and `far_source`,
`FoliageScatter::cook_cell` and `reach_m`, `TerrainDocument::cook_tiles` and `recook`,
`read_source_dir`, and the `MTED` encoder (`edit_log.rs`).

**Change.**
- `euc_terrain_cook`: `src/cache.rs` (new: `TerrainSources`, `SourceDir`, `source_tile_hash`,
  the four steps, `TerrainCooker`, `TerrainCook`, `TerrainStep`), `src/far.rs` (the far source
  built a leaf tile at a time, so a step fetches the tiles it reads one by one; `cook_far` uses
  the same code), `src/foliage.rs` (a spacing floor, so a cell's step with the placements near it
  has the whole world's reach), `src/roads.rs` (the cells a road's conform reaches),
  `src/source_files.rs` (one cell's files read on their own), `src/edit.rs`
  (`TerrainDocument::cooker` and `recook_cached`), `src/lib.rs` (exports,
  `TerrainCookError::Step`), `Cargo.toml` (`euc_ddc`, layer 0: no new edge in `layers.ron`),
  `tests/cache.rs` (new).
- The module spec's Implementation status; `progress.md`.

**API.**

```rust
// euc_terrain_cook
pub const TERRAIN_TILE_STEP: &str = "euc.terrain.tile";
pub const TERRAIN_FAR_SOURCE_STEP: &str = "euc.terrain.far_source";
pub const TERRAIN_FAR_STEP: &str = "euc.terrain.far";
pub const TERRAIN_FOLIAGE_STEP: &str = "euc.terrain.foliage";
pub const TERRAIN_STEP_VERSION: u32 = 1;

/// Source tiles a cook reads, one cell at a time, each named by its content hash.
pub trait TerrainSources: Sync {
    fn grid(&self) -> GridDesc;
    fn cells(&self) -> Vec<CellId>;                       // ascending
    fn tile_hash(&self, cell: CellId) -> Option<[u8; 32]>;
    fn tile(&self, cell: CellId) -> Result<Cow<'_, SourceTile>, TerrainCookError>;
}
impl TerrainSources for SourceSet { .. }
/// A folder of source tiles (TERR-20's layout), read a cell at a time: opening hashes every
/// tile once and keeps only the hashes.
pub struct SourceDir { .. }
impl SourceDir { pub fn open(dir: &Path, grid: GridDesc) -> Result<SourceDir, TerrainCookError>; }
impl TerrainSources for SourceDir { .. }
pub fn source_tile_hash(tile: &SourceTile) -> [u8; 32];   // BLAKE3 of the decoded tile

pub enum TerrainStep { Tile, FarSource, Far, Foliage }
pub struct TerrainCooker<'a> { .. }
impl<'a> TerrainCooker<'a> {
    pub fn new(sources: &'a dyn TerrainSources, splines: &[SplineRoad],
               foliage: Option<&FoliageInputs>, runner: &'a StepRunner)
        -> Result<TerrainCooker<'a>, TerrainCookError>;
    pub fn with_far_levels(self, levels: u8) -> Self;   // far tiles of levels 1..=levels
    pub fn with_workers(self, workers: usize) -> Self;  // threads over the cells of a step kind
    /// Every payload of the world, or those of `region`'s leaf cells and the far cells over them.
    pub fn cook(&self, region: Option<&[CellId]>) -> Result<TerrainCook, TerrainCookError>;
    /// The steps whose two cooks past the cache differ: none, for a deterministic cook.
    pub fn double_cook(&self) -> Result<Vec<(TerrainStep, CellId)>, TerrainCookError>;
}
pub struct TerrainCook {
    pub tiles: Vec<(CellId, Vec<u8>)>,    // "terrain" payloads (MTRT), ascending
    pub far: Vec<(CellId, Vec<u8>)>,      // "terrain_hlod" payloads (MTRT), by level then cell
    pub foliage: Vec<(CellId, Vec<u8>)>,  // "foliage" payloads (MTFL), ascending
    pub rebuilt: Vec<(TerrainStep, CellId)>,  // steps cooked this time, in cook order
    pub cached: u32, pub verified: u32,
}
impl TerrainDocument {
    pub fn cooker<'a>(&'a self, runner: &'a StepRunner) -> Result<TerrainCooker<'a>, _>;
    /// `recook` through the cache: the stale tiles and foliage lists.
    pub fn recook_cached(&mut self, runner: &StepRunner, terrain: &mut Terrain,
                         foliage: &mut FoliageInstances) -> Result<TerrainCook, _>;
}
```

**Steps.**
1. `source_tile_hash`: BLAKE3 over a versioned raw form of the decoded tile (cell, resolution,
   height bits, each layer's id and weights, the hole flags). The hash is of the tile, not of its
   files, so the editor's unsaved tiles and the files a farm reads give the same keys. Not the
   meta: a save stamps every cell's `meta.ron` with the stroke hash, and nothing the cook reads
   is in it but what the other files repeat.
2. `euc.terrain.tile`, one step a leaf cell with a source. Inputs: `cell` (the grid and the
   cell), `sources` (the cell and hash of every source within two cells, ascending) and `roads`
   (an `MTED` log of the splines whose conform reaches one of those cells, by id). Sources go
   in by hash, as WPART-19's meshes do: the step fetches each tile from `TerrainSources` and
   refuses one whose hash is not the one keyed. It applies the roads to that region and cooks
   the cell: the `MTRT` payload.
3. `euc.terrain.far_source`, one step a cell of each far level: inputs `cell` and the hashes of
   the leaf sources its samples come from (the leaf cells under it and the ring one cell wide
   around them, for the edge owners). It builds the far source a leaf tile at a time, so it
   never holds more than one, and outputs it in the raw form of step 1 (empty for no source).
   `euc.terrain.far`: inputs `cell` and the far sources within two far cells, by bytes; it cooks
   the far tile as `cook_far` does. A far source that cooks to the same bytes after an edit stops
   the chain, as a WPART-19 child does.
4. `euc.terrain.foliage`, one step a leaf cell when the world has foliage. Inputs: `cell`;
   `rules` (the types, the rules, the world seed and the world's widest spacing); `placements`,
   `exclusions` and `roads` (`MTED` logs of those within the scatter's reach of the cell, in the
   world's order; roads only when a rule measures spline distance); `ground` (the cooked tiles
   within the reach, by bytes: the tile steps' outputs). The widest spacing sets the reach, so a
   cell's step with only the placements near it scatters what the whole world's does; types and
   rules are re-encoded in the step and checked against the input.
5. `TerrainCooker::cook` runs the tile steps, the far steps level by level and the foliage steps,
   the cells of each kind on up to `workers` threads, results in cell order so the first error
   does not depend on the thread count. A region cooks the tiles and foliage of its cells (and
   the tiles their foliage reads) and the far cells within three far cells of them; anything
   whose inputs did not change is a hit.
6. `TerrainDocument::recook_cached` cooks the stale region through the cooker and puts the tiles,
   far tiles and foliage lists into the world as `recook` does.

**Tests.** `euc_terrain_cook/tests/cache.rs`, on a 4×4-cell world with layers, holes, a hero tile,
two roads and foliage: the cached cook equals the in-memory cooks bit for bit (tiles, far tiles
of levels 1 and 2, foliage) on 1, 2 and 7 workers; a second cook is all hits and fetches no
source tile; a reopened cache and a second machine through a `FolderShare` cook nothing; a
`SourceDir` over the saved files gives the same keys and bytes as the `SourceSet`; after a
stroke in one corner only the tiles within two cells of it, the far tiles over them and the
foliage within reach are cooked again, and undoing it is all hits; moving a road re-cooks only
what its old and new footprints reach; a placement re-cooks only the foliage near it; a region
cook equals the whole cook for its cells; `recook_cached` gives the `Terrain` and
`FoliageInstances` `recook` gives; the double cook and a 100% sample find nothing; a source that
changed under its hash is a step error that caches nothing.

**Settings.** None. The cache, its shared address, the double-cook sample and the workers are
the asset pipeline's (`ddc.*`, `cook.verify_sample_pct`, `cook.workers`), carried by the
`StepRunner`.

**Done when.** `cargo test -p euc_terrain_cook`, `cargo test -p euc_terrain_cook --features tools`,
`cargo run -p xtask -- check-deps` and `cargo run -p xtask -- ci` pass.

**Review.** Each step's inputs hold everything it reads, and the sources it fetches are checked
against their keyed hashes. No step output depends on the worker count, the region asked for or
what else is in the cache. The gate test fails if a tile's key takes in a source more than two
cells away, or a foliage key a placement outside its reach.

**Built.** As above. Provisional on: TERR-20, TERR-12 and TERR-08 (review; the
source files, the document and the foliage cook these steps wrap). Choices made here:
- **The steps live in `euc_terrain_cook` over `euc_ddc`, not as a `Processor` in the asset
  pipeline.** `euc_ddc` is layer 0 and links no engine crate; the asset pipeline is layer 1 and
  would bring its importers into the terrain cook. The caller hands over
  `Cooker::step_runner()` (cache, shared cache, double-cook sample, host tag), as WPART-19's
  `HlodCooker` does. No new edge in `layers.ron`.
- **Sources are keyed by the hash of the decoded tile, not of their files.** The editor's unsaved
  tiles and a farm's files then give the same keys, so a clean checkout reads what the farm
  cooked and the editor reads what a clean checkout cooked. `meta.ron` is in no key: a save
  stamps every cell's meta with the stroke hash, and the cook reads nothing else from it. The
  cost is that `SourceDir::open` decodes each tile once to hash it (decoding is cheap; zstd
  encoding is the slow side), and keeps only the hashes.
- **Sources go in by hash and are checked in the step; cooked tiles and far sources go in by
  bytes.** The WPART-19 split: a key never hashes 25 neighbouring source tiles' bytes, and a step
  that would read a changed tile fails and caches nothing. A cooked tile or far source that comes
  out the same after an edit stops the chain above it.
- **Each key holds only what reaches the cell.** Splines by their conform footprint for tiles and
  by the rules' spline reach for foliage (none when no rule measures spline distance);
  placements and exclusions within the scatter's reach. The world's widest spacing is an input
  of its own (a crate-private spacing floor on `FoliageScatter`), so a cell's step with only the
  placements near it has the whole world's reach. The tests hold every such step to the
  in-memory cooks bit for bit, and its rebuilt cells to the document's stale sets.
- **A far source is built a leaf tile at a time.** `cook_far` now uses the same code, which a
  test holds to TERR-02's point-by-point build on worlds with a hero tile, ragged edges and more
  than eight layers. A far step never holds more than one leaf tile, and the far tile is keyed
  by the 25 far sources around it rather than by thousands of leaf hashes at level 7.
- **Strict determinism.** The cook uses only `f64` add, multiply, divide, round and square
  root, integer hashing and `euc_math::det`, so every kind of host shares entries; the double
  cook and a 100% sample find nothing.
- **A region cooks its cells' tiles and foliage (and the tiles their foliage reads) and the far
  cells within three far cells.** Anything whose inputs did not change is a hit, so a generous
  region costs keys, not cooks.
- **The layer table is in no key**: no cooked payload reads it. Far tiles are cooked from the
  sources as authored, without the roads, as `cook_far` is.
- Not built: a command that cooks a world's terrain with the `Cooker`'s runner (no world cook
  command writes terrain payloads yet; WPART-28's is HLOD only), the road meshes and `MTRD` lane
  data as steps, the `ShelterMask` blob, and the re-cook bench (TERR-26).

Still open:
- Person check (delegated, Decision Maker, 2026-12-08): approved, reviews/done-sweep/batch41-ruling-a.md Q5. Person check: the step names, versions and inputs are a cache format: changing how an input
  is written empties every terrain cache entry, local and shared (`TERRAIN_STEP_VERSION`).
- Person check (delegated, Decision Maker, 2026-12-08): decided, reviews/done-sweep/batch41-ruling-a.md P5. Person check: far tiles keep TERR-02's rule of no roads; whether far ground should carry the
  roads' conform is a look decision.
- `tests/cache.rs` takes about a minute in a debug build (full cooks of a 4×4-cell forest with
  foliage on three worker counts).
- (Delegated, Decision Maker, 2026-12-08: moot: the full ci at 356e91b5 ran cargo-deny and Miri, and the marking records the status.) The `eucalyptus` MCP server does not connect in this container, so the board was not updated.

**Spec.** What to build 16 and 17; Data formats (source tiles, cooked payloads); Integration
points (asset pipeline).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-a.md` row 7; record `reviews/done-sweep/TERR-23.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since) and `ci-logs/sweep2/extra-b41.log` L644 for `--features tools`. Every dependency is `done`.

### TERR-24 Editor: debug views captured as images

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TERR-12 | done |

**Goal.** An agent can look at the terrain as the renderer draws it, beside the numbers
`terrain_debug_view` gives: `terrain_capture_debug_view` draws a session's cooked terrain from a
camera with one of `euc_terrain_render`'s `TerrainDebugView`s (the level view or the layer
weights) and returns a PNG through `ToolOutput::with_image`, as POP-05's heatmaps do.

Split from TERR-20. **The question this WP answers**: where the tool lives. It must be a
`terrain_*` tool, and the `terrain` namespace is `euc_terrain_cook`'s surface, but the cook crate
links no renderer, and drawing needs `euc_terrain_render`, the renderer and a device.

**Read first.** Module spec: Agent surface (`terrain.capture_debug_view` needs `capture`),
What to build 19 (the debug views). `euc_terrain_render`'s `TerrainDebugView`,
`TerrainFeature` and `tests/gpu.rs` (the rig that grabs the G-buffer's albedo after the terrain
pass). `euc_terrain_cook/src/agent_surface.rs` (`TerrainSurface`, `debug_view`). The POP-05
heatmap and `euc_post`'s capture (`encode_png`, `with_image`). `layers.ron` (engine MCP is layer
6; terrain render 3).

**Change.**
- `euc_terrain_render`: `src/capture.rs` (new: `capture_debug_view`, `DebugCapture`,
  `CaptureError`, a copy feature that grabs the albedo after the terrain pass), `src/lib.rs`.
- `euc_terrain_cook`: `src/agent_surface.rs` (`DebugViewCapture`, `CaptureRequest`,
  `CaptureView`, `TerrainSurface::with_capture`, the tool), `src/lib.rs` (exports),
  `tests/agent_surface.rs`.
- `euc_engine_mcp`: `src/terrain_capture.rs` (new: `TerrainGpuCapture`), `src/lib.rs`
  (registration), `Cargo.toml` (`euc_terrain`, `euc_terrain_render`: downward edges, no
  `layers.ron` change), `tests/terrain.rs`.
- `euc_engine_mcp_client/catalogue.json` regenerated. It also carries TERR-25's agent tools
  (`terrain_stroke` op `erode`, `terrain_erode`), which waited for a regenerated catalogue.
- Docs: this WP, TERR-25's Built paragraph, the module spec's Implementation status,
  `docs/agents.md`, `progress.md`.

**API.**

```rust
// euc_terrain_render
pub struct DebugCapture { pub view: TerrainDebugView, pub eye: WorldPos, pub target: WorldPos,
    pub fov_y: f32, pub width: u32, pub height: u32, pub lod: LodConfig }
pub fn capture_debug_view(device: &Device, terrain: &Terrain, capture: &DebugCapture)
    -> Result<Vec<u8>, CaptureError>;            // opaque RGBA8 sRGB, black where no ground
pub const CAPTURE_SIZE: RangeInclusive<u32>;      // 16..=2048 pixels a side
pub const CAPTURE_POOL_SLOTS: u32;                // 1,024 tiles

// euc_terrain_cook (tools)
pub enum CaptureView { Lod, Weights }
pub struct CaptureRequest { pub view: CaptureView, pub eye: WorldPos, pub target: WorldPos,
    pub fov_y_deg: f32, pub width: u32, pub height: u32 }
pub trait DebugViewCapture: Send + Sync {
    fn capture(&self, terrain: &Terrain, request: &CaptureRequest) -> Result<Vec<u8>, String>;
}
impl TerrainSurface { pub fn with_capture(self, capture: Arc<dyn DebugViewCapture>) -> Self; }
```

`terrain_capture_debug_view {session, view: "lod" | "weights", eye, target, fov_deg?, width?,
height?}` → `{view, eye, target, fov_deg, width, height}` and one PNG image. Permission
`capture`. Defaults: 60°, 512 × 512; sides 16 to 1,024.

**Steps.**
1. `capture_debug_view`: a renderer on the device, the material feature, the terrain feature
   synced to the terrain with the debug view, and a copy feature that copies `gbuffer.albedo`
   at `PostOpaque`; one frame; read back; alpha forced to 255.
2. The hook: the surface lists and serves the tool only when the host gave it a
   `DebugViewCapture`; the request is parsed and checked before the session is touched.
3. `TerrainGpuCapture` in the server: a headless device per capture, `capture_debug_view`,
   `encode_png`. No adapter is an error naming it.
4. Regenerate the client catalogue.

**Tests.**
- Cook surface, with a stub capture: the tool is listed only with a capture, meets the
  contract, needs `capture`, refuses a session with no terrain, passes the camera and defaults
  through and returns the host's bytes as an image.
- Server, on the adapter present (skipped without one): the level view over the forest is
  opaque, the size asked for, ground with no gaps below the horizon, more than one level's
  colour, the same bytes twice; the weights view from above is all ground and differs; bad
  view, point, size and field of view name their field; without a capture the tool is unknown.
- TERR-25's tools: a region erosion and an erode stroke change the ground, undo restores it,
  the history says `erode`, bad parameters are refused.

**Settings.** None.

**Done when.** The tool returns the pictures through the server; the tests pass; `xtask ci`
passes.

**Review.** The hook rather than a terrain → render edge or a second namespace; the views the
render feature has (the module spec also names surface and density).

**Built.** As above. Provisional on: TERR-12 (review), whose surface this extends, and
TERR-25 (review), whose edits the new erosion tools drive.

- **A hook, not an edge.** Tool names are `<namespace>_<verb>` and a namespace is registered
  once, so the tool belongs to the cook crate's `terrain` surface. The cook crate links no
  renderer (it runs in cook workers and the asset pipeline); a cook → render edge would pull the
  GPU into every cook. So the surface takes a `DebugViewCapture` from its host and the engine's
  MCP server, which already links renderers, gives it one that draws with
  `euc_terrain_render`. A host without one, such as a cook worker, does not list the tool.
- **The terrain alone, unlit.** The capture draws only the terrain feature and copies the
  G-buffer's albedo after the terrain pass, so the debug colours reach the picture exactly, with
  no sky, light, fog or tone mapping. Black where no ground was drawn, opaque.
- **A device per capture.** Simple and stateless. A host that captures often can keep one in
  its own `DebugViewCapture`.
- **Two views.** `lod` and `weights` are what the render feature draws. Surface types and
  foliage density are drawn by no shader yet; `terrain_debug_view` gives them as numbers.
- **TERR-25's tools here**, since this PR regenerates the catalogue: `terrain_stroke` op
  `erode` and `terrain_erode` (a rectangle), each with `erosion` (thermal by default),
  `iterations` (32), `talus_slope` (1) and `rain_m_per_s` (0.01); the document checks ranges.

Still open:
- Surface-type and density views drawn on the GPU, so the picture covers every view the module
  spec names.
- Person check (delegated, Decision Maker, 2026-12-08): the `DebugViewCapture` hook decided, reviews/done-sweep/batch41-ruling-a.md P6. Person check: the hook (`DebugViewCapture`) as the way a renderer reaches the cook crate's
  surface.
- (Carried to VER-23, batch41-ruling-a.md P1.) Person check: open a capture on a real GPU; CI and this container have only lavapipe.
- Released (batch43-ruling-b.md row 7): TERR-25 is `done`.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server does not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-a.md` row 8, released by `batch43-ruling-b.md` row 7 (TERR-25 `done`); record `reviews/done-sweep/TERR-24.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d and 1ba55f37, docs-only since). Every dependency is `done`. Carried to VER-23: see its Person-check lines.

### TERR-25 Editor: erosion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-12 | done |

**Goal.** A person or an agent can weather the authored ground: `erode` as a brush op and as
a whole-rectangle edit, thermal (steep ground slides until it holds) or hydraulic (rain runs
downhill, picks up soil where it runs fast and drops it where it slows). Erosion works on the
float sources like any stroke, is undoable like any stroke, lands in the `MTED` edit log, and
gives the same bits on every machine, so a replayed or collaborator's log builds the same
world.

Split from TERR-20. **The question this WP answers**: reuse procgen's erosion nodes
(`terrain.erode_thermal@1`, `terrain.erode_hydraulic@1`, PROC-06/07) through a terrain → procgen
crate edge, or give terrain its own erosion edit.

**Read first.** Module spec: What to build 16 (the stroke log names "erode-lite"), the
`BrushStroke` schema (`BrushOp::Erode`), Data formats (brush stroke log), invariant 4 (float
sources), and Dependencies (procedural-generation: "procgen depends on us"). The procgen
spec's erosion nodes and `euc_procgen_nodes_offline/src/erosion.rs`. `TerrainDocument::stroke`
and `dab_tile` (`src/edit.rs`), the edge rule `SourceSet::point` (`src/lib.rs`), the `MTED`
log (`src/edit_log.rs`). `docs/game-engine/layers.ron` (procgen and terrain crates).

**Change.**
- `euc_terrain_cook`: `src/erosion.rs` (new: `Erosion`, `ErodeRegion`, the limits, the shared
  lattice and both kernels), `src/edit.rs` (`BrushOp::Erode`, `TerrainEdit::Erode`, the
  document applying them, stale marking), `src/edit_log.rs` (version 2: the new op and edit),
  `src/agent_surface.rs` (the edit's history line only), `src/lib.rs` (exports), `tests/erosion.rs`
  (new).
- Docs: this WP, the module spec's Implementation status and Data formats, `progress.md`.
- No new crate, dependency or layer edge.

**API.**

```rust
// euc_terrain_cook
pub const MAX_EROSION_ITERATIONS: u16;      // 256
pub const MAX_EROSION_SAMPLES: usize;       // 1,050,625 lattice points (1,025²) in one erosion
pub const MAX_TALUS_SLOPE: f32;             // 16 (rise over run)
pub const MAX_RAIN_M_PER_S: f32;            // 1
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Erosion {
    Thermal { iterations: u16, talus_slope: f32 },
    Hydraulic { iterations: u16, rain_m_per_s: f32 },
}
pub enum BrushOp { /* ... */ Erode(Erosion) }
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ErodeRegion { pub min: [f64; 2], pub max: [f64; 2], pub erosion: Erosion, pub strength: f32 }
pub enum TerrainEdit { /* ... */ Erode(ErodeRegion) }  // kind "erode"
pub const EDIT_LOG_VERSION: u16;            // 2; a log without erosion is still written as 1
```

**Steps.**
1. One lattice for an erosion: the rectangle's fine-lattice points at the step of the finest
   tile it touches (a hero tile's spacing when one is in reach). A point a tile holds starts at
   its owner's height (the cook's edge rule); a point between a standard tile's samples starts
   on that tile's bilinear surface; a point no tile covers is absent and acts as a wall.
2. The kernels, in `f32` with the procgen nodes' models: thermal moves `rate × (drop − talus)`
   to each of the four side neighbours; hydraulic is the virtual-pipe model (rain, outflow
   scaled to what a cell holds, water and sediment moved, erosion and deposition toward the
   carrying capacity, evaporation). The rectangle's edge is closed: nothing crosses it, so
   material is kept and nothing outside changes. Hydraulic drops the sediment still in the
   water at the end.
3. A brush stroke erodes once over the stroke's footprint; a point's weight is the strongest
   dab there (the dab weight times pressure) times strength. A region edit weighs every point
   by its strength. Each sample takes `start + weight × (eroded − start)`, written to every tile
   that holds it so seams agree; a sample whose change is zero keeps its bits.
4. Document: checks (iterations 1..=256, talus 0..=16, rain 0..=1, strength 0..=1, the
   lattice at most 1,048,576 points, a non-empty finite rectangle), undo as whole tiles, stale
   marking as for a stroke.
5. `MTED` version 2: brush op 6 (`Erode`) and edit tag 5 (region erosion). The writer writes
   version 1 when no edit erodes, so every existing log, stroke hash and TERR-23 cache key stays
   byte for byte; the reader reads both and refuses erosion in a version-1 log.

**Tests** (`tests/erosion.rs`, unit tests in `src/erosion.rs`).
- Thermal relaxes a spike and a cliff to the talus slope or flatter; total height is kept to
  float rounding inside a closed rectangle; nothing outside the rectangle changes.
- Hydraulic on a cone carves its flanks and drops material at its foot; total volume is kept
  to rounding.
- An erosion across tile edges leaves every shared sample equal in every tile that holds it;
  one across a hero tile's edge erodes at the hero spacing.
- A stroke with zero strength, or on flat ground, changes nothing; undo puts back the bits;
  redo and a replayed log give the same bits; two runs give the same bits.
- The log round-trips both edits; a log without erosion is version 1 and byte-identical to
  before; erosion in a version-1 log, a NaN or out-of-range parameter, and an oversized lattice
  are refused.
- The document's stale sets after an erosion cover the changed cells and their neighbours.

**Settings.** None: the limits are format bounds like `MAX_BRUSH_RADIUS_M`, not tuning.

**Done when.** Both edits apply, undo, redo and replay bit for bit; the log changes are
documented; the tests pass; `xtask ci` passes.

**Review.** The choice of terrain's own erosion over procgen's nodes; the version-2 log; the
closed rectangle edge.

**Built.** `src/erosion.rs`, the document, the log and `tests/erosion.rs` as above.
Provisional on: TERR-12 and TERR-20 (both review), whose document, edge rule and log this
extends.

- **Terrain's own erosion, not procgen's nodes.** The module spec has procgen depending on
  terrain (procgen writes source tiles through terrain's API; PROC-20 asks for that
  procgen → terrain edge). Reusing `terrain.erode_*` from `euc_terrain_cook` would add the
  reverse edge between the same two modules, a protected `layers.ron` change that makes the
  two depend on each other's crates and ties a saved edit's result to a procgen node's version
  and its `ProcNode`/`Field`/`Params` interface. Erosion as an edit also needs what the nodes
  do not have: a weight per sample from the brush, the cook's edge-ownership across tiles of two
  densities, and a closed rectangle so an edit never reaches past what it marks stale. The
  kernels are short (about 200 lines) and use the same models, so the two read the same and
  could later share one copy in a crate both may depend on (`euc_terrain`, which procgen will
  depend on anyway) if a person wants them identical.
- **One lattice at the finest touched spacing**, starting from the owner's heights and a
  standard tile's bilinear surface between its samples; written back to every holder, so seams
  agree and a hero tile erodes at its own density. A sample whose change is zero keeps its
  bits, so an erosion that moves nothing changes no tile and marks nothing stale.
- **A closed edge.** Material is kept (thermal exactly up to rounding; hydraulic drops what the
  water still carries at the end) and nothing outside the rectangle or the stroke's footprint
  moves. The cost is a visible rim when a region's edge cuts a steep slope at full strength; the
  brush's falloff hides it.
- **A stroke erodes once**, weighed at each point by its strongest dab, rather than once per
  dab: a stroke of 4,096 dabs would otherwise run 4,096 simulations. Its cost is bounded by the
  lattice limit (1,025², 8 × 8 standard tiles) and 256 iterations.
- **Fixed rates.** Only iterations and talus slope (thermal) or rain (hydraulic) are
  parameters; the other rates are procgen's defaults, so a log entry is 7 bytes of erosion and
  the format need not change to tune them.
- **`MTED` version 2 only when needed.** A log without erosion is still written as version 1,
  so every existing log, stroke hash and TERR-23 cache key keeps its bytes.
- Agent tools: `terrain_stroke` op `erode` and `terrain_erode` (a region), added with TERR-24,
  which regenerated the tool catalogue.
- Not built: erosion of layer weights (a sediment or flow mask painted as a layer).

Still open:
- Person check (delegated, Decision Maker, 2026-12-08): decided, reviews/done-sweep/batch43-ruling-b.md P3, kernels stay terrain's own; a shared copy only if a person later wants them identical. Person check: terrain's own erosion rather than a terrain → procgen edge, and whether the
  kernels should later move to one shared copy.
- Person check (delegated, Decision Maker, 2026-12-08): approved, reviews/done-sweep/batch43-ruling-b.md Q1a. Person check: `MTED` version 2 (brush op 6, edit tag 5) is a saved format.
- Person check (delegated, Decision Maker, 2026-12-08): decided, reviews/done-sweep/batch43-ruling-b.md P3. (Carried to VER-23, batch43-ruling-b.md P1.) Person check: the closed rectangle edge and once-per-stroke erosion are behaviour an artist
  will see.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server does not connect in this container, so the board was not updated.
- Filed TERR-36 (batch43-ruling-b.md F1): the erosion's output pinned for runs on other machines.

**Spec.** What to build 16; Data formats (brush stroke log).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-b.md` row 1; record `reviews/done-sweep/TERR-25.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d and 1ba55f37, docs-only since). Every dependency is `done`. Carried to VER-23: see its Person-check lines.

### TERR-26 Editor: brush and re-cook benches, undo patches

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TERR-12 | done |

**Goal.** Split from TERR-20. Measure the two editor rows of the module spec's Performance budgets
(brush stroke apply, radius 50 m on a 513² hero tile, ≤ 8 ms; region re-cook after a stroke, one
cell, ≤ 1 s) with benchmarks that name them, and make undo keep only what a stroke touched, so
the undo history of hero tiles stays bounded.

**Evidence.** TERR-12's Built paragraph: "Undo keeps whole prior tiles ... about 1 MB for a 513²
one; at most 256 edits are kept", rectangle patches left to TERR-20, and TERR-20 left them and
the benches here. A 513² tile with eight layers is 1 MB of heights and 2 MB of weights, so 256
small strokes on one hero tile hold about 800 MB of undo for changes of a few thousand samples.
No benchmark names either editor row (`grep bench_ docs/.../terrain-foliage.md`).

**Read first.** Module spec: Performance budgets (editor rows), What to build 16. TERR-12, TERR-20,
TERR-23 and TERR-25 (their Built paragraphs). `euc_terrain_cook/src/edit.rs` (`TerrainDocument`,
`Undo`, `apply_as`, `undo`, the stroke), `erosion.rs` (an erode's changed tiles), `lib.rs`
(`SourceTile`). `euc_renderer/tests/bench_rebase.rs` (an ignored benchmark through
`euc_verify_harness::bench`).

**Change.** `euc_terrain_cook`: `src/edit.rs` (undo patches; `TerrainDocument::undo_bytes`),
`tests/edit.rs`, `tests/bench_editor.rs` (new); `euc_verify_harness` as a dev-dependency. Module
spec: the two rows name their benchmarks; `budgets-sync` if it asks.

**API.**

```rust
impl TerrainDocument {
    /// Bytes the undo history holds for source tiles: what its patches keep.
    pub fn undo_bytes(&self) -> usize;
}
```

**Steps.**
1. Undo of a stroke or an erosion keeps, per changed tile, the rectangle of samples whose height
   or any layer weight changed (and of quads whose hole flag changed), with the prior values in
   it, plus the prior layer list when the stroke added a layer; undo writes the rectangle back,
   bit for bit. A tile whose rectangle covers most of it keeps the whole tile, as before.
2. `bench_brush_stroke`: a raise stroke of radius 50 m, 32 dabs along 40 m, on a 513² hero tile in
   a 3 × 3 world, timed over `TerrainDocument::apply`, and the same stroke as paint.
3. `bench_region_recook`: one such stroke on a world with persistent foliage, then
   `TerrainDocument::recook` of the stale region (tiles and foliage lists). VT invalidation is
   the render side's and not in it.

**Tests.** `tests/edit.rs`: undo of strokes of every op, of an erosion and of a paint that adds a
layer gives the prior tiles bit for bit (the property test as before); a small stroke on a 513²
tile keeps under 2% of the tile's bytes; redo after undo gives the same tiles. The benchmarks are
ignored tests run by hand with `--release -- --ignored`.

**Settings.** None.

**Done when.** `cargo test -p euc_terrain_cook`; `cargo run -p xtask -- ci`.

**Review.** Undo is exact; the patch never misses a changed sample (the rectangle is computed from
the tiles before and after, not from the brush).

**Spec.** Performance budgets (editor rows); What to build 16.

**Built.** As the Steps above. Measured with `--release` on a 4-core container (not
reference hardware), on `forest::forest_hero_document` (new: the 3 × 3 forest with its centre a
513² hero tile, its road and foliage):
- `bench_brush_stroke` (a 32-dab raise, radius 50 m, along 40 m): median 18.5 ms, **over** the
  8 ms row and its 16 ms limit; `bench_brush_dab` (one dab): 1.4 ms; `bench_brush_paint`: 64 ms.
- `bench_region_recook`: 475 ms for the 9 tiles and 9 foliage lists one stroke on the hero tile
  makes stale, within the 1 s row.
- A small stroke of each op on the hero tile keeps under 2% of its 1.8 MB in the undo history (a
  first hole cut keeps nothing but that the tile had no holes); before, each kept the whole tile.

Provisional on: TERR-12, TERR-20, TERR-23, TERR-25 (review). Choices made here:
- **Patches from comparing the tiles, not from the brush.** The rectangle is every sample whose
  height bits or any layer weight differ, and the hole flags separately, so erosion, smoothing at
  tile edges and the cook's edge rules can never leave a changed value outside it. The compare
  costs a pass over each changed tile (part of the 1.4 ms a dab).
- **The whole tile when the shape changes** (a paint that adds a layer to the tile) or when the
  rectangle is over half the tile; a hole list made or emptied keeps the prior list whole (often
  empty). Undo stays exact by construction; the tests walk five strokes back and forward bit for
  bit.
- **What a stroke is.** The row says "brush stroke apply (radius 50 m)"; a stroke here is 32 dabs
  over 40 m, a typical drag, timed over `TerrainDocument::apply` (validation, dabs, the compare
  and the undo). The single-dab bench shows the per-sample cost an interactive brush pays per
  frame. The rows now name the benchmarks; `budgets-sync --write` added their two baseline rows
  (empty samples) to `verify/baselines/reference/euc_terrain.json`.
- **Re-cook without VT.** The virtual texture is not built; its invalidation is the render side's.

Still open:
- (Filed as TERR-37, batch43-ruling-a F1.) The stroke row is over budget. Each dab walks every sample of its square footprint in `f64`
  with a smoothstep; a paint dab renormalises every layer per sample. Faster kernels (one pass over
  a stroke's footprint, `f32` weights, skipping zero-weight samples) are a follow-up, unfiled.
- (Delegated, Decision Maker, 2026-12-08: the baseline rows approved as qa-lead; the reference run carried to VER-20, batch43-ruling-a A1.) Person check: the benchmarks on reference hardware, and their baseline rows (protected path,
  qa-lead).
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server did not connect, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-a.md` A1, #668 (`cfe4817b`) retro read on main; the two `euc_terrain.json` rows approved (qa-lead, delegated); reference benches carried to VER-20; TERR-37 filed; record `reviews/done-sweep/TERR-26.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### TERR-27 Editor: scatter rule preview

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TERR-12 | done |

**Goal.** Split from TERR-20. `foliage.rule_preview`: the instances a scatter rule would place in
a region, as data and debug lines, without changing the document, so a person or an agent can
tune a rule before applying it.

**Read first.** Module spec: Agent surface, What to build 19. TERR-08 (`FoliageScatter`, the rules
and the thinning), TERR-12 (`TerrainDocument`, the `terrain_*` tools, `debug.rs`).
`euc_terrain_cook/src/foliage.rs`, `edit.rs` (`foliage_scatter`), `agent_surface.rs`.

**Change.** `euc_terrain_cook`: `src/preview.rs` (new), `src/debug.rs` (the preview's lines),
`src/agent_surface.rs` (`terrain_foliage_preview`), `tests/preview.rs` (new). The tool catalogue
(`euc_engine_mcp_client/catalogue.json`) regenerated for the new tool.

**API.**

```rust
pub enum RuleChange { Add(ScatterRule), Replace { index: usize, rule: ScatterRule }, Remove { index: usize } }
pub enum PreviewChange { Kept, Added, Removed }
pub struct PreviewInstance { pub type_index: u16, pub position: WorldPos, pub scale: f32, pub change: PreviewChange }
pub struct RulePreview { pub cells: Vec<CellId>, pub instances: Vec<PreviewInstance>,
    pub by_type: BTreeMap<u16, (u32, u32)> }  // before, after
impl TerrainDocument {
    pub fn preview_rule(&self, ground: &Terrain, change: &RuleChange, min: [f64; 2], max: [f64; 2])
        -> Result<RulePreview, TerrainCookError>;
}
pub fn draw_rule_preview(preview: &RulePreview, origin: WorldPos, draw: &mut DebugDraw) -> usize;
```

**Steps.**
1. The leaf cells the rectangle touches (at most 16) are cooked twice from `ground`'s tiles: with
   the document's scatter, and with the scatter whose rules have the change. Instances inside the
   rectangle are compared: kept (in both), added (after only), removed (before only), in the
   cooks' order. The document is not changed; the preview is exactly what applying the change
   and cooking would give.
2. Debug lines: a cross a kept instance's scale wide, green added, red removed, grey kept.
3. `terrain_foliage_preview` (`world.read`): a session, a rectangle, and a change (`add`, or
   `replace` with an index, with a rule as JSON: type, density, seed, and optional slope,
   altitude, layer and spline curves and noise; or `remove` with an index). Returns the counts by
   type before and after and up to 4,096 instances; with `lines`, the debug lines too.

**Tests** (`tests/preview.rs`). A rule added previews exactly the instances a document with the
rule cooks in the rectangle; removing a rule previews its instances as removed; replacing a rule
with itself changes nothing; the document's history and stale sets are unchanged; a rectangle over
more than 16 cells is refused. The tool on a session: counts and instances as the API's.

**Settings.** None.

**Done when.** `cargo test -p euc_terrain_cook -p euc_engine_mcp_client`; `cargo run -p xtask -- ci`.

**Review.** The preview is the cook's own result, not an approximation.

**Spec.** Agent surface; What to build 19.

**Built.** As the Steps above, in `src/preview.rs`. On the 2 × 2 forest, over a 100 m
square across its four cells: a sparse new rule keeps 4,840 instances, adds 16 and removes 31
(other types lose room to it); tripling the first rule's density adds 45 and removes 235; removing
the second rule removes 8 and adds 38. Each side equals what a document with the change cooks,
type by type.

Provisional on: TERR-12 and TERR-08 (review). Choices made here:
- **Both sides are the cook's own lists**, from the caller's cooked ground, so a preview shows
  what thinning does to other rules too, which is what tuning a rule needs to see. An instance is
  kept when the same type, quantised offset, rotation, scale and flags are in both lists.
- **At most 16 leaf cells** a preview: each is cooked twice with the scatter's full reach.
- **A tool of its own, `terrain_foliage_preview`**, beside the other `terrain_foliage_*` tools
  (the spec's `foliage.rule_preview` predates the `terrain_*` namespace), `world.read` because it
  changes nothing. The rule is JSON in the tool's schema; no rule asset format is added.
- **Lines have no colour** (`DebugDraw`), so the shape tells changes apart. The spec's heatmap
  image is not built (TERR-24 captures debug images).
- The tool catalogue (`euc_engine_mcp_client/catalogue.json`) is regenerated for the new tool,
  outside the terrain crates.

Still open:
- (Delegated, Decision Maker, 2026-12-08: decided, the description and schema read clear, batch43-ruling-a A2.) Person check: the tool's description and rule schema, read as an agent would.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server did not connect, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-a.md` A2, #668 (`cfe4817b`) retro read on main; the tool's JSON input checked (security, delegated); its description and schema decided; record `reviews/done-sweep/TERR-27.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### TERR-13 v2: mesh-shader terrain path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | TERR-04, RHI-16 | todo |

**Scope.** Split from the v2 outline (`reviews/p5-xl-rendering-ruling.md`). CDLOD leaves drawn
by a task and mesh shader pair where `DeviceCaps` reports mesh shaders. The indirect draw stays
as the fallback and on WebGPU. Output matches the indirect path within the crack-free goldens
(TERR-15). Expand only when `terrain.draw` misses its row on reference hardware or GEOM-11 has
made the mesh-shader path a shared one. A test runs on lavapipe only if wgpu's mesh shaders run
correctly there. GPU-ranked VT requests are the renderer's, not this WP's.

**Spec.** Evolution path v2; Heightfield and LOD.

### TERR-40 v2: persistent foliage as geometry clusters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | TERR-18, GEOM-09 | todo |

**Scope.** Split from TERR-13. Trees and bushes drawn through geometry's cluster DAG,
traversal and masked clusters (alpha-free cluster geometry where the type has it), in place of
instanced meshes and impostors. Gate: `forest_dense` within its row, and the same instances drawn.
Expand when GEOM-09 is done.

**Spec.** Evolution path v2; Foliage and scatter.

### TERR-41 v2: snow and mud deformation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | TERR-38, TERR-10, WTHR-07 | todo |

**Scope.** Split from TERR-13. Wheels and feet press tracks into snow and mud, as deep as
`SurfaceWetness` allows. The tracks fill back in over time, and persist through TERR-38's cell
marks. The expansion must first bring two things for a ruling:
- how deformation squares with invariant 1 (the CPU `sample`, the collider and LOD 0 agree
  within 1 cm) and with tyres and footsteps;
- whether persistence changes a payload format (Human review required).

**Spec.** Evolution path v2; Terrain virtual texture (persistent marks).

### TERR-42 Foliage types keep their number

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | TERR-10 | review |

**Goal.** Adding, moving or taking out a foliage type cannot bring felled trees back. A type's place in the
table is an id its author writes, and a table whose ids and places differ is refused.

**Read first.** `reviews/saves-batch-ruling.md` D8 and its findings; `euc_terrain/src/foliage_type.rs`,
`foliage_removal.rs` (the module docs); `ground_cover.rs` (`GroundCoverRules::new`);
`euc_terrain_cook/src/foliage.rs` (`FoliageScatter::new`, `offer`), `terrain_command.rs` (`TypeFile`),
`cache.rs` (`encode_rules`); `euc_procgen_bake/src/terrain.rs` (`foliage_types`).

**Change.** The files above and `euc_terrain_cook/src/edit.rs` where it takes a table; every
`FoliageType::new` call (mechanical); `euc_terrain_cook/tests/foliage_removal.rs`, `tests/command.rs`;
`docs/guide/big-maps.md`; the terrain spec's Implementation status; `progress.md`.

**API.**

```rust
pub struct FoliageType {
    /// The type's number for the life of the world: its place in the table, which instances, edits
    /// and saves name it by. Never give a used number to another type.
    pub id: u16,
    // the rest as now
}
impl FoliageType {
    pub fn new(id: u16, name: &str, tier: FoliageTier, min_spacing_m: f32) -> FoliageType;
}

/// Sorts types written in any order into a table. Refuses two types with one id, and a gap.
pub fn foliage_table(types: Vec<FoliageType>) -> Result<Vec<FoliageType>, TerrainError>;
/// Whether every type is at the place its id says.
pub fn check_foliage_table(types: &[FoliageType]) -> Result<(), TerrainError>;
```

**Steps.**
1. Add `id` and the two functions. The gap's message says what to do: "a type taken out of the world keeps its
   entry, with no rule and no placement".
2. `FoliageScatter::new`, `GroundCoverRules::new` and the procgen bake call `check_foliage_table`. They never
   sort: a caller whose rules name places must see the error.
3. In the terrain file each type's `id` is required, with no default. A default of "its place" would let an
   inserted type renumber the rest, which is the fault. The command builds its table with `foliage_table`, so
   the file's order does not matter; rules and canopies go on naming types by name.
4. Leave `encode_rules`, `MTFL`, `.mted`, `FoliageKey`, `FoliageRemoved` and the hashes alone. In a table that
   passed the check, the id is the place, so no cook key or cooked byte changes.
5. Replace the "append-only" notes in `foliage_type.rs`, `foliage_removal.rs` and `big-maps.md` with the rule:
   give a new type the next number, in any order; keep the entry of a type taken out; never use a number again.
   The guide says plainly that the engine cannot see a number given to another type.

**Tests.**
- `a_type_added_before_a_felled_trees_type_leaves_it_felled` (`foliage_removal.rs`, over cooked ground and
  `cook_cell`, not a list by hand): cook types oak (0) and pine (1), fell every pine in a cell, and save its
  delta. Cook again from a table written as birch (2), oak (0), pine (1), birch having a rule of its own. Load
  the delta. At least 10 felled pines are in the new list, every one of them is removed, and no other instance
  is. **Control:** the same with the ids given by the written order (birch 0, oak 1, pine 2) and the rules to
  match: no felled pine stays felled. This shows that the test sees the fault.
- `a_table_out_of_place_is_refused` by the scatter, the ground-cover rules and the procgen bake.
- `foliage_table_sorts_and_refuses_repeats_and_gaps`, an empty table and 65,536 types included.
- `command.rs`: types written in another order give the same mask bytes; a missing `id`, a repeated one and a
  gap are errors that name the type.

**Goldens.** None changes. If a cooked golden or a cache key changes, an id was given wrongly in the change:
stop and find it.

**Done when.** The tests pass in `euc_terrain`, `euc_terrain_cook`, `euc_terrain_render` and
`euc_procgen_bake`; `cargo run -p xtask -- ci --affected --test-jobs 4` passes; the docs are updated.

**Review.** Code review. Save key: met by `reviews/saves-batch-ruling.md`. The key itself does not change.

**Not in scope.** A record of shipped tables that would catch a reused number. Types by name in the
`terrain_*` agent tools, which go on taking the number.

**Still open.** Another type near a tree can crowd it out or make room for it when the world is cooked again.
A felled tree that is not in the new list has nothing to remove, and a tree that was never there before stands.

**Spec.** Terrain-foliage persistent foliage and removals; Human review required.

**Built (2026-12-28).** As above, with these notes.
- `TerrainError::BadFoliageTable(String)` is new, since these messages name the types.
- A missing `id` in the terrain file is refused by the type's name, not by the line of the file.
- The control's 10 or more pines all stand again. In the gate every felled pine still in the list is removed,
  and nothing else.
- The command's test writes the types in another order and rebuilds nothing: no cook key changed. No golden
  changed.


### TERR-14 v3: voxel patches and micro-displacement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | TERR-13 | todo |

**Scope.** Sparse voxel or SDF patches for caves and craters, streamed micro-displacement, seasonal
foliage from time and weather.

**Spec.** Evolution path v3.

### TERR-15 Lit golden views of terrain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | MAT-10 | done |

**Goal.** Off the P3b → P4 gate; it serves the P4 → P5 gate's crack-free golden views. Filed by the
MAT-10 ruling (`reviews/done-sweep/batch8-ruling-b.md` B6). A lit test scene, and golden views of the CDLOD terrain across levels,
painted layers, and textured layers with normal and surface maps. They are committed to `goldens`
in a commit of their own, which qa-lead (delegable) approves. TERR-04's and TERR-05's golden checks
ask for the same scene, so their rulers can carry theirs here.

Still open:
- (Delegated, Decision Maker, 2026-12-08: met by the golden approval, batch41-ruling-a.md Q2.) Person check: MAT-10: golden views of textured terrain under lighting (goldens is a protected area), with TERR-04's and TERR-05's.
- (Delegated, Decision Maker, 2026-12-08: met by the golden approval, batch41-ruling-a.md Q2.) Person check: TERR-04: golden views of the CDLOD terrain across levels (goldens is a protected area).
- (Delegated, Decision Maker, 2026-12-08: met by the golden approval, batch41-ruling-a.md Q2.) Person check: TERR-05: golden views of painted terrain under lighting (goldens is a protected area); TERR-15's Goal already names painted layers.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (golden views).

**Built.** `euc_terrain_render/tests/lit.rs`: a lit test scene (materials, lighting
with a 100,000 lux sun and a sky light, the terrain feature, a grab of `scene.hdr` after
lighting) and three views, each checked on numbers and held by a golden PNG on a software
driver (FLIP mean ≤ 0.01, the environment's sky goldens' threshold; bless with
`EUC_TERRAIN_BLESS=1`):
- `lit_terrain_across_levels_of_detail` (`terrain_lod_lit.png`): 16 tiles of rolling hills
  seen from 45 m over the short ranges the CDLOD tests use, so the view crosses four levels;
  every pixel of the lower half is lit ground (a crack would show the black behind), and the
  quarter of on-screen ground points that face the sun most is more than 1.2 times as bright
  on average as the quarter that faces it least.
- `lit_painted_layers` (`terrain_painted_lit.png`): TERR-05's painted ground (red into blue
  along X, green from the second weight plane) under the sun; each colour dominates where
  painted, and red's red over green's green is their albedos' ratio within 15%.
- `lit_textured_layers` (`terrain_textured_lit.png`): a stone layer with colour, normal and
  surface maps over a band of sand, under a low sun from the east; the quarter whose normals
  lean east is more than 1.3 times as bright as the one leaning west.
Provisional on: nothing (MAT-10 is done). Choices made here:
- **Goldens beside the crate's tests** (`tests/goldens/`), as the environment's sky goldens
  are, and compared only on a software driver: a golden holds for one GPU class.
- **Tonemapped by the frame's mean**, so a change to the sun's or the sky's level does not
  churn the goldens while a change to how the ground is lit does.
- **The lighting is set directly** (`LightingHandle::set_light` and `set_sky`), not from the
  atmosphere, so the goldens move only with terrain, materials and lighting.
- `euc_lighting` and `euc_verify` are dev-dependencies only (no layer edge).

The goldens are in a commit of their own.

Still open:
- qa-lead approval (delegated, Decision Maker, 2026-12-08) of `terrain_lod_lit.png`, `terrain_painted_lit.png` and `terrain_textured_lit.png`: given, reviews/done-sweep/batch41-ruling-a.md Q2. Was: Person check (qa-lead, delegable): approve the three new goldens in
  `euc_terrain_render/tests/goldens/` (goldens is a protected area); this also carries
  TERR-04's and TERR-05's golden-view checks and MAT-10's.
- (Carried to VER-20, batch41-ruling-a.md P2.) Person check: a run on real GPU hardware (recorded on lavapipe).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-a.md` row 2; record `reviews/done-sweep/TERR-15.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`. Carried to VER-20: see its Person-check lines.

### TERR-16 TerrainFeature re-mirrors a replaced Terrain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | TERR-04 | done |

**Goal.** Off the P3b → P4 gate. Filed by the TERR-04 done ruling (`reviews/done-sweep/batch10-ruling-b.md` B2). `TerrainFeature::sync`
skips when `seen_revision == terrain.revision()`, and `revision` is a counter per `Terrain`
instance, so a replaced `Terrain` resource whose revision count happens to be equal is never
mirrored. Key on an instance id plus the revision.
- Also: a `pool_slots` above 65535, set before `register`, makes `place_window` index out of
  bounds; refuse it.

**Tests.** Replace the `Terrain` resource with another of equal revision: the feature mirrors the
new one.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (rendering).

**Built.** `Terrain::instance_id()` (`euc_terrain/src/terrain.rs`) and
`TerrainFeature::sync` keyed on `(instance_id, revision)` (`euc_terrain_render/src/feature.rs`).
Provisional on: nothing (TERR-04 is done). Choices made here:
- **The id comes from a process-wide counter**, taken by `Terrain::new` and by every clone
  (a private `Instance` newtype whose `Clone` takes a fresh number, so `Terrain` keeps
  `derive(Clone)`). A clone is another terrain: its edits move its own revision, so sharing the
  id would bring the bug back. Nothing simulated reads the id, so its process-dependence does
  not touch determinism; it is only compared for equality.
- **A different instance clears the pool** before mirroring. Tile revisions are counted per
  terrain, so a kept tile whose stamp happened to match would show the old terrain's heights.
- **`pool_slots` is held to 2..=`MAX_POOL_SLOTS`** (65535, the texture array's 16-bit layer
  count; now public) when the feature is made, not only at `register`. A sync before `register`
  that handed out slots the settled pool lacks (`terrain.tile_pool_slots` lowered in between)
  starts the mirror again (`settle_pool_slots`), so `place_window` never indexes past the slot
  table.

Tests: `a_replaced_terrain_of_equal_revision_is_mirrored_afresh` (two terrains of equal
revision sharing a cell and that cell's tile revision, then a clone),
`the_pool_never_has_more_slots_than_its_array_layers`, and
`every_terrain_and_clone_has_its_own_instance_id` in `euc_terrain`.

Still open:
- None.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-a.md` row 3; record `reviews/done-sweep/TERR-16.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`.

### TERR-17 MTRD decode refuses non-finite floats

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | TERR-07 | done |

**Goal.** Off the P3b → P4 gate. Filed by the TERR-07 done ruling (`reviews/done-sweep/batch10-ruling-b.md` B8). `RoadCellData::decode`
lets a NaN `radius_m`, `s_m` or point through its `<= 0.0` and `< 0.0` checks, and `s_end` may be
infinite. Refuse non-finite floats.

**Tests.** A road payload with each float set to NaN or infinity in turn is refused.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (roads).

**Built.** The decoder already refused them: `Reader::f32` in `euc_terrain/src/road.rs`
returns `PayloadDecode("a number is not finite")` for any non-finite value, and every float of
the payload is read through it, so the `<= 0.0` and `< 0.0` checks never see a NaN and `s_end`
cannot be infinite. The ruling read the range checks without that reader. What was missing is
the test the WP names: `decode_refuses_every_non_finite_float` walks the encoded test payload
(two lanes, five points, a junction of two arms: 29 floats), finds each float by the layout
`encode` documents (and checks the walk ends at the payload's length), writes NaN, −NaN, +∞ and
−∞ there in turn and expects `PayloadDecode`, and writes a finite change there and expects
success, so the refusal is the value's and not the offset's. Provisional on: nothing (TERR-07
is done). No code change.

Still open:
- None.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-a.md` row 4; record `reviews/done-sweep/TERR-17.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`. Built in #592 (`b8000f67`), with TERR-16.

### TERR-18 Persistent foliage drawn, and the `forest_dense` gate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-08, GEOM-15, GEOM-16, GEOM-22 | done |

**Goal.** The trees, bushes and rocks TERR-08 cooks are drawn. While a leaf cell is active,
each of its foliage types is one `InstanceBatch` in the GPU scene (GEOM-15: one instanced draw
per mesh and LOD however many trees there are), spawned when the cell's `MTFL` list arrives in
`FoliageInstances` and despawned when it leaves. A world binds each foliage type to its
geometry, material and impostor in one table. Past `foliage.impostor_distance_m` a type that has
an impostor is drawn as its impostor (GEOM-16), and each instance hands over at the same
distance on both sides, so no instance is drawn twice and none leaves a gap; a type's
`cull_distance_m` ends both. The gate is `forest_dense` (TERR-08's 4 km², 2.1M instances)
drawn from its worst view: tests on numbers that hold on any adapter, and a hardware bench of
the "Persistent foliage culling + draw, dense forest" budget row.

**Split.** The outline switched whole cells to impostors on the CPU (every instance of a cell
past the distance hidden with `min_distance`, the cell drawn as an `Impostors` group). That
leaves a gap: the trees of a cell whose nearest point is inside the distance and whose far side
is outside are drawn by neither. This WP switches each instance instead, with what is built: the
mesh side on the GPU through the batch's `InstanceCullData::max_distance` (the instance cull's
test from the bounds' centre), the impostor side with a matching distance range on the group,
tested per placement by the impostor feature's CPU cull from the same centre. GEOM-24 moves the
impostor side to the GPU with a cross-fade, and GEOM-23 culls the placements there; nothing
else is split out.

**Read first.** Terrain module spec: "Foliage and scatter" (persistent foliage), What to build
items 9 and 11, Integration points (the geometry row), Performance budgets (the persistent
foliage and visible instances rows), Task slicing step 9. Geometry module spec: the GEOM-15,
GEOM-16 and GEOM-22 implementation status paragraphs. `euc_geometry::instancing`
(`InstanceBatch`, `InstanceCulling`, `InstanceCullData::in_range`) and the cull's distance test
in `culling.rs`; `euc_geometry::impostor` (`Impostors`, `ImpostorFeature::build`'s CPU cull);
`euc_world_render` (WPART-27) for a client feature that places impostor groups from streamed
cells; `TerrainFeature::extract` (TERR-04) for a feature that mirrors a terrain resource;
`euc_terrain::FoliageInstances` and `FoliageInstance` (TERR-02); `FoliageType` and
`euc_terrain_cook::forest` (TERR-08); `tests/instancing.rs`, `tests/impostor.rs` and
`tests/bench.rs` of `euc_geometry` for how instance counts, draws and GPU timings are read.

**Change.**
- `euc_geometry`, `src/impostor.rs`: `ImpostorRange` and `Impostors::set_range` (a group's
  draw distance range, tested per placement in main perspective views; off in shadow views
  unless asked); `Impostors::scoped` (a handle on the same table whose group keys are its own,
  so foliage's keys never meet world partition's); counters `impostor.distance_culled`.
- `euc_terrain`, `src/foliage.rs`: `FoliageInstances::generation`, a number that changes
  whenever a cell's list is put in, so a mirror sees a replaced list.
- `euc_terrain_render`: `src/foliage.rs` (new: `FoliageDraw`, `FoliageTypeDraw`,
  `FoliageFeature`, `foliage_ranges`), `lib.rs` exports, a dependency on `euc_geometry`;
  `tests/foliage.rs` (new) with dev-dependencies on `euc_terrain_cook`, `euc_geometry_build`
  and `euc_geometry_format`.
- `engine/layers.ron`: the peer edge `("euc_terrain_render", "euc_geometry")` (protected).
- `terrain-foliage.settings.ron`: `foliage.impostor_distance_m` becomes live.
- `verify/baselines/reference/euc_terrain.json`: the `bench_forest_dense` baseline, from the
  budget row (`budgets-sync`).

**API.**

```rust
// euc_geometry::impostor
/// A group's draw distance range: the instance cull's test from the other side.
pub struct ImpostorRange {
    /// Drawn in a main perspective view from this distance on, metres from the bounds' centre.
    pub min_distance: f32,
    /// Not drawn from this distance on; 0 is no limit.
    pub max_distance: f32,
    /// Whether shadow views draw the group (they test no distance).
    pub shadows: bool,
}
impl ImpostorRange {
    pub const ALL: ImpostorRange;                       // 0, 0, true: what a group has unset
    pub fn in_range(&self, distance: f32) -> bool;      // the CPU test, as InstanceCullData's
}
impl Impostors {
    pub fn scoped(&self, scope: u32) -> Impostors;      // same table, keys of its own
    pub fn set_range(&self, key: u64, range: ImpostorRange) -> Result<(), String>;
    pub fn group_count(&self) -> usize;                 // this scope's groups
}

// euc_terrain
impl FoliageInstances { pub fn generation(&self, cell: CellId) -> Option<u64>; }

// euc_terrain_render
/// How one foliage type is drawn.
pub struct FoliageTypeDraw {
    pub geometry: GeometryId,
    pub material: MaterialId,
    pub impostor: Option<ImpostorId>,
    pub cull_distance_m: f32,        // from FoliageType; 0 is none
    pub cast_shadows: bool,          // from FoliageType::shadows != None
}
impl FoliageTypeDraw {
    pub fn new(ty: &FoliageType, geometry: GeometryId, material: MaterialId,
               impostor: Option<ImpostorId>) -> FoliageTypeDraw;
}
/// A world's foliage types as drawn, by type index. A type with no entry is not drawn.
pub struct FoliageDraw { pub types: Vec<Option<FoliageTypeDraw>> }
/// Where a type's mesh and impostor are drawn: the mesh in `[0, mesh_max)`, the impostor in
/// `[impostor.min_distance, impostor.max_distance)`, end to end.
pub fn foliage_ranges(draw: &FoliageTypeDraw, impostor_distance_m: f32)
    -> (InstanceCullData, Option<ImpostorRange>);
pub const FOLIAGE_IMPOSTOR_SCOPE: u32;
pub const IMPOSTOR_DISTANCE: &str = "foliage.impostor_distance_m";
pub struct FoliageCounters { /* cells, batches, instances, impostor groups and placements,
                                 groups skipped, spawn failures, cull writes */ }
pub struct FoliageFeature { .. }
impl FoliageFeature {
    pub const NAME: &'static str = "terrain.foliage";
    pub fn new(grid: GridDesc, draw: FoliageDraw, impostors: &Impostors,
               culling: InstanceCulling) -> FoliageFeature;
    pub fn counters(&self) -> FoliageCounters;
}
impl RenderFeature for FoliageFeature { /* extract, update_scene, prepare; no pass of its own */ }
```

**Steps.**
1. **Ranges.** For a type with an impostor and `D = foliage.impostor_distance_m` below its
   cull distance, the batch's cull data is `max_distance = D` and the impostor group's range is
   `[D, cull)`; with no impostor, or a cull distance at or inside `D`, the mesh is drawn to the
   cull distance and there is no impostor group. Both sides measure from the bounds' centre:
   the GPU scene's geometry sphere and the baked impostor's bounds are both the centre of the
   LOD-0 mesh's box, so an impostor baked from the type's LOD-0 mesh hands over at one
   distance. `InstanceCullData::in_range` and `ImpostorRange::in_range` are complementary.
2. **Impostor ranges and scopes** (`euc_geometry`). Groups are keyed by `(scope, key)`;
   `Impostors::new` is scope 0, so world partition's HLOD keys are unchanged. In a main
   perspective view, a ranged group's placement is drawn only where its sphere centre's
   distance from the camera is in range (counted as `impostor.distance_culled`); orthographic
   main views draw no ranged placement, as the instance cull tests no distance there and the
   mesh is drawn; shadow views draw a ranged group only with `shadows` (the mesh caster casts
   at every distance in shadow views today, GEOM-15).
3. **Mirror** (`extract`). The feature compares the world's `FoliageInstances` cells and
   their generations with its own and queues the lists that arrived or changed and the cells
   that left. A cell's world position is its centre on the ground at height 0
   (`RoadCellData::origin`), plus the instance's offset.
4. **Spawn** (`update_scene`). A queued cell's instances are grouped by type (the list is
   sorted by type, so each type is a run); each drawn type becomes one `InstanceBatch` with the
   type's geometry, material, `FLAG_CAST_SHADOW` when it casts, and its range's cull data in the
   shared `InstanceCulling`; each type with an impostor range becomes one group of placements
   (the instances' transforms) keyed `type << 54 | cell bits` in `FOLIAGE_IMPOSTOR_SCOPE`. A
   cell that left, or whose list changed, despawns its batches, drops its cull data and removes
   its groups first. A batch the scene refuses (full, or an unknown geometry) is counted and
   the type is skipped for that cell; nothing half-spawned stays.
5. **Groups no view needs** (`prepare`). Each impostor group keeps the box of its placements'
   centres. A group whose box is wholly inside the range's start for every main perspective
   view of the frame, or wholly past its end, is set to opacity 0, so the impostor feature's CPU
   cull skips its placements without testing them; any other group is at opacity 1.
6. **Setting.** `foliage.impostor_distance_m` (live) recomputes every type's ranges: the cull
   data of every batch and the range of every group.
7. **Gate.** `tests/foliage.rs` builds generated meshes for `forest_dense`'s five persistent
   types (three LODs of boxes and pyramids), bakes small impostors for the two trees and the
   rock, and streams cooked cells into `FoliageInstances` as the payload kind does.

**Tests.** As on main since GEOM-24 replaced the CPU impostor groups (restated by TERR-34,
batch41-ruling-a R3). `src/foliage.rs`: `the_cull_data_hands_over_at_the_impostor_distance`,
`a_type_without_an_impostor_is_drawn_to_its_cull_distance`. `euc_geometry/src/impostor.rs`:
`ranges_test_distance_like_the_instance_cull`, `scoped_groups_never_meet`.
`euc_geometry/tests/impostor.rs`: `a_ranged_group_draws_only_its_placements_in_range`,
`instances_switch_to_their_impostor_at_one_distance`, `a_far_instance_casts_its_impostors_shadow`.
`euc_terrain_render/tests/foliage.rs` (any adapter):
`each_cell_spawns_one_batch_a_type_and_despawns_when_it_leaves`,
`a_replaced_list_is_drawn_afresh`, `a_felled_tree_is_no_longer_drawn`,
`every_instance_is_drawn_once_as_mesh_or_impostor` (the instances the GPU cull keeps as meshes
plus those it hands to the impostors equal the CPU twin's count of instances in the frustum and
in range, and none is both), `the_impostor_distance_setting_moves_the_switch`,
`far_trees_cast_their_impostors_shadow`, `foliage_instances_are_compact` (TERR-34), and the
ignored `forest_dense_whole_world` (16 × 16 cells, at least 2M instances spawned, all compact,
and drawn; run in release by ci's "foliage forest_dense gate" since TERR-34) and
`bench_forest_dense` (GPU milliseconds of the cull, the G-buffer and the impostors on hardware;
nothing recorded on a software rasteriser).

**Settings.** `foliage.impostor_distance_m` gets `live: true`.

**Done when.** `cargo test -p euc_geometry -p euc_terrain -p euc_terrain_render`;
`cargo test --release -p euc_terrain_render --test foliage -- --ignored forest_dense_whole_world
--nocapture` spawns at least 2,000,000 instances; `cargo run -p xtask -- ci`.

**Review.** No instance is drawn twice or left out at the switch (the counting test). Nothing
costs CPU per instance per frame except the impostor feature's placement cull, which the
group skip bounds. No new crate or third-party dependency; one protected layer edge. The
shared crate `euc_terrain` gains no renderer type.

**Built (review).** As above. On lavapipe the 3 × 3 block from its corner, with the impostor
distance at 100 m, draws 1,400 instances as meshes and 510 as impostors, the GPU's counts equal
to the CPU twin's, none drawn as both and none in range left out; at 200 m and 4,000 m the switch
moves as the setting says. `forest_dense(16)` spawns 2,138,724 instances in 256 cells as 1,262
batches and 750 impostor groups (27,350 tree and rock placements; ferns and bushes have no
impostor in the test table) in 2.4 s of the first frame in release; lavapipe cannot then draw
it (see Still open).
Provisional on: TERR-08, GEOM-16 and GEOM-22 (done). Choices the specs leave open, made here
for a person to confirm:
- **Per-instance switch, not per cell.** The outline's per-cell switch leaves a gap in cells that
  straddle the distance; the batch's `max_distance` (GPU) and an `ImpostorRange` on the group
  (CPU, per placement, from the same bounds' centre) hand each instance over at one distance with
  no per-frame CPU work on the mesh side and no rewrite of the cull table. It needs an impostor
  baked from the type's LOD-0 mesh, so both centres are that mesh's box centre.
- **Shadows.** Shadow views test no distance (GEOM-15), so a casting type's mesh casts at every
  distance and its impostor groups cast nothing (`ImpostorRange::shadows` off); `ShadowMode::Near`
  casts as `All` until shadow views can test a distance.
- **Geometry additions** are small and generic: `ImpostorRange` and `Impostors::set_range`, and
  `Impostors::scoped` so foliage's group keys (`type << 54 | cell`, at most 1,024 drawn types)
  never meet world partition's HLOD keys in the one table an `ImpostorFeature` draws.
- **The mirror** compares cells and `FoliageInstances::generation` (new, a process-wide
  counter), so a replaced list (TERR-10's felled trees later) is respawned whole.
- **The feature adds no pass**: geometry's cull and impostor features draw what it places, so
  the budget's cost is theirs. `bench_forest_dense` sums the GPU time of `geometry.cull`,
  `geometry.cull_late`, `renderer.gbuffer`, `renderer.gbuffer_late` and `geometry.impostors` at
  2560 × 1440 from the middle of the world looking along its diagonal; the budget row now names
  it and its baseline is in `verify/baselines/reference/euc_terrain.json`.

Still open:
- Held (batch41-ruling-a.md row 5, Q4; moved by reviews/terr34-scope-ruling.md C7): the Done-when gate failed on main since REND-48 (#912) held the scene to one storage binding and foliage spawned in the 176-byte full layout (762,039 of 2,138,724 instances on lavapipe). TERR-34 spawns it compact; mark once GEOM-30 is done and the ci gate prints `drawn` on lavapipe. Released: GEOM-30 is done and main `d446d36a0`'s gate prints `drawn` (sweep7-ruling.md row 4).
- architect approval (delegated, Decision Maker, 2026-12-08) of the `layers.ron` peer edge `("euc_terrain_render", "euc_geometry")`: given, reviews/done-sweep/batch41-ruling-a.md Q3a. Person check: `engine/layers.ron` gains the peer edge `("euc_terrain_render", "euc_geometry")`
  (protected; both module specs name it).
- qa-lead approval (delegated, Decision Maker, 2026-12-08) of the `bench_forest_dense` row in `verify/baselines/reference/euc_terrain.json`: given, batch41-ruling-a.md Q3b; the reference run carries to VER-20 when TERR-18 is marked. Person check: run `bench_forest_dense` on reference hardware and confirm the budget row
  (≤ 1.5 ms, hard 2.5 ms) and its baseline; lavapipe records nothing. Since GEOM-30, ci's gate
  draws `forest_dense` on lavapipe, so this run is the timing evidence only
  (reviews/terr34-scope-ruling.md C11); carried to VER-20 at marking.
- Resolved by TERR-34 (compact static); drawing at scale is GEOM-30's.
- A change to the cull table rewrites every slot's 16 bytes (GEOM-15's `CullDataBuffer`): a
  cell streaming in costs a full rewrite of a 2M-slot table. (GEOM-24, review, replaced the CPU
  impostor groups with the per-instance GPU switch; the cross-fade is GEOM-25.)
- `foliage.instances_visible` (the budget's visible-instance metric) is the cull's
  `CullStats::visible`, read back by tests and tools; no counter of the feature's carries it.
- Not built: wind, interaction and removal (TERR-09, TERR-10), the asset processors that would
  bind a type's mesh and impostor from files, and handing far trees on to the cell HLOD.
- The `eucalyptus` MCP server does not connect in this container, so the board was not
  updated. cargo-deny and Miri are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-14): `reviews/done-sweep/sweep7-ruling.md` row 4: MARK WITH CARRY (VER-20: `bench_forest_dense` and the whole-world draw on reference hardware); built in #610 (`f24f128bb`), its tests restated by TERR-34; held by `reviews/done-sweep/batch41-ruling-a.md` row 5 (Q4) and `reviews/terr34-scope-ruling.md` C7, released by GEOM-30 (done in the same sweep). Done when: main `d446d36a0`'s full ci (`ci-logs/dm/main-d446d36a-full-ci.log`) passes every test of `euc_geometry`, `euc_terrain` and `euc_terrain_render`, the Tests paragraph's included, and its "foliage forest_dense gate" step runs `forest_dense_whole_world` in release on lavapipe: 2,138,724 instances in 256 cells, all compact, `drawn` with visible 1,818, draws 9 and impostors 2,491 and an empty validation log; under `EUC_RHI_WEB_PROFILE=1` it draws the same (`ci-logs/p4w/geom30-gate-web-24e4f821f.log`). The `layers.ron` peer edge and the `bench_forest_dense` baseline row were approved in batch41-ruling-a.md Q3. TERR-10, provisional on TERR-18, stays in review.

### TERR-28 Terrain saves under a content folder stay inside it

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | TERR-20, ADB-10 | done |

**Goal.** The first production caller that saves terrain source tiles under a game's content
folder (the studio, or an MCP tool) cannot be led out of it. Filed by the ADB-10 review of #751
(`reviews/p4m-b11a-pr751-review.md` N3). Today `TerrainDocument::save` and `write_source_dir`
are called only from tests, and `write_source_dir` trusts the `dir` it is given as a root: it
checks each cell's files against `dir`, not `dir` against the content folder.
- The save takes the content root (or is called through a function that does) and checks `dir`
  with `euc_asset_db::content_write_target` before it writes, so a `dir` whose parent is a link
  out of the content folder, or that leads out through `..`, is refused with nothing written.
- This WP's acceptance goes with whichever WP first adds a production terrain save; if that WP
  is planned first, its acceptance carries these points and this one is closed into it.

**Tests.** `a_terrain_save_through_a_linked_parent_is_refused` (unix): a `dir` whose parent
folder links out of the content root is refused and nothing appears outside;
`a_terrain_save_through_dot_dot_is_refused` on every platform.

**Built.** No production terrain save exists yet, so this WP adds the content form now
and the first one calls it. `TerrainDocument::save_in_content(content_root, dir)` and
`write_source_dir_in_content(content_root, dir, sources, meta)` check `dir` with
`euc_asset_db::content_write_target(content_root, dir)` before anything is written: the nearest
folder of `dir` that exists must resolve inside the content folder, every part of `dir` below it
must be a plain name (no `..`), and `dir` must not itself be a link. Then they write as `save` and
`write_source_dir` do, which keep checking each cell's files against `dir`. `save` and
`write_source_dir` still trust `dir` as a root; their docs name the content form.
- `tests/source_files.rs` `a_terrain_save_through_a_linked_parent_is_refused` (unix): a `dir`
  under a parent that links out of the content folder, through the document and the free
  function, and a `dir` that is itself a link out, are refused with `SourceFile` errors and
  nothing appears outside; a plain folder under the content folder saves and opens to the same
  tiles.
- `a_terrain_save_through_dot_dot_is_refused`: four folders that lead out (`content/..`,
  through an existing and a missing folder, and one beside the content folder) are refused, and
  no folder is made on the way.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (source tiles on disk);
[asset-database.md](../../modules/assets/asset-database.md) (content writes, ADB-10).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row TERR-28; record `reviews/done-sweep/TERR-28.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### TERR-29 Terrain payloads stage in the cell arena

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-30 | done |

**Goal.** Filed by WPART-30, which let a payload kind stage a cell's data in that cell's arena
(`CellStaging`, `CellPayloadKind::on_loaded_staged`) and left terrain's kinds on the heap. Terrain
is the bulk of a streamed cell's CPU memory (a 129 tile holds about 200 KB of heights, normals,
weights and quad data; a 513 hero tile about 3.7 MB), and the memory spec names terrain tiles as
one of the things cell arenas are for. Here the `terrain`, `terrain_hlod` and `foliage` kinds put
the bulk arrays of what they decode into the cell's arena, and keep them there for the cell's
life: the world's `Terrain` and `FoliageInstances` read the arena copy, so there is one copy, not
a staged one and a resident one. The cell's resident terrain shows in its `CellMemory` row and is
charged to `MemTag::World`, it goes back in the arena's one release, a store the arena or the
tag's budget refuses fails the cell cleanly (nothing of it in `Terrain`), and world partition's
pressure response (WPART-30) sheds terrain with the cells. The same payloads give the same tiles
and samples, bit for bit, wherever the arrays live.

**Read first.** Terrain module spec, Implementation status (streaming), Integration points
(world-partition, memory) and Performance budgets; memory's spec, Cell arenas; world
partition's spec, Threading and memory, and the Built paragraphs of WPART-30, WPART-22 and
MEM-06/MEM-13. `euc_memory/src/cells.rs` (`CellArena`, `ArenaSlice`, `store_slice`, `slice`);
`euc_world/src/activate.rs` (`CellStaging`, the staged methods, where `Activation` opens and
releases a cell's arena); `euc_terrain/src/payload.rs`, `tile.rs` and `foliage.rs`
(`FoliageInstances`); `euc_world/tests/pressure_memory.rs`.

**Change.**
- `euc_memory` (`cells.rs`): a resident reader cannot borrow the arena, which `Activation` owns
  and lends only during a callback, and `CellArena` is not `Sync`, so a world resource cannot
  hold it. `CellArena::view(at)` gives an `ArenaView<T>`: a read-only, `Send + Sync`, cloneable
  view of a stored slice that keeps the arena's mapping alive while it lives. The arena keeps
  its mapping behind a reference count; dropping the arena (the one release) drops its count,
  and the pages and their charge go when the last view goes. Nothing else about the arena
  changes: allocation still takes no lock, and an arena with no views is freed at release as
  before.
- `euc_world` (`activate.rs`): `StagedSlice<T>`, values a kind staged: in the cell's arena (an
  `ArenaView`) or on the heap (a later data layer, or no arena). `CellStaging::stage(values)`
  moves a decoded `Vec` into the arena and gives the view, or keeps it on the heap with no arena;
  a refused store is `WorldError::Budget`, as `store`'s is. Shared so navigation's kind (NAV-18)
  stages the same way.
- `euc_terrain`: `HeightfieldTile`'s five arrays are `StagedSlice`s. `TerrainTileKind` and
  `FoliageKind` implement `on_loaded_staged`: decode as before, then stage the arrays, so the
  staged map holds the arena-backed tile until `on_activate`, which moves it into `Terrain`
  unchanged. `FoliageInstances` keeps each cell's list as a `StagedSlice`; `insert` and `remove`
  keep their signatures. The tile's accessors and every reader are unchanged (they read slices).
  `HeightfieldTile::in_cell_arena` and `FoliageInstances::in_cell_arena` say where the data is.

**API.**

```rust
// euc_memory
pub struct ArenaView<T> { /* .. */ }   // Deref<Target = [T]>, Clone, Send + Sync for T: Sync
impl CellArena { pub fn view<T: Copy + Send + Sync>(&self, at: ArenaSlice<T>) -> Option<ArenaView<T>>; }
// euc_world
pub struct StagedSlice<T> { /* heap or ArenaView */ } // Deref<Target = [T]>, Clone, PartialEq, From<Vec<T>>
impl<T: Copy> StagedSlice<T> { pub fn in_arena(&self) -> bool; pub fn into_vec(self) -> Vec<T>; }
impl CellStaging<'_> {
    pub fn stage<T: Copy + Send + Sync>(&self, values: Vec<T>) -> Result<StagedSlice<T>, WorldError>;
}
// euc_terrain
impl HeightfieldTile { pub fn in_cell_arena(&self) -> bool; }
impl FoliageInstances { pub fn in_cell_arena(&self, cell: CellId) -> bool;
    pub fn insert_staged(&mut self, cell: CellId, instances: StagedSlice<FoliageInstance>)
        -> Option<StagedSlice<FoliageInstance>>; }
```

**Steps.**
1. `ArenaView` and `CellArena::view`, with tests (a view outlives its arena and reads the same
   values; the tag's charge stays until the last view drops; a handle from another arena gives
   no view); the `unsafe` blocks run under Miri.
2. `StagedSlice` and `CellStaging::stage`.
3. The tile's arrays and the foliage lists as `StagedSlice`s; the kinds' `on_loaded_staged`.
4. The streaming test, the module spec's Implementation status, `progress.md`.

**Tests.** `euc_memory`: the view tests above. `euc_world` (`tests/staging.rs`): `stage` puts the
values in the cell's arena and its row grows by them; a later layer's `stage` keeps them on the
heap. `euc_terrain_cook` (`tests/arena_memory.rs`, its own binary, since budgets are
process-wide): cooked tiles, a far tile and foliage streamed through `WorldPartition` are resident
in their cells' arenas, sample to the same bits as the heap-decoded tiles, and the world tag's
charge equals the arenas' committed bytes; the cells' rows hold at least the tiles' bytes; when the
cells unload the charge goes back to zero; a World budget the first store passes over fails the
cell with a budget error and leaves no tile or foliage behind; with a World budget the cells reach,
the partition sheds the margin cells and their tiles leave `Terrain` while the charge falls; two
runs give the same tiles and the same samples.

**Settings.** None: the arena's reserve and commit step are memory's
(`mem.cell_arena_reserve_mb`, `mem.cell_arena_commit_kb`), read by world partition.

**Done when.** `cargo test -p euc_memory -p euc_world -p euc_terrain -p euc_terrain_cook`,
`cargo miri test -p euc_memory cells` where Miri is installed, and `cargo run -p xtask -- ci`
pass.

**Review.** One copy of each array, in the arena, for the cell's life; no reader changed; a
refused store leaves nothing of the cell in `Terrain` or `FoliageInstances`; the view's `unsafe`
is sound (a view never reads past what was stored, never sees a write, and the mapping outlives
it); an arena with no views frees at release exactly as before; `euc_memory` is a protected area.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (Integration points, Performance budgets);
[memory.md](../../modules/core/memory.md) (Cell arenas);
[world-partition.md](../../modules/world/world-partition.md) (Threading and memory).

**Built (review).** As above. Provisional on: WPART-30 (review; the staged methods and
`CellStaging`), and through it WPART-22, MEM-06 and MEM-13 (done). Choices made here:
- **The arena copy is the only copy, for the cell's life.** WPART-30 lent the arena only during
  a callback, so a kind could stage there but `Terrain` (a world resource) could not read it,
  and copying the arrays out at activation would have left a dead copy in the bump arena until
  unload: twice the resident memory of the largest per-cell data. So the arena's pages are
  shared: `CellArena::view` gives an `ArenaView` that keeps the mapping, and the tag's charge,
  alive while it lives. The tile and the foliage list hold views; nothing is copied after load.
- **A view, not a new arena per tile.** Memory's spec names terrain tiles as a set of cell arenas
  of their own; a set per subsystem would mean one more address reservation per cell and the
  tile's charge in a row world partition does not report. The cell's own arena is reported,
  released in the same call, and shed under pressure already.
- **Reference counted, not borrowed.** A borrow cannot reach a world resource; a raw pointer
  would make every reader `unsafe`. The arena keeps its range behind an `Arc` its views share,
  `SharedRange` is `Sync` only because views never call into the range, and `CellArena` stays
  `!Sync` (`PhantomData<Cell<()>>`), so allocation is still lock-free and single-threaded. An
  arena with no views frees at release exactly as before; one with views frees when the last
  goes, and its charge stays honest meanwhile. Terrain lets go of its views in `on_deactivate`,
  before the release, so in streaming the release still frees the cell.
- **`StagedSlice` in `euc_world`, beside `CellStaging`.** Heap or arena behind `Deref<[T]>`, so
  `HeightfieldTile`'s accessors, `Terrain::sample`, the render mirror and the nav export are
  unchanged; navigation (NAV-18) stages the same way. Equality is by values, so a tile from the
  arena equals the same tile decoded on the heap.
- **Decode, then stage.** The decoders still build `Vec`s, then `stage` copies them into the
  arena and the `Vec` is dropped: a transient heap peak of one tile during load, as before.
  Decoding straight into the arena would need the readers' formats to change; not worth it for a
  load-time copy of about 200 KB.
- **Under `MemTag::World`.** The cell arena's tag, as WPART-22 set it, so world partition's budget
  and pressure cover terrain. The terrain spec's Integration points still list a
  `MemTag::Terrain`; a cell arena has one tag, so that split would be a set of terrain's own.
- **Layers switched on later stay on the heap**, the WPART-22 rule; `on_loaded` (the kind called
  outside a partition, as the activation bench does) goes through `CellStaging::heap`.
- No settings: the arena's are memory's, read by world partition.

Tests: `euc_memory` `cells.rs` (`a_view_outlives_its_arena_and_keeps_the_charge_until_it_goes`,
`a_view_reads_on_another_thread_while_the_arena_fills`; both run under Miri with the rest of the
cell tests); `euc_world` `tests/staging.rs`
(`staged_values_live_in_the_arena_and_outlive_the_callback`); `euc_terrain_cook`
`tests/arena_memory.rs`, its own binary (tiles, far tiles and foliage streamed through
`WorldPartition` are in their cells' arenas, equal to the heap-decoded payloads, rows hold the
tiles, the world tag's charge equals the arenas' committed bytes and is all back when the cells
unload; two runs give the same samples and timeline and the heap tiles give the same samples;
a World budget below one tile fails the cell with a staging error and leaves nothing; with a
World budget the cells reach, the margin cells and a far cell are shed, their terrain leaves
`Terrain` and `FoliageInstances`, and the charge and level fall).

Still open:
- Architect approval of `euc_memory` (`src/cells.rs`, `src/lib.rs`) for `9f416518`: given (delegated, Decision Maker, 2026-11-29), reviews/done-sweep/retro-TERR-29.md
- Person check (delegated, Decision Maker, 2026-11-29): met, the architect approval above. `euc_memory` is a protected area: review `ArenaView`, `SharedRange` and its `unsafe impl Sync`, the view's `Send`/`Sync` impls, `Deref` and `CellArena::view` (`cells.rs`), and that `CellArenas::release` may now leave pages a view reads mapped and charged until the view drops.
- Person check (delegated, Decision Maker, 2026-11-29): met, reviews/done-sweep/batch33-ruling.md P10. WPART-30, WPART-22, MEM-06 and MEM-13 (done): carried; this WP is provisional on them.
- Person check (delegated, Decision Maker, 2026-11-29): decided, `MemTag::World` as built, reviews/done-sweep/batch33-ruling.md P10; the unmeasurable budget row is filed as TERR-33 (F1). Terrain is charged to `MemTag::World` with its cells, not to the `MemTag::Terrain` the terrain spec's Integration points list; confirm, or file a terrain tag (a set of terrain's own arenas).
- Navigation's kind: NAV-18, done.
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The eucalyptus MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 13, with `reviews/done-sweep/retro-TERR-29.md` (approve); `euc_memory` approved (Q3), with Miri covering `cells::tests` in the ci (b15a L19634 to L19646); its checks met and decided (P10); filing: TERR-33 (F1); record `reviews/done-sweep/TERR-29.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### TERR-30 The MTED reader reserves no more than its input holds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | TERR-12 | done |

**Goal.** Filed by the batch 25 ruling (`reviews/done-sweep/batch25-ruling.md`, TERR-12 HOLD and P1; `reviews/done-sweep/retro-633.md` S1).
`decode_edits` calls `r.count(1)?` and then `Vec::with_capacity(count)`, so a log that claims one edit
per remaining byte passes the bound, and a 1 MB log claiming 1M edits reserves about 100 MB before
its first tag fails. Bound the count by the smallest encoded edit, or grow the vector as edits
decode. No byte the writer emits changes. TERR-12 is marked after this is fixed or filed (this WP).

Saves, mods, cooked files and downloads are untrusted input, so the same pattern is swept for
across the engine: a decoder that turns a count read from its input into a reservation before
checking it against the bytes left. Each reader found in a crate this WP may edit is fixed the
same way, and a `check-deps` check keeps the pattern out.

**Read first.** Module spec, Data formats (brush stroke log) and Implementation status (editing);
TERR-12's Built paragraph; `euc_terrain_cook/src/edit_log.rs` (`decode_edits`, `Reader::count`).
For the sweep: `euc_asset_format/src/wire.rs` (`Reader::len`, `Wire::MIN`),
`euc_procgen/src/ddc.rs` (`decode`), `euc_tilemap_cook/src/tiled.rs` (`tile_set`),
`euc_input/src/frame_record.rs` (`InputFrameRecording::decode`) and `xtask/src/scratch_guard.rs`
(the shape of a `check-deps` source check).

**Change.**
- `euc_terrain_cook` (`edit_log.rs`): the edit count is checked at 5 bytes an edit (a remove-spline
  tag and id, or a place-foliage tag and an empty count), and every vector the reader makes for a
  count goes through `Reader::vec`, which reserves no more `T`s than the bytes left would hold as
  `T`s. A vector that needs more grows as its items decode.
- `euc_asset_format` (`wire.rs`): `Reader::capacity::<T>(n)`, the same cap, used by the generic
  `Vec<T>` decoder. `Wire::MIN` defaults to 1, so a struct's vector (a `MeshIr` is about 288 bytes)
  could reserve about 290 times its input; the scene IR from the FBX worker, the cooked `MSCN`
  scene's nodes and the `MSH2` mesh's submeshes read through it.
- `euc_procgen` (`ddc.rs`): a proc DDC entry's stated raw length (capped at 16 GiB) is refused when
  the entry cannot hold a 5-byte head for each of its 64 KiB blocks, and the raw bytes grow a block
  at a time as blocks decode instead of all at once.
- `euc_tilemap_cook` (`tiled.rs`): a Tiled tile set's `tilecount` sized the flag table
  (`vec![0; last + 1]` up to the largest flagged id below the count) before `TileSet::validate`
  held it to a `TileId`; the count is now refused first, as the LDtk importer does.
- `euc_input` (`frame_record.rs`): a recording's frame count is bounded at a frame per bit, but a
  frame is about 88 bytes in memory, so the reservation is capped at the stream's bytes over a
  frame's size.
- `xtask` (`reserve_guard.rs`, run by `check-deps`): refuses `with_capacity(n)`, `reserve(n)`,
  `reserve_exact(n)`, `resize(n, ..)` or `vec![..; n]` within 12 lines of a `let` that binds `n` to
  a 32- or 64-bit read (`.u32()?`, `.u64()?`, `from_le_bytes(..)` and the like), with no line
  between that compares `n` or calls `min(`, and a read passed straight in. 8- and 16-bit counts
  are left out: their type caps them at 65,535. It skips `tests/` and `benches/`, has an empty
  allow-list (each entry must still match), and reads the tree in under a second.

No writer output changes and no golden moves: every reader accepts exactly what it accepted before,
except the inflated counts above, which no writer emits.

**Tests.** `euc_terrain_cook` (`tests/edit_log_reserve.rs`, under `euc_memory`'s
`CountingAllocator`): a 1 MB log claiming one edit per byte is refused with no allocation above
twice its length (before the fix the reader reserved 109 MB); a count that fits at 5 bytes an edit
but whose first tag is unknown, and a stroke claiming a sample per 20 bytes over garbage, likewise;
4,096 remove-spline edits (the smallest) still round-trip. Every existing `MTED` round trip and
golden passes unchanged. `euc_asset_format`: a length claiming one 256-byte value per byte left
reserves no more than the bytes left, and the values still decode. `euc_procgen`: a 16 GiB stated
length over 64 bytes is refused as "more blocks than the entry holds". `euc_tilemap_cook`
(`tests/robustness.rs`): a `.tmj` with `tilecount` 4294967295 and a flagged tile at id 4000000000
is refused. `euc_input`: a recording whose frame count is patched to a frame per bit of its stream
is refused. `xtask`: the check finds the unchecked shapes, passes checked and capped ones, does not
follow a count past its window or into a comment, and passes on the engine.

**Done when.** `cargo test -p euc_terrain_cook -p euc_asset_format -p euc_procgen
-p euc_tilemap_cook -p euc_input -p euc_asset_pipeline`, `cargo test -p xtask reserve_guard` and
`cargo run -p xtask -- check-deps` pass, and `xtask ci` passes.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (Data formats).

**Built.** As above. Provisional on: nothing (TERR-12 is done).

The sweep read every allocation sized by a decoded count in the engine's decoders (about 110
sites). Nearly all were already bounded: by the bytes left at an item size close to the item's
size in memory, by an exact length or by a small cap. The five above were not. Choices:
- **The cap is "no more than the input holds", not only a tighter count.** A count check at the
  smallest encoding still lets a reader reserve its items' memory size over their encoded size
  (about 20 times for `TerrainEdit`); capping the reservation at the bytes left over `size_of::<T>()`
  bounds it by the input whatever the encoding, and costs at most a few vector growths on a real
  log.
- **No shared helper across crates.** The readers do not share a reader type, and a helper in a
  core crate would add a dependency edge to each decoder crate for one line; the two reader types
  that serve many vectors (`MTED`'s and `euc_asset_format`'s `Wire`) each got one method.
- **The guard is textual and narrow.** It catches the pattern as it is usually written (a count
  read into a `let` and reserved a few lines later) and does not follow a count through a struct
  field or a helper; on today's tree it finds nothing, so it guards against the pattern coming
  back rather than proving its absence.

Still open:
- Left as small multiples (2 to 6 times the input, each bounded by the bytes left): `MSPR` clips,
  events and runs (`euc_asset_format/src/sprite_sheet.rs`:299, 508, 573), animation tracks
  (`euc_asset_pipeline/src/anim.rs`:368), the asset registry's type names
  (`euc_asset_db/src/registry.rs`:312), quest snapshots (`euc_narrative/src/quest/saving.rs`:517) and
  population polygons (`euc_population/src/payload.rs`:121).
- `euc_io`'s package reads (`package.rs`:1014, 1044, 1381) allocate a level's stated size before
  its blocks decode: up to 64 KiB per 25-byte table entry. That is a decompression ratio, not a
  count, and parallel decoding needs the whole buffer; whether a package level needs a size budget
  beyond `MAX_BLOCK` is io-streaming's call.
- Crates another agent owns (networking, online, packaging, kernel, ECS, physics, MCP, web): the
  sweep found no unbounded or loose reservation there (transport's packet log and token, replication's
  replay container and wire, netcode's capture, packaging's ELF and symbol readers, telemetry's
  crash and batch readers, MCP's HTTP bodies and physics snapshots all check first).

Person check:
- Person check (delegated, Decision Maker, 2026-12-08): decided, reviews/done-sweep/batch43-ruling-b.md P4. `xtask/src/reserve_guard.rs` is a new `check-deps` check; confirm it belongs there and that
  leaving out 8- and 16-bit counts is the right line.
- (Delegated, Decision Maker, 2026-12-08: confirmed by the retro read, batch43-ruling-b.md row 2.) No layer edge, crate or dependency was added.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-b.md` row 2; record `reviews/done-sweep/TERR-30.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d and 1ba55f37, docs-only since) and `ci-logs/sweep2/extra-b43.log` L12 for `reserve_guard`. Every dependency is `done`.

### TERR-31 Source tiles detect a torn save

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TERR-20 | done |

**Goal.** Filed by the batch 25 ruling (`reviews/done-sweep/batch25-ruling.md`, TERR-20 HOLD and P3; `reviews/done-sweep/retro-645.md` S1).
A save renames a cell's four files one at a time (heights, weights, holes, then meta), so a crash
after the heights leaves new heights beside old weights under a meta that still agrees, and the
mixed tile opens without error. Put each other file's BLAKE3 in `meta.ron` (`blake3` is already a
dependency), keep writing the meta last, and have the reader refuse a cell whose files do not match
their meta. Do it while no project holds tiles; the format is version 1.

**Read first.** TERR-20 above (its Built paragraph: the four files, the write through a temporary
file and a rename, meta last). Module spec: "Data formats and schemas" (source tiles) and the
Human review rule on format changes. `euc_terrain_cook`'s `src/source_files.rs`
(`encode_source_tile`, `decode_source_tile`, `read_source_cell`, `write_source_dir`) and
`TerrainCookError` (`src/lib.rs`); `src/cache.rs` reads cells through `read_source_cell` too.

**Change.**
- `euc_terrain_cook`: `src/source_files.rs` (the meta's three hash fields, written by the encoder
  and checked first by the decoder), `src/lib.rs` (`TerrainCookError::TornSource`),
  `tests/source_files.rs` (the torn-save tests; the damaged-file tests re-stamp the meta so they
  still reach the check they test).
- The module spec's Data formats and Implementation status; `progress.md`.

**API.**

```rust
// euc_terrain_cook
pub enum TerrainCookError {
    // ...
    /// A cell's files do not match the hashes its `meta.ron` holds: a save that stopped part
    /// way (TERR-31). `files` are the mismatched ones in write order; `path` is the meta.
    TornSource { cell: CellId, path: String, files: Vec<&'static str> },
}
```

`meta.ron` gains `height_blake3`, `weights_blake3` (64 lowercase hex digits each) and
`holes_blake3` (`None` when the cell has no `holes.bits`). `SOURCE_FILE_VERSION` stays 1.

**Steps.**
1. The encoder hashes the three binary files as written and puts the hashes in the meta, after
   the existing fields; the meta stays a function of the tile alone.
2. The decoder parses the meta, then compares every file's hash with it before decoding
   anything, and refuses with `TornSource` naming each file that differs (a `holes.bits` that is
   present when the meta says none, or missing when it names one, differs too).
3. `read_source_cell` names the folder's cell and the meta's path in the error. The save keeps
   writing the meta last, so a save that stops before the meta leaves the old hashes.

**Tests.** `euc_terrain_cook/tests/source_files.rs`: two saves of different tiles to one cell,
then the first save's state with the second save's heights only, heights and weights, heights,
weights and holes (and a holes file removed with the old meta kept): each read is refused with
`TornSource` naming the cell and exactly the swapped files; a clean save opens and re-encodes to
the same bytes; a meta whose hash is wrong (or malformed, or missing) is refused; the same tile
gives the same meta bytes twice; every TERR-20 damaged-file check still reaches its own refusal.

**Settings.** None.

**Done when.** `cargo test -p euc_terrain_cook` and `cargo run -p xtask -- ci` pass.

**Review.** No torn save opens: a save that stops after any rename before the meta's is refused,
never panics, and names the cell and files. The format is still version 1, changed in place
while no project holds tiles (the ruling's instruction); the hashes are crash detection, not
tamper protection.

**Built.** As above. Provisional on: nothing; TERR-20 is `done`. Choices made here:
- **Version 1 changed in place, not bumped.** The ruling filed this "while no project holds
  tiles; the format is version 1", and no reader of the old meta exists to keep, so a bump would
  only add a second version every reader must refuse. The three hash fields are required: a
  meta without them is refused as not this format.
- **Hashes checked before anything is decoded.** A torn cell is reported as torn (a typed
  `TerrainCookError::TornSource`) rather than as whatever structural check the mixed files
  happen to trip (new weights with other layer ids would otherwise read as "the layers do not
  match"), and no zstd frame of a file the meta does not vouch for is decoded. The TERR-20
  damaged-file tests re-stamp the meta's hashes so they still reach the checks they test.
- **The error lists every mismatched file**, in write order, with the folder's cell and the
  meta's path, so a recovery tool knows which files are from the newer save. It is a new
  variant, not a `SourceFile` reason string, so callers can match on it.
- **`holes_blake3: None` means "no holes file"**, so a holes file removed (or added) by a save
  that stopped before its meta is torn too.
- **The hash covers the file bytes as written**, BLAKE3 as 64 lowercase hex digits like the
  stroke hash; the meta stays a function of the tile alone (a test holds the bytes and the
  fields). It catches a crash, not a forger.
- The save's order did not change (heights, weights, holes, meta last); its doc comment now
  says why the meta must stay last. `src/cache.rs` reads cells through the same
  `read_source_cell`, so the cached cook refuses a torn cell too.

Still open:
- Recovery is the caller's: nothing opens a torn cell anyway, and no tool yet offers "restore
  from version control" or "keep the newer files" (the studio's and TERR-28's to offer).
- Durability on power loss (an fsync of each file and the folder before the meta's rename) is
  not added: `euc_asset_db::write_atomic` decides that for every content file. A power loss that
  reorders writes is still refused as torn, never opened mixed.
- Person check (delegated, Decision Maker, 2026-12-08): approved, reviews/done-sweep/batch43-ruling-b.md Q1b. Person check: the meta's three new fields are a change to a format under the module spec's
  Human review rule (version 1, changed in place as the ruling asked).
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server does not connect in this container, so the board was not updated.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (Data formats).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-b.md` row 3; record `reviews/done-sweep/TERR-31.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d and 1ba55f37, docs-only since). Every dependency is `done`.

### TERR-32 Overlapping road junctions are merged

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-07, NAV-19, PROC-11 | done |

**Goal.** Filed from NAV-19's Still open (#822). In PROC-11's reference world `pg_valley_1km`
the three highways end at one town, and two of them cross 32 m before it; `find_junctions`
made a junction at the crossing and another at the town, each 36.5 m across, so the second lay
inside the first. The arms of the inner junction on the two crossing roads fell inside the outer
one's span and got no lanes, so road 1, which starts at the town, joined nothing unless U-turns
were on. Junctions whose discs overlap become one junction, with the union of their arms, a
centre and radius set by a fixed rule, and a stable place in the list; every consumer of
junctions (road meshes and pads, road data, navigation's lane cook) cooks the merged junction,
and the lane cook's crossing check still passes on it.

**Read first.** TERR-07 above (step 4, `find_junctions`; its Built paragraph on junctions:
generated, not templates; ids are list indices). Module spec: What to build items 6 and 7,
"Splines", Risks (junction complexity). NAV-06 and NAV-19 in navigation's build spec: the
junction cook (`turn`, the straight, left, right and U-turn rules), `crossing_connectors`, and
NAV-19's Still open. PROC-09 (highways end on their anchors) and PROC-24 (one height per town),
and PROC-11 (`euc_procgen_bake/src/reference.rs`, `tests/reference.rs` and the golden
`engine/content/world/reference/pg_valley_1km.golden.ron`). Code: `euc_terrain_cook`'s
`src/junctions.rs` and `src/road_mesh.rs` (`extrude_roads`, `cook_road_data`);
`euc_nav_build/src/lanes.rs` (`cook`, `turn`).

**Change.**
- `euc_terrain_cook/src/junctions.rs`: `find_junctions` clusters meetings as before
  (`clustered_junctions`), then `merge_overlapping` merges junctions until none overlap; the
  clearance rule is one function both paths use. Tests in the same file.
- `euc_nav_build/src/lanes.rs`: two junction rules the merged junction needs (below); a test in
  `tests/lanes.rs`. `lane_block.txt` does not change.
- `euc_procgen_bake/tests/reference.rs` (NAV-19's test now asserts one junction and that every
  road joins another without U-turns) and the re-blessed golden's `roads` line.
- Module spec Implementation status; navigation's spec Implementation status (one clause);
  `progress.md` terrain row and section.
- No new crate, dependency, layer edge or setting; no API change.

**API.** None changes. `find_junctions` keeps its signature; its result now holds no two
junctions whose discs overlap, unless one passes over the other.

**Steps.**
1. **Which junctions merge.** Two junctions merge when their centres are closer on the ground
   plane than the sum of their radii (touching discs do not merge), and they are one place:
   they share a road, or their centres are within `max_height_gap_m` of each other in height.
   A junction on a bridge over another keeps its own.
2. **Rounds.** Each round finds the groups of junctions joined by overlaps (a sweep along x and
   union-find, so it is not quadratic in a large world), folds each group in list order into its
   first junction, and puts the merged junction in the first one's place; the others keep their
   order. Rounds repeat until one merges nothing, since a merged disc can reach a further
   junction. A junction no merge touches is returned bit for bit as before.
3. **Centre and radius.** Folding two discs gives the smallest disc that holds both. If the
   clearance rule (TERR-07 step 4: the half width over the tangent of half the narrowest gap
   between arms, between one and six half widths, plus 0.5 m) needs more for the merged arms,
   the radius grows to it.
4. **Arms and spans.** Each road's meeting passes within the disc's diameter of one another are
   one stretch of that road, anchored at its station nearest the centre. Its mouths are where it
   leaves the disc (linear between stations), one each way, or none where the road ends inside;
   its span runs between them. Arms sort by their bearing from the centre, then road, then way.
   The centre's height is the dominant road's surface at its anchor.
5. **Lane cook.** Run the merged junction through `cook_lane_chunks` and `crossing_connectors`.
   The reference junction has two arms 13 degrees apart, and two of the cook's rules crossed
   there; fix them:
   - **Forks.** An arm's exits whose roads leave within 30 degrees of one another split the
     lanes their turn takes from, left to right, and each share spreads over its exit's lanes as
     a straight on does.
   - **Hairpins.** A near U-turn into another arm on the right is made from the rightmost lane
     into the rightmost lane, as a right turn is. A U-turn back into the same arm is unchanged.
6. Re-bless `pg_valley_1km.golden.ron` and check that only the `roads` line moved.

**Tests.** In `euc_terrain_cook/src/junctions.rs`:
`two_junctions_whose_discs_overlap_merge_into_one` (two crossings 7 m apart, too far to cluster,
with discs of 4.5 m: one junction of six arms, every mouth on the disc's edge, the main road open
on both sides, and the pad and road data still cook);
`junctions_whose_discs_do_not_overlap_stay_apart` (9 m apart: the clustered junctions come back
unchanged); `a_junction_above_another_does_not_merge_with_it` (overlapping discs 6 m apart in
height with no shared road stay two; with the gap opened they are one); and
`random_road_networks_give_no_overlapping_junctions` (64 seeded networks of three to seven
roads: no two output junctions overlap, the same roads give the same junctions to the bit,
untouched junctions keep their order, every arm lies on its road, and every junction cooks into
a pad and one road data record; merging must happen in the run). In
`euc_nav_build/tests/lanes.rs`: `a_fork_splits_its_lanes_and_a_hairpin_turns_from_its_own_side`
(a Y of four-lane roads 20 degrees apart: no crossing connectors with U-turns off or on, each
stem lane takes one branch, each hairpin comes from one lane; it fails on the cook before this
WP). In `euc_procgen_bake/tests/reference.rs`:
`the_reference_junctions_cook_with_no_crossing_connectors` now asserts one junction of three arms
and that every road both enters and leaves through a connector to another road, U-turns off or
on.

**Settings.** None. The 30-degree fork angle is a constant beside the cook's 30-degree turn
threshold, which is not a setting either.

**Done when.** `cargo test -p euc_terrain_cook -p euc_nav_build -p euc_procgen_bake` and
`cargo run -p xtask -- ci` pass.

**Review.** No `HashMap`, platform trigonometry or wall clock in either cook (`det::soft` for
bearings; the lane cook orders headings without trigonometry). A junction no merge touches is
unchanged to the bit. `lane_block.txt` is unchanged. Only the `roads` line of the reference
golden moved.

**Built.** As above. Provisional on: NAV-19 (done), whose `crossing_connectors` is the
check this WP passes, and PROC-11 (review), whose reference world and golden it changes. TERR-07
is `done`. Choices made here:
- **Merge rather than drop or shrink.** Dropping the inner junction would leave road 1 starting
  inside a junction with no arm of its own. Shrinking both until they part is not possible
  here: both already sat at the clearance rule's cap, and the two roads' surfaces overlap for
  the whole 32 m between the meetings, so they are one paved area.
- **The smallest enclosing disc** is order-free for two discs, holds everything both junctions
  covered (no road mesh is left inside either old disc), and needs no tuning. The reference
  junction's radius is 52.7 m, against 36.5 m for each part; their union was already about
  105 m long.
- **Mouths at the disc's edge** for merged junctions only. A merged junction's centre is off
  most roads, so "anchor plus or minus the radius" along the road (the rule for a plain
  junction, exact for a road through the centre) could leave a mouth inside the disc or far
  outside it. Plain junctions keep their rule, so every fixture and golden without an overlap
  is unchanged.
- **Merge only at one height.** Sharing a road, or centres within the height gap, decides "one
  place", so an overpass's crossing above a junction stays separate, as meetings do.
- **Ids stay list indices**, now with the merged junction in its first part's place. They stay
  stable for one cook and not across edits, as TERR-07 chose.
- **No cook version bumped.** Junctions feed no cached step: the tile, far and foliage steps
  (`TERRAIN_STEP_VERSION`) read roads but not junctions, and their goldens did not move. Road
  data has no processor or cache key yet, and the `MTRD` layout is unchanged.
- **Two lane-cook rules changed, the smallest that pass.** The rules matched each pair of arms
  alone, so two exits close together took the same lanes and crossed. The fork rule groups
  exits by how close their roads leave, not by turn class: from road 1 one branch was a
  straight on (26 degrees) and the other a turn (38 degrees). Exits 90 degrees apart, as on
  the block, are never a fork, so its golden did not move. U-turns into the same arm keep
  NAV-19's inside-lane rule, which NAV-19's person check covers.
- **Golden change.** `pg_valley_1km.golden.ron`: `roads` goes from 2 junctions to 1, with a new
  road data hash, cells unchanged at 18. The bake files, terrain record, tiles, far tiles and
  foliage are byte for byte the same. The merged junction is centred at (-35.2, 54.3), 16 m from
  the town, with radius 52.7 m and three arms: roads 0 and 2 arriving, road 1 leaving.

Still open:
- Meeting clustering (TERR-07) still ignores height: two meetings within 1.5 half widths of each
  other join one junction even when one is 6 m above the other. Only the merge checks height.
- Two arms 13 degrees apart at the reference town still overlap at their mouths by about a
  metre: the clearance rule caps at six half widths. Junction templates (the P4 list) are the
  real answer for shallow forks.
- (Moot: #830 re-blessed it, approved in batch40-ruling-b Q1.) PROC-26 (in progress elsewhere) may move the reference highways' ends and need the golden
  re-blessed again.
- qa-lead approval (delegated, Decision Maker, 2026-12-08) of the `roads` line re-blessed in #827: given, reviews/done-sweep/batch43-ruling-b.md Q2. Person check: approve the re-blessed reference golden
  `engine/content/world/reference/pg_valley_1km.golden.ron` (the `roads` line only: one junction
  instead of two).
- Person check (delegated, Decision Maker, 2026-12-08): decided, reviews/done-sweep/batch43-ruling-b.md P5. Person check: the lane cook's fork and right-hairpin rules (navigation's design, changed here
  because the merged junction needs them).
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server does not connect in this container, so the board was not updated.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (Splines), navigation's
lane graphs.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-b.md` row 4; record `reviews/done-sweep/TERR-32.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d and 1ba55f37, docs-only since). Every dependency is `done`. PROC-11 is `done` (#952).

### TERR-33 Terrain's CPU memory row measured with cell arenas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TERR-29 | done |

**Goal.** Filed by the TERR-29 done ruling (`reviews/done-sweep/batch33-ruling.md` F1, P10). The
terrain spec names `MemTag::Terrain` in Threading and memory, Integration points ("`euc_memory`:
add `MemTag::Terrain`") and the budget row "CPU memory (`MemTag::Terrain`, resident) ≤ 300 MB /
450 MB". No such tag exists in `euc_memory`, and since TERR-29 streamed terrain is charged to
`MemTag::World` through the cell arena, so the row cannot be measured. After this WP a host reads
terrain's resident CPU bytes in one call: what terrain's three payload kinds staged in their
cells' arenas, by kind, plus what terrain keeps on the heap, charged to a `World.Terrain` tag
under `World`. A test records the row.

**Read first.** Terrain spec: Threading and memory, Integration points, Performance budgets;
TERR-29 above (its Built paragraph); memory spec: Cell arenas, tags (MEM-13); world partition
spec: Threading and memory, WPART-22 and WPART-30.

**Change.** `euc_memory`: `src/tags.rs` (one fixed tag). `euc_diagnostics`: `src/adapters.rs`
(its gauge). `euc_world`: `src/activate.rs` (counting in `CellStaging`, the per-kind totals of a
live cell, the report), `src/partition.rs`, `src/lib.rs`. `euc_terrain`: `src/payload.rs` (heap
charges, the row), `src/lib.rs`. `euc_terrain_cook`: `tests/arena_memory.rs`.

**API.**

```rust
// euc_memory
impl MemTag {
    /// `World.Terrain`, under `World`: terrain's CPU data kept outside cell arenas.
    pub const WorldTerrain: MemTag; // id 23
}

// euc_world
pub struct KindBytes { pub kind: &'static str, pub bytes: u64 }
pub struct CellMemoryRow { pub arena: euc_memory::CellMemory, pub kinds: Vec<KindBytes> }
pub struct WorldMemory { pub cells: Vec<CellMemoryRow>, pub kinds: Vec<KindBytes> }
impl WorldMemory {
    pub fn staged_bytes(&self, kind: &str) -> u64;
}
impl Activation { pub fn memory_report(&self) -> WorldMemory; }
impl WorldPartition { pub fn memory_report(&self) -> WorldMemory; }

// euc_terrain
pub struct TerrainMemory { pub arena_bytes: u64, pub heap_bytes: u64 }
impl TerrainMemory {
    pub fn read(report: &WorldMemory) -> TerrainMemory;
    pub fn total_bytes(&self) -> u64;
}
```

**Steps.**
1. `CellStaging` counts what it stores: the activation hands each kind a staging that adds the
   bytes of every value it stores in the arena (`store` and `stage`) to that kind's total for the
   cell. Padding and the activation's own layouts are not a kind's; they are the rest of the
   arena's used bytes.
2. A live cell keeps its totals by kind; they go with the cell's live state, so they are 0 once
   the cell unloads or fails. `memory_report` gives a row per live arena (ascending by cell, the
   `CellMemory` and the kinds with bytes, in registration order) and the world's totals for every
   registered kind, in registration order.
3. `MemTag::WorldTerrain` (`World.Terrain`, id 23) is a fixed tag under `World`, with its
   diagnostics gauge. Terrain's kinds charge it for what they keep on the heap: a payload staged
   with no arena (a data layer switched on later, `on_loaded` called outside a partition). A
   refused charge fails the load with a budget error, as a refused arena store does. The charge
   is given back when the kind lets the data go (`on_deactivate`, `on_unloaded`, a replaced
   payload, the kind dropped).
4. `TerrainMemory::read` sums the `terrain`, `terrain_hlod` and `foliage` kinds' staged bytes and
   reads the tag. The terrain spec's row is restated in those terms.

**Tests.** `euc_terrain_cook` `tests/arena_memory.rs`: a streamed world's terrain staged bytes
equal the sizes of its tiles, far tiles and foliage lists, cell by cell and in total; they fall
to 0 when the cells unload; the report lists kinds in registration order, the same on two runs;
a heap-staged tile and foliage list are charged to `World.Terrain` and given back at unload; a
`World` budget refuses a heap charge past it; `measure_terrain_cpu_memory` records the row for the
streamed town. `euc_world` `tests/staging.rs`: a kind's stored bytes are counted to it and not to
another kind. `euc_memory`: the tag's name, parent and id. `euc_diagnostics`: every fixed tag
still has a gauge.

**Settings.** None: the arenas' settings are memory's, read by world partition.

**Done when.** `cargo test -p euc_memory -p euc_diagnostics -p euc_world -p euc_terrain -p
euc_terrain_cook` and `cargo run -p xtask -- ci` pass.

**Review.** A kind's count is exactly the bytes it stored; nothing counted outlives the cell; the
order of the report is stable; every heap charge is given back once; a new fixed tag in
`euc_memory` (`tags.rs`) is a protected path: the architect approves it at review.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (budgets, Integration points), TERR-29;
[memory.md](../../modules/core/memory.md) (tags); [world-partition.md](../../modules/world/world-partition.md) (Threading and memory).

**Built.** As above. Provisional on: TERR-29 (done), and through it WPART-30, WPART-22,
MEM-06 and MEM-13 (done). Choices made here:
- **Both: the per-kind breakdown for what is in arenas, and a terrain tag for what is not.** A
  `MemTag::Terrain` beside `World` for everything would mean terrain arenas of its own (one more
  address reservation per cell, a second release, a second pressure scope world partition does
  not shed by), which TERR-29 and its ruling (P10) chose against. Charging a slice of one arena
  to two tags cannot be done: an arena commits pages, not values. So what terrain stages in a
  cell's arena stays under the arena's tag (`World`), counted by kind, and only what terrain
  keeps on the heap goes to a tag of its own. The row is the sum (`TerrainMemory`).
- **The tag is a fixed child of `World`, `World.Terrain` (id 23), not a dynamic one.** Terrain
  is an engine module: a fixed id is stable in reports and gauges and lets a budget profile name
  it before any plugin runs, where a registered tag fails after `MemorySystem::seal`. Under
  `World`, `World`'s budget and pressure still cover all of terrain, as TERR-29 set; no built-in
  profile budgets the child. It has a diagnostics gauge (`euc.mem.world_terrain.reserved_bytes`).
- **Counted in `CellStaging`, kept on the live cell.** The activation hands each kind's
  `on_loaded_staged` and `on_activate_staged` a staging that adds the bytes of each stored slice
  (`size_of_val`, no padding) to a counter, then adds that to the cell's total for that kind. The
  totals live in the cell's `LiveCell`, so a failed or unloaded cell leaves nothing counted, and
  the counting is a `Cell<u64>` on the stack: no allocation, no lock, no new state in
  `euc_memory`. Padding and the activation's own layouts are the arena's used bytes less the
  kinds'.
- **A new report, not a changed `cell_memory`.** `memory_report` returns a `WorldMemory` with a
  `CellMemoryRow` (the arena's `CellMemory` plus kinds) per cell and every registered kind's
  total, in registration order (deterministic, and the same shape whatever streamed). The old
  `cell_memory` keeps its callers.
- **The kinds charge their heap data, `Terrain` does not.** The heap cases the WP names (a data
  layer switched on later, `on_loaded` outside a partition) all go through the kinds, which know
  when a payload arrives and when it goes; a charge per cell is set when a payload is staged
  (the new one reserved before the old is given back) and released at `on_deactivate`,
  `on_unloaded` and when the kind is dropped. Charging in `Terrain` itself would have to charge
  `Clone`, which cannot fail, and would change `insert_tile`'s and `FoliageInstances`' errors
  for every tool. A refused charge fails the load with `WorldError::Budget`, as a refused arena
  store does.
- **The bench is a `measure_` test over the streamed test town** (`MB` and bytes per leaf cell),
  since no flagship-sized cooked world is in the repository; the row's 300 MB is asserted only
  as a ceiling there.
- No settings.

Tests: `euc_terrain_cook` `tests/arena_memory.rs`
(`the_report_gives_each_kinds_staged_bytes_by_cell_and_in_total`,
`terrain_kept_on_the_heap_is_charged_to_the_terrain_tag`, `measure_terrain_cpu_memory`);
`euc_world` `tests/staging.rs` (`the_report_counts_what_each_kind_stored_in_each_cell`);
`euc_memory` `tags.rs` (the tag's id, name and parent); `euc_diagnostics` (every fixed tag has a
gauge).

Still open:
- Terrain built outside the kinds (a cook, the editor's document, a test inserting tiles into
  `Terrain` directly) is not charged to any tag.
- The report is not on an agent tool or the overlay yet: a follow-up for world partition's
  `world_stats` (MCP, another owner's crates) to show `memory_report`'s kinds.
- A flagship-sized measurement of the row waits for the P4 game's world.
- (Delegated, Decision Maker, 2026-12-08: approved as architect, batch43-ruling-a A3.) Person check: architect approval of the new fixed tag in `euc_memory` (`src/tags.rs`, a
  protected path): `MemTag::WorldTerrain`, id 23, `World.Terrain` under `World`, and
  `MemTag::FIXED` growing to 24.
- (Delegated, Decision Maker, 2026-12-08: approved, batch43-ruling-a A3.) Person check: the new crate edge `euc_terrain` -> `euc_memory` (was a dev-dependency); both
  are allowed by layer, `layers.ron` is unchanged.
- (Delegated, Decision Maker, 2026-12-08: confirmed, batch43-ruling-a A3.) Person check: the terrain spec's Integration points and Threading and memory now name the
  built tag (`MemTag::WorldTerrain`) where they named `MemTag::Terrain`, and the budget row's
  "How measured" is restated; confirm the restatement.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The eucalyptus MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch43-ruling-a.md` A3, #890 (`5b6c69d7`) read on main; `MemTag::WorldTerrain` (id 23) and the `euc_terrain` → `euc_memory` edge approved (architect, delegated); record `reviews/done-sweep/TERR-33.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### TERR-34 Persistent foliage in the compact static layout, and the `forest_dense` gate in ci

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | REND-34, REND-48, GEOM-15 | done |

**Goal.** A defect, filed by the TERR-18 ruling (`reviews/done-sweep/batch41-ruling-a.md` Q4 and
F1: the cause and the numbers are there). Since REND-48 (#912) the GPU scene is held to one
storage binding, and foliage spawns in the 176-byte full layout, so lavapipe's 128 MiB takes
762,039 of `forest_dense`'s 2,138,724 instances and TERR-18's Done-when gate fails on main.
After this WP every instance spawns compact on any adapter whose binding holds the compact
tables, lavapipe and WebGPU's 128 MiB included. Drawing at that scale is GEOM-30's
(`reviews/terr34-scope-ruling.md` C5). This WP does not depend on TERR-18: TERR-18 waits on it, and its code is on
main. The ruling's milestone was P4; it is P4w, REND-48's, because the plan does not let a
P4 WP depend on a P4w one.

**Change.**
- `euc_geometry`, `instancing.rs`:
  - `InstanceBatch::spawn_static(scene, cell: StaticCellId, geometry, material, flags,
    transforms, culling)`, with `spawn`'s all-or-nothing contract, through
    `GpuScene::spawn_static`;
  - `despawn` stays per instance, for a batch that leaves alone.
- `euc_terrain_render`, `foliage.rs`:
  - Each foliage cell owns one GPU-scene static cell (`add_static_cell`). Its `CellFrame` comes
    from the cell's origin and its instances' height range.
  - Every type's batch spawns into it.
  - A cell that leaves or is replaced drops its cull data and calls `remove_static_cell`.
  - A type that does not fit the compact record still spawns, in the full layout, as
    `spawn_static` already allows. Count it in a new `FoliageCounters::full_layout`, which
    should stay 0 for foliage.
- `tests/foliage.rs`:
  - Remove the stale 48-byte estimate.
  - `forest_dense_whole_world` asserts every spawned instance `is_compact`,
    `c.spawn_failures == 0`, `c.instances == total` and `scene().len() == total`.
  - The frame must then draw (`s.visible > 0 && s.draws <= 15`). If an adapter limit elsewhere
    refuses the draw, the test asserts that error by type and names the limit. It must not
    return silently.
  - A non-ignored debug test, `foliage_instances_are_compact`, on the 3 × 3 block: every
    instance is compact and lives in its cell's static cell.
  - Restate TERR-18's Tests paragraph to the tests on main (batch41-ruling-a R3).
- `engine/ci/pre-merge.ron` (protected, qa-lead), after the "test" step:

  ```ron
  // TERR-18's gate: forest_dense's 2.1M foliage instances spawn in the compact layout, and the frame draws them or fails naming the binding limit it passed (it draws on lavapipe once GEOM-30 is done). Ignored in debug (about a minute of cook), so run here in release (TERR-34; approved by qa-lead, delegated, reviews/terr34-scope-ruling.md C5).
  (name: "foliage forest_dense gate", step: Cargo(["test", "--release", "-p", "euc_terrain_render", "--test", "foliage", "--", "--ignored", "--exact", "forest_dense_whole_world", "--nocapture"]), timeout_min: Some(20)),
  ```

  Use `affected: true` only if `ci --affected` can tell that `euc_terrain_render`,
  `euc_geometry`, `euc_renderer` or `euc_terrain_cook` changed. Otherwise leave it unset, so the
  step always runs. Add the step and its time to CONTRIBUTING's list of ci steps.
- Docs:
  - TERR-18's Still open bullet "The GPU scene cannot hold 2.1M instances … 48-byte buffer.
    Rendering's to decide …" is replaced by one line saying TERR-34 resolved it.
  - The terrain module spec's TERR-18 paragraph says foliage is compact static.

**Review.**
- Nothing in `euc_renderer` changes. The renderer's compact layout and C1 limit are used as they
  are.
- No new crate, dependency or layer edge.
- Foliage spends no CPU per instance per frame.
- The ci step is the only protected change, and it is approved in advance as written above. A
  different step needs the qa-lead again.

**Tests.**
- `cargo test -p euc_geometry -p euc_terrain_render`.
- The release gate passes on lavapipe through its refusal branch (C3 of
  `reviews/terr34-scope-ruling.md`). Paste its printed line (instances, batches, compact count,
  first-frame time) into the Built paragraph.
- `bench_forest_dense` still runs. It is not run as a gate here (batch39-ruling-a R4).

**Done when.**
- The tests above pass.
- `cargo run -p xtask -- ci` passes with the step, and its log shows the `refused:` line with
  2,138,724 instances, all compact, and `full_layout` 0.
- TERR-18 is not marked on this WP (`reviews/terr34-scope-ruling.md` C6).

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md); [renderer.md](../../modules/rendering/renderer.md) (GPU scene, compact static layout).

**Built.** To `reviews/terr34-scope-ruling.md` (option (a), amended; C1 to C11).
- `InstanceBatch::spawn_static` spawns a batch into a static cell with `spawn`'s
  all-or-nothing contract; both share one body. `despawn` is unchanged.
- `FoliageFeature` adds one GPU-scene static cell per foliage cell: its frame is the cell's
  ground square from its minimum corner, with a vertical range around the middle of its
  instances' heights that holds them all (a metre over). Every type's batch spawns into it. A
  cell that leaves or is replaced drops its batches' cull data and calls `remove_static_cell`,
  which takes the instances with it. If the scene has no room for another static cell, the cell's
  batches spawn as ordinary instances, as before. `FoliageCounters::full_layout` (counter
  `foliage.full_layout`) counts instances in the full layout, read once at spawn.
- C2, in `euc_geometry`: `CullingFeature::prepare` computes the most draw bins this frame's
  views bind a slot (8; 10 for a shadow view that may hand over with a band; 16 for the debug
  view's culled lists) and `check_draw_lists` refuses draw arguments (20 B a slot and bin) or
  visible lists (4 B) past `max_storage_buffer_binding_size` or `max_buffer_size`, failing the
  frame before anything is recorded with an error that names the list (`geometry.draw_args`),
  its bytes, the limit and the limit's bytes. Tests: the lib test
  `draw_lists_past_the_binding_are_refused_by_name` (the arithmetic, the largest capacity that
  fits, the debug bins and the buffer limit), and `draw_lists_past_the_binding_fail_the_frame`
  (`tests/instancing.rs`, any adapter, a bound lowered with `with_draw_list_bytes`): `render`
  returns the error and the validation log stays empty. The check stays after GEOM-30 as a
  backstop.
- Tests: `forest_dense_whole_world` drops the 48-byte estimate and asserts, first, no spawn
  failures, every instance spawned, `full_layout` 0, `compact_len` equal to the total and one
  static cell a foliage cell. Then exactly two outcomes, from `need` = capacity × `DRAW_BINS` ×
  `DRAW_ARGS_STRIDE` against the device's limit: past it, the frame is `Err` naming both numbers
  and the limit, with an empty validation log (the branch GEOM-30 removes); within it, the frame
  is `Ok`, draws (`visible > 0`, `draws <= 15`) with an empty validation log. An `Ok` frame past
  the limit fails. The new
  `foliage_instances_are_compact` (debug, any adapter) checks, on the 3 × 3 block, that each
  cell's instances are compact, inside its static cell's frame and in one static cell of their
  own, and that a cell that leaves takes its static cell and instances with it.
- `engine/ci/pre-merge.ron` gains the "foliage forest_dense gate" step after "test", as written
  above. `affected` is left unset, so it always runs. CONTRIBUTING lists it.
- The release gate on lavapipe (about 25 s with the test built): `forest_dense(16): 2138724
  instances in 256 cells, 1262 batches, 2138724 compact, full_layout 0, 27350 switching to
  impostors; first frame 658.497222ms` then `refused: geometry.draw_args 342195840 B >
  max_storage_buffer_binding_size 134217728 B`. The batch's full ci ("ci ok", not resumed, at
  `b9124849d`, `ci-logs/p4w/batch-ci-b9124849-full.log`) printed in its step log
  `ci-logs/p4w/batch-ci-b9124849-steps/15-foliage-forest-dense-gate.log`: `forest_dense(16):
  2138724 instances in 256 cells, 1262 batches, 2138724 compact, full_layout 0, 27350 switching
  to impostors; first frame 613.020985ms` then `refused: geometry.draw_args 342195840 B >
  max_storage_buffer_binding_size 134217728 B`.
- What the gate proves in ci: ci is lavapipe only, so its draw branch never runs there. It
  proves that all 2,138,724 instances spawn compact, that the scene's tables fit one 128 MiB
  binding, that the first frame gets through extract, spawn and upload in release, and that the
  frame then fails at exactly one place, the cull's per-view draw lists, by a typed error. It
  does not prove that `forest_dense` draws anywhere; drawing at that scale is GEOM-30's, and
  the draw path is covered at block scale.
- Before C2, wgpu refused the `geometry.cull` and `geometry.batch` bind groups past the binding,
  the RHI logged and skipped them, and `render` returned `Ok` having drawn nothing: filed as
  REND-54.

Still open:
- TERR-18's draw gate on lavapipe and WebGPU waits on GEOM-30; TERR-18 is marked once GEOM-30 is
  done and the ci gate prints `drawn` on lavapipe.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch-p4w-1020-ruling.md` row 6: MARK; TERR-18 not marked, it waits on GEOM-30; built in #1020 (`180c614bf`, squash tree = the restamped head `86637805`'s), reviewed in `reviews/p4w-pr1020-review.md` (its conditions met); to `reviews/terr34-scope-ruling.md`, the ci step approved as qa-lead in its C5; the gate's `refused:` line in `ci-logs/p4w/batch-ci-b9124849-steps/15-foliage-forest-dense-gate.log`; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", not resumed, cargo deny run) with the rule (d) restamps at `223b092b` and `86637805` (`ci-logs/p4w/batch-restamp-223b092b.log`, `ci-logs/p4w/batch-restamp2-86637805-web-storage.log`). Every dependency is `done`.


### TERR-35 Mesh ground cover in `bench_ground_cover`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | TERR-22 | done |

**Goal.** Filed by the TERR-22 done ruling (`reviews/done-sweep/batch41-ruling-a.md` P4 and F2).
TERR-22's budget check carries to VER-20, but `bench_ground_cover` has no mesh type, so the
reference run cannot measure what TERR-22 adds.

**Change.**
- `bench_ground_cover` gains a second dense-meadow case: about a quarter of the density as two
  mesh types (a pebble and a flower, each a few hundred triangles, in the test's own data).
- It reports `foliage.scatter` (with the compaction) and `foliage.ground_cover` (tufts plus mesh
  draws) for both cases.
- The budget row is unchanged.

**Done when.**
- The bench runs on lavapipe, recording nothing, and the `xtask ci` budgets check passes.
- The VER-20 line (batch41-ruling-a P2) then covers both cases.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (Performance budgets).

**Built.** In `euc_terrain_render/tests/ground_cover.rs`:
- Two meadows (`Meadow::Tufts`, `Meadow::Meshes`) on the same 8 × 8 flat tiles. The mesh
  meadow's table is grass, a pebble and a flower, all ground cover. The pebble and the flower
  each take an eighth of the point tile (`per_m2 / 8`), ahead of the grass, which takes every
  point left: a quarter of the density as meshes.
- The meshes are the test's own data: a pebble, a squashed sphere of 16 segments and 8 rings
  (224 triangles, with normals); a flower, an eight-sided stem of four sections, a yellow centre
  of 16 and six two-sided petals of 24 (368 triangles, vertex colours). The pebble is still in
  the wind and takes no interaction; the flower sways.
- `bench_ground_cover` runs both meadows in turn, with the camera path and frame count it had.
  Each prints the median of `foliage.scatter` (with the compaction) and of
  `foliage.ground_cover` (tufts plus mesh draws). The tufts meadow records the sum under
  `euc_terrain::bench_ground_cover`, the budget row's name, as before; the mesh meadow records it
  as `euc_terrain::bench_ground_cover_meshes`, which no row names (the gate gives it no verdict),
  so the budget row and `verify/baselines` are unchanged. The VER-20 line names it.
- `Rig::with_types` takes a foliage table; `Rig::with_meshes` calls it with `types()`.
- New test, not ignored: `the_mesh_meadow_grows_and_draws_its_meshes`. The meshes validate and
  have 224 and 368 triangles. On the test adapter every chunk equals the CPU scatter. The
  compacted mesh lists and the CPU's grass come to 75 %, 12.5 % and 12.5 % within one point.
  The tufts and the mesh types are drawn, with no validation error.
- On lavapipe the bench prints "not measured: llvmpipe … is a software rasteriser" and records
  nothing; the test passes there (13.8 s).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-e-ruling.md` row 3: MARK; built in #957 (`a29c65710`); on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### TERR-36 Erosion's output pinned, for runs on other machines

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | TERR-25 | done |

**Goal.** Filed by the TERR-25 done ruling (`reviews/done-sweep/batch43-ruling-b.md` F1).
TERR-25's Goal is that an erosion "gives the same bits on every machine, so a replayed or
collaborator's log builds the same world". Its tests check this on one machine only. Pin it, so
the VER-23 run on ARM and Windows has something to compare.

**Change.**
- `euc_terrain_cook/tests/erosion.rs` gains `erosion_bits_are_pinned`, on the test's existing
  fixed world:
  - one thermal region across a tile edge;
  - one hydraulic region over the cone;
  - one eroding stroke across a hero tile's edge.

  For each it asserts a BLAKE3 of every changed tile's height bits, in cell order, against a
  constant in the file, with the usual "re-pin only with a person's approval" message.
- **Hardening, if it costs nothing.** Replace the `f32::max(0.0)` on water and flux in
  `src/erosion.rs` with an explicit comparison, so the sign of a zero is defined. Either way, the
  pin holds today's bits; if the replacement moves a bit, the pin is taken after it.

**Done when.** `cargo test -p euc_terrain_cook` passes. VER-23's cross-machine line for TERR-25
and TERR-36 (batch43-ruling-b.md P1) names the test.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (What to build 16; Data
formats, brush stroke log).

**Built.**
- `erosion_bits_are_pinned` in `tests/erosion.rs`, on the file's fixed cone worlds:
  - a thermal region of 120 m across the corner of four standard tiles (4 tiles changed);
  - a hydraulic region of 100 m over the cone;
  - an eroding stroke of radius 16 m across the left edge of a hero tile (the hero tile and its
    left neighbour both change).
- Each case is pinned by a BLAKE3 of the changed tiles' height bits, the tiles in `CellId` order
  and each tile's samples in its own order. The assertion's message says to re-pin only with a
  person's approval.
- Hardening: `src/erosion.rs`'s two `.max(0.0)` on the outflow pipes and the water depth are now
  `non_negative`, an explicit `v > 0.0` comparison that gives `+0.0` for a zero, a negative or
  NaN. The pins were taken before and after the change: no bit moved.
- VER-23 gains the cross-machine line naming the test (ARM and Windows).
- `cargo test -p euc_terrain_cook` passes (debug, x86-64 Linux).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-e-ruling.md` row 4: MARK; built in #957 (`a29c65710`); the three pins accepted (qa-lead, delegated) there; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### TERR-37 Brush stroke apply within its 8 ms row

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TERR-26 | done |

**Goal.** Filed by the TERR-26 done ruling (`reviews/done-sweep/batch43-ruling-a.md` A1, F1), from
TERR-26's Still open. `bench_brush_stroke` (a 32-dab raise of radius 50 m along 40 m on the 513²
hero tile, timed over `TerrainDocument::apply`) took a median 18.5 ms on a 4-core container,
over the module spec's "Brush stroke apply" row (≤ 8 ms, hard limit 16 ms); a paint stroke took
64 ms. Each dab walks every sample of its square footprint in `f64` with a smoothstep, and a
paint dab renormalises every layer at every sample. After this WP a stroke is inside the row's
target on that container, and undo stays exact.

**Read first.** TERR-26 (its Built paragraph and the patch compare); `euc_terrain_cook`
`src/edit.rs` (the stroke, the dab kernels, `TileUndo::of`); `tests/bench_editor.rs`; the module
spec's Performance budgets (editor rows).

**Change.** Faster kernels in `euc_terrain_cook`: one pass over a stroke's whole footprint rather
than per dab where the ops allow it; the circular footprint, not its square; `f32` or fixed-point
weights; samples whose weight is zero skipped. The undo compare stays a compare of the tiles
before and after.

**Tests.** The stroke, paint and erosion edits give the same tiles as before, bit for bit, or a
documented change for a person to approve; `random_strokes_then_undo_give_the_sources_back_bit_for_bit`
and the replay tests still pass; `bench_brush_stroke` and `bench_brush_paint` medians recorded.

**Done when.** `cargo test -p euc_terrain_cook`; the benches run with `--release -- --ignored`,
with the stroke ≤ 8 ms on the container used, recorded here; `cargo run -p xtask -- ci`.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md) (Performance budgets,
editor rows; What to build 16).

**Built.** The same tiles, bit for bit, with no change for a person to approve. In
`euc_terrain_cook` `src/edit.rs`:
- **The circle, not its square.** Each row of a dab's footprint walks only the samples inside
  the brush (`Dab::row`), and of them the samples inside the inner radius take weight 1 with no
  smoothstep. Both runs are found by a few tests at their ends (`sublevel`), using the very
  comparisons `Dab::weight` makes, so a sample left out is one `weight` gives 0 and a sample in
  the core one it gives 1. The band's smoothstep is worked out for the whole row first
  (`Dab::falloff_row`, the index counted through `i32` so the loop vectorises), in the same `f64`
  operations in the same order; a sample weighed 0 is still left untouched.
- **One pass over the stroke.** Raise, lower, flatten and paint change a sample from that
  sample alone, so `TerrainDocument::stroke` gives each tile all its dabs and `stroke_tile`
  takes them in one pass, every sample still taking the dabs in order. Paint brings its layer in
  once and takes it out at the end if it is still all 0, which is where a dab at a time left it.
  Paint goes layer by layer along a row, and its rounding (`round_weight`) is the whole part and
  an exact comparison of the remainder with ½, not the `round` call x86-64's baseline makes.
  Smoothing (it reads the heights the dab before left) and holes still go a dab at a time.
- **Rows in bands.** A footprint over 65,536 samples is shared out by rows between up to eight
  scoped threads (`std::thread::available_parallelism`), as the cooker's `par_map` does. No
  row reads another, so the tile does not depend on the thread count.
- The weights stay `f64`: `f32` weights would have changed the tiles. The undo compare is
  unchanged.

Tests (`src/edit.rs`): `the_row_kernel_gives_the_square_kernels_tiles_bit_for_bit` (600 dabs of
every op but holes against TERR-26's kernel, kept in the test as the reference: tiles of 9 to
257 samples, spacings 0.125 to 2.5 m, radii from a hundredth of a sample to three tiles, hard and
soft edges, centres on samples, between them and off the tile, heights of `-0.0`),
`a_stroke_in_one_pass_is_its_dabs_one_after_another_bit_for_bit` (40 strokes of up to 24 dabs on
tiles to 513², on several threads, paint's new layer kept or taken out),
`a_rows_spans_are_the_samples_the_weight_gives` (2,000 rows against `Dab::weight`) and
`round_weight_is_round_clamp_and_cast`. `random_strokes_then_undo_give_the_sources_back_bit_for_bit`,
the edit-log replay and the erosion stroke tests pass unchanged.

Benches, `cargo test --release -p euc_terrain_cook --test bench_editor -- --ignored --nocapture`,
on a 4-core container (Xeon at 2.1 GHz), medians of 20, three runs:

| Bench | TERR-26 | Before, this container | After | After, one core (`taskset -c 0`) |
|---|---|---|---|---|
| `bench_brush_stroke` (row ≤ 8 ms, 16 ms) | 18.5 ms | 22.8 ms | 5.0 to 5.6 ms | 11.2 ms |
| `bench_brush_paint` | 64 ms | 78.5 ms | 21.6 to 22.1 ms | 50.9 ms |
| `bench_brush_dab` | 1.4 ms | 2.2 ms | 1.9 to 2.0 ms | 1.9 ms |

Still open:
- On one core the stroke is 11.2 ms, inside the hard limit and over the target: the band's
  `sqrt` and divide are most of it, and making them cheaper would change the tiles. A dab's
  fixed cost (the tile's copy, the compare and the undo patch) is about 1.4 ms of each.
- Carried to VER-20 (sweep-all-e-ruling.md row 5): the stroke and paint benches on reference hardware.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-e-ruling.md` row 5: MARK WITH CARRY (VER-20: the stroke and paint benches on reference hardware); built in #994 (`a9407c3c9`); retro read in the ruling; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.


### TERR-39 Cook the shelter mask

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WTHR-09 | review |

**Goal.** Filed by `reviews/wthr09-ruling.md`. The terrain cook writes each leaf cell's `SHLT` mask:
no sky under roofs, bridges and dense canopy, part of it under a sparse one, and puddles only
where the ground's shape and a road's camber let water stand. A data layer's mask (a destruction
state) is cooked too.

**Read first.** `reviews/wthr09-ruling.md` (section 2 and Follow-ups); WTHR-16's `Built` (whole masks);
[time-weather.md](../../modules/world/time-weather.md) ("Surface wetness, puddles and snow", the
`SHLT` bullet, Interface requests); `euc_weather/src/shelter.rs`; TERR-23 (`src/cache.rs`) and
TERR-07 (`src/roads.rs`) here.

**Change.** `euc_terrain_cook`: new `src/shelter.rs`; `src/cache.rs` (the step in `TerrainCooker`),
`src/roads.rs` (the nearest-point loop as a function of its own, same bits), `src/lib.rs`,
`Cargo.toml`, `tests/shelter.rs`. `engine/layers.ron`: the peer `("euc_terrain_cook",
"euc_weather")` and nothing else (`reviews/p5/batch2-ruling.md` point 8). `euc_weather` does not change.
Docs: both module specs name the edge; Implementation status; `progress.md`.

**API.**

```rust
pub const TERRAIN_SHELTER_STEP: &str = "euc.terrain.shelter"; // TerrainStep::Shelter
pub const SHELTER_CLEARANCE_M: f64 = 2.0; pub const HOLLOW_M: f64 = 0.05;
pub const SHED_SLOPE: f64 = 0.10; pub const ROAD_SHED_SLOPE: f64 = 0.02;
pub struct ShelterMesh { pub id: u64, pub positions: Vec<WorldPos>, pub indices: Vec<u32> }
pub struct ShelterCanopy { pub type_index: u16, pub radius_m: f32, pub underside_m: f32, pub cover: f32 }
pub struct ShelterLayer { pub layer: DataLayerId, pub hides: BTreeSet<u64>, pub meshes: Vec<ShelterMesh> }
pub struct ShelterInputs { pub canopies: Vec<ShelterCanopy>, pub meshes: Vec<ShelterMesh>, pub layers: Vec<ShelterLayer> }
impl TerrainCooker<'a> { pub fn with_shelter(self, inputs: &'a ShelterInputs) -> Result<Self, TerrainCookError>; }
pub struct TerrainCook { /* + */ pub shelter: Vec<(CellId, Vec<u8>)>,
                         pub shelter_layers: Vec<(DataLayerId, CellId, Vec<u8>)> }
TerrainCookError::Shelter(String)
```

**Steps.**
1. Exposure, a texel a metre, straight down as rain falls. 4 by 4 points a texel are under a roof
   when a mesh triangle is over them more than 2 m above the ground; both faces count, walls and
   floors do not. Two triangles that share an edge decide it with the same sum, so no rain comes
   through a seam. Each crown over a texel lets through what its cover does not stop.
2. Capacity: 1, less the steepest fall to a neighbour over 10% (2% on a road), plus how far the
   ground is below the middle of what is 2 m either side over 5 cm, one at most. The ground on a road is its
   profile on its banked surface, so a crown sheds and a gutter pools.
3. The step reads its inputs and nothing else: the cooked tiles within 2 m, the paved splines, the
   triangles and the crowns over the cell, sorted. Crowns come from the cooked foliage lists of
   the cells they can reach from.
4. A layer's mask is the whole cell as it stands in that state: the base meshes less those the
   layer hides, plus its own. A cell whose mask comes out the same gets none.

**Tests.** `tests/shelter.rs`: `a_roof_is_dry_and_the_ground_beside_it_is_open` (every texel, and
read back through `ShelterMap`); `only_what_is_overhead_shelters`;
`a_roof_of_many_triangles_has_no_gap`; `crowns_thin_the_rain_and_a_dense_canopy_stops_it`;
`slopes_and_humps_shed_and_hollows_pool` (across cell edges); `a_roads_camber_sheds_and_its_gutters_pool`;
`the_same_input_gives_the_same_bytes` (inputs in another order, other thread counts, the double
cook, a cell alone); `the_mask_bytes_are_pinned`; `a_destroyed_roof_is_a_whole_mask_of_its_layer`;
`an_edit_cooks_again_only_the_masks_it_is_over`; `inputs_that_are_not_usable_are_refused`.

**Settings.** None: the four numbers are the model's, as constants.

**Done when.** `cargo test -p euc_terrain_cook -p euc_weather`; `xtask check-deps` and
`check-server`; `cargo run -p xtask -- ci`.

**Review.** The `SHLT` layout is `euc_weather`'s, written by its `encode`. A cook without
`with_shelter` gives the bytes it did.

**Built (review).** As the text. Provisional on: WTHR-09 and WTHR-16 (review). Choices made here:

- *The edge.* Both specs asked for no crate edge, with the blob layout as the contract; the ruling
  approved the edge, so the cook uses weather's own type. Neither `euc_terrain` nor `euc_weather`
  gains one.
- *What terrain does to exposure.* A heightfield has nothing overhead, so it is only the height a roof
  must be above. Valleys and cliffs keep exposure 255: exposure gates rain, which falls into
  them. Under a hole the terrain's own height is still the ground.
- *One plane.* The mask is a picture from above, so the deck of a bridge reads as dry as the road
  under it.
- *Meshes are the caller's.* They are triangles in world space, so the cook has no edge to an asset
  format. Foliage types have no crown size, so `ShelterCanopy` gives it.
- *Roads.* Only `SplineKind::Road` is paved; paths, rails and rivers are open ground. Where two roads
  overlap the greater priority wins, as in the conform; junction pads are not read.
- *Leaves that are not whole metres* get texels a little under a metre; past 1,024 m they are refused.

**Still open.**
- Nothing outside the crate calls `with_shelter` yet: `eucalyptus-cook world`, `TerrainDocument` and
  the `terrain_*` tools do not write the `"shelter"` payload, so a game passes its meshes and lists
  the blobs in its manifest itself. The command and the document do since TERR-43 (review).
- The slope, hollow and clearance numbers are a first reading of the spec's words, not tuned against
  a picture; ENV-09 is the first to draw them.
- A kerb counts as the side of a hollow from 2 m away, so the second metre from it still holds a
  puddle of about half depth.
- No bench or budget row covers this step (TERR-43, with the point above).
- `xtask ci` was not run for this WP.

**Spec.** [time-weather.md](../../modules/world/time-weather.md) (Interface requests, to
terrain-foliage: cook `ShelterMask`); this module's cook.

### TERR-43 Shelter in the cook commands

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | TERR-39, WPART-35, WTHR-17 | review |

**Goal.** Filed by `reviews/p5/batch3-ruling.md` (point 4). `TerrainDocument` holds crown sizes and
layer states. A `eucalyptus-cook terrain` command takes the world's static meshes and writes and
lists the `"shelter"` payloads. It warns where the masks of active layers combine to something other
than a cook with all of them on (two roofs over one spot, each taken away by its own layer;
`reviews/p5/batch4-ruling.md` point 5). Add a bench. No new crate edge without a ruling.

**Read first.** `reviews/terr43-ruling.md`; TERR-39; WTHR-17; WPART-35 (the world file).

**Change.** `euc_terrain_cook`: new `src/terrain_command.rs`, `src/placed.rs` and
`src/bin/eucalyptus-cook-terrain.rs`; `src/shelter.rs`, `src/cache.rs` (the check), `src/edit.rs`;
the `command` feature, a default one that the workspace entry leaves out. `euc_world_cook`:
`src/world_command.rs` (`placed_world`, which shares its reader with `world hlod`; `shelters` in the
world file; the report names masks it drops), `src/manifest.rs`. `euc_weather`: `active_shelter`.
`engine/layers.ron`: the peer `("euc_terrain_cook", "euc_world_cook")`.

**API.**

```rust
// euc_weather: the running world's rule, which `ShelterKind` uses too
pub fn active_shelter(base: Option<&ShelterMask>, layers: &[(DataLayerId, i16, &ShelterMask)]) -> Option<ShelterMask>;
// euc_world_cook
pub fn placed_world(cooker: &Cooker, project: &Path, content: &Path, world_file: &Path) -> Result<PlacedWorld, String>;
pub fn manifest_name(world: AssetId) -> String;
impl ManifestBuilder { pub fn from_manifest<B: AsRef<[u8]>>(manifest: &WorldManifest<B>) -> Self;
                       pub fn take_payloads(&mut self, kind: u64) -> Vec<(CellId, PayloadRecord)>; }
// euc_terrain_cook
pub struct ShelterState { pub layer: DataLayerId, pub hides: BTreeSet<u64> }
pub struct ShelterConflict { pub cell: CellId, pub layers: Vec<DataLayerId>, pub texels: u32 }
impl ShelterInputs { pub fn of_world(canopies, states, meshes) -> ShelterInputs; }
impl TerrainCooker<'a> { pub fn with_shelter_check(self, priorities: BTreeMap<DataLayerId, i16>) -> Self; }
pub struct TerrainCook { /* + */ pub shelter_conflicts: Vec<ShelterConflict> }
impl TerrainDocument { pub fn set_shelter(&mut self, canopies, states) -> Result<(), TerrainCookError>;
                       pub fn canopies(&self); pub fn shelter_states(&self);
                       pub fn shelter_inputs(&self, meshes) -> ShelterInputs;
                       pub fn placed_edits(&self) -> Vec<TerrainEdit>; }
pub struct TerrainPlaced { pub splines, pub placements, pub exclusions } // TerrainPlaced::replay(edits)
pub fn cook_terrain_shelter(project, content, world_file, terrain_file, out) -> Result<TerrainShelterReport, String>;
pub fn shelter_asset_id(world: AssetId, cell: CellId, layer: Option<DataLayerId>) -> AssetId;
```

`eucalyptus-cook terrain shelter --world FILE --terrain FILE --out DIR [--project DIR] [--content DIR]`.
The terrain file is RON; `src/terrain_command.rs` documents it.

**Steps.**
1. The world file's static meshes outside interiors become triangles in world space, placed as the
   HLOD places them. An object's `shelters: false` leaves it out, and one in a data layer stands in that
   layer's mask alone.
2. The terrain file names the folder of the saved tiles, the foliage types and rules, the crowns, the
   layer states and an edit log of what is placed. `TerrainDocument::placed_edits` writes that log from
   the state the document is in.
3. The manifest in `--out` is refused unless its grid, layers and static meshes are the world file's.
   The masks are written first, then the manifest with them listed, then the files of masks that no
   longer are go.
4. The check cooks each cell that two or more layers' states touch once more with all of them on, and
   compares it with what the running world makes of the masks that were written.

**Tests.** `tests/command.rs`: `the_masks_are_written_listed_and_read_by_the_running_world` (through
`ShelterKind`; the same files again, all from the cache; put back after `world hlod`),
`masks_that_no_longer_are_lose_their_files`, `what_does_not_fit_the_world_is_refused_by_its_name`,
`the_command_prints_its_report_and_warns_apart`. `tests/shelter.rs`:
`layers_that_do_not_add_up_are_found`, `a_document_holds_what_shelters_its_ground`. `tests/edit.rs`:
`what_is_placed_is_written_from_the_state_and_played_back`. `euc_world_cook`:
`a_manifest_reads_back_into_its_builder`, and the rooms test for interiors and portals.

**Settings.** None.

**Done when.** `cargo test -p euc_terrain_cook -p euc_world_cook -p euc_weather`, `euc_terrain_cook` with
`--no-default-features` too; `xtask check-deps` and `check-server`.

**Built (review).** As above. Provisional on: TERR-39 and WTHR-17 (`review`). The edge, the terrain
file's shape, the listing and the check are the Decision Maker's, not Ollie's:
`reviews/terr43-ruling.md`.

**Measured.** `bench_shelter_cell` (release, 4-core cloud container): 11.0 ms for one leaf cell's mask
cooked past the cache, under a roof of 20,000 triangles over the whole cell and 200 crowns, with its
tile and foliage list read from the cache. It has no budget row: no spec gives the step a number.

Still open:
- **`world hlod` drops the masks.** It writes a manifest without them, since a roof may have moved, and
  says so; the other command then runs again. A mask that no longer applies by then is in no
  manifest to be found from, so its `.shelter` file stays in `--out`: disk space, nothing reads it.
- Two of three layers that disagree while all three agree are not found: the check turns on every layer
  that touches the cell, not each pair.
- The command writes no tiles and no foliage: `"terrain"` and `"foliage"` payloads are still the
  game's to list. The `terrain_*` tools have no call for crowns or states.
- `xtask ci` was not run for this WP alone.

**Spec.** [terrain-foliage.md](../../modules/world/terrain-foliage.md); TERR-39.

## Module rules for implementers

1. Terrain sampling is deterministic on CPU and agrees across tile edges.
2. GPU scatter uses deterministic hashing; the same seed gives the same instances on every vendor.
3. Terrain never blocks on IO; it arrives as world partition payloads.

### TERR-19 Ground cover by splines, competitive clamps, the determinism and budget runs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-09 | done |

**Goal.** Ground-cover rules can keep grass off roads, rivers, paths and rails (or grow stones
along them) by their spline-distance curve, decided in integers like the rest of the scatter so
every GPU grows the same set; competitive modes hold the ground-cover distance and density
whatever a machine's settings say (module invariant 6); the cross-vendor determinism run is a
test that compares with a fixed checksum, so running it on two vendors is the gate; and the
ground-cover budget has a bench for reference hardware.

This WP was the outline "Ground cover meshes, material, shadows and clamps". It is split (expanded
at P4 against the code after TERR-09 and TERR-12):
- **TERR-19** (this): the spline-distance factor, the competitive clamps, the determinism gate
  with its checksum, and the budget bench. The runs on reference hardware and a second vendor
  are Person checks.
- **TERR-21**: ground-cover types drawn as meshes (flowers, stones) through geometry, the tuft
  shading as a material in `euc_materials`, and shadows from near ground cover. Shadows wait on
  the lavapipe shadow crash over foliage (investigated with REND-14) to be testable here; the material changes
  materials' domains, which needs its own review.

**Read first.** Module spec: What to build 10 and 18, "Foliage and scatter" (ground cover),
invariants 2 and 6, the Testing determinism row, the ground-cover budget row, the CVars
`foliage.groundcover_*`, and the competitive rules in `terrain-foliage.settings.ron`. TERR-09
above (the integer scatter, the tile view and rule words, the WGSL twin); TERR-08 (how a
persistent rule measures spline distance); `euc_terrain_cook`'s `RoadCurve` and its stations;
`bench_forest_dense` (TERR-18) for the form of a GPU bench.

**Change.**
- `euc_terrain` (`src/ground_cover.rs`): `GroundCoverSpline`, `GroundCoverSplines`,
  `MAX_GROUND_COVER_SPLINE_M`; the tile view's distance plane (`SPLINES_AT`, a word a sample, a
  byte a spline kind) and `GroundCoverTile::with_splines`; rules take a spline-distance curve
  that ends by 63.75 m (the eighth curve; a rule is 272 words); the CPU scatter reads it.
- `euc_terrain_cook` (`src/roads.rs`): `ground_cover_splines(&[RoadCurve])`.
- `euc_terrain_render` (`src/ground_cover.rs`): the WGSL scatter reads the distances;
  `GroundCoverHandle::set_splines`; the feature reads `gameplay.competitive` and clamps;
  `COMPETITIVE`, `COMPETITIVE_MIN_GROUND_COVER_M`, `GroundCoverFeature::density_scale` and
  `competitive`. `tests/ground_cover.rs`: the gate, the splines test and the bench.
- No settings file changes: the feature reads `gameplay.competitive` by key, but the settings
  check counts a reader only in the owning module's crates, so the key stays without `live`.

**API.**

```rust
// euc_terrain
pub const MAX_GROUND_COVER_SPLINE_M: f32 = 63.75;
pub struct GroundCoverSpline { pub kind: SplineKind, pub points: Vec<[f64; 2]>,
                               pub half_widths_m: Vec<f32> }
pub struct GroundCoverSplines { /* splines and their boxes */ }
impl GroundCoverSplines { pub fn new(splines: Vec<GroundCoverSpline>) -> Result<Self, TerrainError>; }
impl GroundCoverTile {
    pub const SPLINES_AT: usize;
    pub fn with_splines(self, splines: &GroundCoverSplines, grid: &GridDesc) -> GroundCoverTile;
}
// euc_terrain_cook
pub fn ground_cover_splines(roads: &[RoadCurve]) -> GroundCoverSplines;
// euc_terrain_render
pub const COMPETITIVE: &str = "gameplay.competitive";
pub const COMPETITIVE_MIN_GROUND_COVER_M: f32 = 80.0;
impl GroundCoverHandle { pub fn set_splines(&self, splines: GroundCoverSplines); }
impl GroundCoverFeature { pub fn density_scale(&self) -> f32; pub fn competitive(&self) -> bool; }
```

**Steps.**
1. Distances on the CPU: for each sample of a tile and each spline kind, the distance to the
   nearest edge (the centre line's segments, less the half width blended along each), in
   quarter metres, 255 at 63.75 m or more, in `f64` add, multiply, divide, round and square
   root only, so every machine uploads the same words.
2. The rule's eighth curve, in 1/4096 m, and its flag and kind in the rule's info word; both
   scatters blend the kind's byte bilinearly across the quad, as they blend layer weights.
3. The handle's splines; the feature views every near tile again when they change.
4. The clamps: the feature keeps what each setting asks and puts it through
   `gameplay.competitive`: at least 80 m and a density of 1 while it is on.
5. The determinism gate: a scene built from integers only (no `sin`) with a road, a path and
   every kind of rule; its 100 chunks' CPU sets checksummed against a constant; the GPU's
   equal to the CPU's.
6. `bench_ground_cover`: a dense meadow at 80 m, 1440p, the camera moving at 300 km/h.

**Tests.** `euc_terrain` (`ground_cover.rs`): `spline_distance_keeps_plants_off_a_road_measured_from_its_edge`
(the distance words, nothing grows within the curve's zero, a rule of another kind and a view
without splines grow as if there were none, bad splines refused), and the refused-rules test now
refuses a curve past 63.75 m and takes one within it. `euc_terrain_render`: unit test
`competitive_modes_clamp_the_distance_and_the_density`; GPU tests (any adapter)
`the_determinism_gate_scatters_to_a_fixed_set_on_this_adapter` (its CPU half runs without an
adapter) and `setting_splines_scatters_the_chunks_again`; `bench_ground_cover` (ignored).

**Settings.** None new. The two `foliage.groundcover_*` keys stay live and are now clamped by
`gameplay.competitive` in the feature as well as by the settings' rules. `gameplay.competitive`
stays without `live` (see Change).

**Done when.** `cargo test -p euc_terrain -p euc_terrain_cook -p euc_terrain_render`;
`cargo run -p xtask -- ci`.

**Review.** No float decides what grows: the distances are computed once on the CPU from `f64`
add, multiply, divide and square root and uploaded as integers, and the WGSL still has no float
type. The GPU set equals the CPU's; the checksum holds the CPU's. The clamps hold in both
directions only while `gameplay.competitive` is on.

**Spec.** Task slicing step 10; What to build 8, 10 and 18; Performance budgets.

**Built (review).** As in Change and Tests. Provisional on: the spline distance being measured
from road stations on the CPU (every fourth station and the last) and uploaded as one byte a
kind a sample, quarter metres up to 63.75 m, so a rule cannot see a spline further than that;
the eighth rule curve (272 words a rule) holding it; `gameplay.competitive` holding the
ground-cover distance at 80 m or more and the density at 1, in the feature as well as in the
settings' rules; and the gate checksum `(34_471_878_904_926_925, 158_098)` as the CPU set of the
gate scene. Choices: distances are `f64` on the CPU and integers from there on, so the WGSL still
has no float type; a spline kind's byte blends bilinearly across the quad like a layer weight;
the feature views every near tile again when its splines change, not only the tiles they touch.
On lavapipe (llvmpipe) the gate's GPU set equals the CPU's; `bench_ground_cover` declines a
software rasteriser and measures nothing here.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch27-ruling-C.md P8. Run `the_determinism_gate_scatters_to_a_fixed_set_on_this_adapter` on two GPU
  vendors and wgpu backends (Testing determinism row). It is also TERR-09's cross-vendor check (`reviews/done-sweep/batch26-ruling.md` P4).
- Person check (delegated, Decision Maker, 2026-11-28): already in VER-20, reviews/done-sweep/batch27-ruling-C.md P9. Run `bench_ground_cover` on reference hardware against the ground-cover budget
  and add its baseline (`budgets-sync`). One sample serves TERR-09 too; it is listed in VER-20.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-C.md P10. Review the gate scene and its checksum, and the competitive clamps (80 m,
  density 1).
- Person check (delegated, Decision Maker, 2026-11-28): decided, reviews/done-sweep/batch27-ruling-C.md P11: the check should count readers in any engine crate; filed as SET-13, which also fixes the "(live)" wording on `COMPETITIVE`. `gameplay.competitive` is read by `euc_rhi` and now ground cover, but the settings
  check counts readers only in the gameplay framework's crates, so it is not `live`; decide
  whether the check should accept readers in other modules or a gameplay crate should read it.
- Still open: meshes, the grass material and shadows (TERR-21).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, on a code read of #636 (no B or S); P10 met, P11 decided with SET-13 filed; carries: the cross-vendor gate to VER-23 (P8), `bench_ground_cover` already in VER-20 (P9), SET-13; record `reviews/done-sweep/TERR-19.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### TERR-21 Ground cover drawn by a foliage material, with shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-19, MAT-10 | done |

**Goal.** Ground cover is shaded by a material, and near ground cover casts shadows. The tufts
TERR-09 draws are no longer shaded by a fixed fragment of the feature's own: a new staged material
domain, **Foliage**, shades one point of a blade, card or leaf whose vertices a caller's stage
makes, writes the G-buffer, cuts by an alpha mask and draws the same cut into shadow depth. The
ground-cover feature registers its tuft stage with the material runtime and draws with a
Foliage-domain material (`standard.foliage`, the tufts' look of TERR-09, by default). Types whose
`ShadowMode` is `Near` cast within `foliage.groundcover_shadow_distance_m` of the camera, `All`
out to their cull distance, `None` never; shadow views draw exactly the tufts the main view draws
there (the same fade, measured from the main view). What grows stays TERR-09's integer scatter:
the determinism gate's checksum does not change.

This WP was the outline "Ground cover meshes, a grass material and shadows" (split from
TERR-19). It is split again (expanded at P4 against the code after TERR-19, GEOM-27 and MAT-16):
- **TERR-21** (this): the Foliage domain in `euc_materials`, the tufts drawn through it, and
  ground-cover shadows.
- **TERR-22**: ground-cover types drawn as meshes (flowers, small stones). It needs the
  scatter's instances sorted by type (compaction into per-type indirect draws) and a mesh stage
  of the Foliage domain; it is its own reviewable piece.

**Read first.** Module spec: What to build 8, 10 and 18, "Foliage and scatter" (ground cover),
`ShadowMode`, the shadow budget row ("Shadow passes share (terrain + foliage)"), "Everything
needed" (grass card shaders). TERR-09 and TERR-19 above (the scatter, the tuft draw, the
determinism gate). Materials module spec: "Material domains", the terrain domain (MAT-10) and
volume domain (MAT-16) implementation status, the shading-model registry. Materials build spec:
MAT-10 and MAT-16 (the staged-domain pattern: a caller's stage, one pipeline a module and stage,
a standard material while a pipeline compiles, the cook's records). `euc_materials`:
`terrain.rs`, `volume.rs`, `runtime.rs` (`add_terrain_stage`, `terrain_draw`, `manifest_for`,
`PsoCook`), `compile.rs` (`domain_reads`, `fragment_entry`), `shader.rs`
(`TERRAIN_TEMPLATE_WGSL`, `terrain_pipeline`). `euc_terrain_render`'s `ground_cover.rs` and
`feature.rs` (the terrain's shadow pass). GEOM-27 (a lavapipe JIT fault on uniform loads in a
branch no lane takes): new shaders read their uniforms before any branch or early return.

**Change.**
- `euc_materials`: `MaterialDomain::Foliage` (`graph.rs`: built, drawn, deferred-like, staged);
  `src/foliage.rs` (new: `FoliageStage`, `FoliageStageId`, `FoliagePass`, `FoliageDraw`,
  `foliage_module`); `FOLIAGE_TEMPLATE_WGSL` and `foliage_pipeline` (`shader.rs`); the Foliage
  fragment entries and the outputs it reads (`compile.rs`); `standard.foliage` (`material.rs`);
  `add_foliage_stage`, `foliage_stage`, `foliage_draw`, the counters and the PSO manifest
  (`runtime.rs`), `PsoCook::add_foliage_stage`; the library's standard set and labels
  (`library.rs`); the prewarm gate counts foliage fallbacks (`pso.rs`); `lib.rs` exports.
  Foliage permutations count against `mat.surface_permutation_budget`, as translucent ones do:
  no new materials setting. No other domain's template changes, so **no other module's hash
  changes** (a test holds the standard opaque module's text as it was).
- `euc_terrain_render` (`src/ground_cover.rs`): the tuft stage (`ground_cover_stage`, the
  feature's vertex WGSL rewritten as the stage's two vertex entries), the feature takes the
  material runtime, `GroundCoverHandle::set_material`, the shadow pass, the shadow distance
  setting, `GroundCoverTypeDraw::shadows`, counters `ground_cover.shadow_drawn` and
  `ground_cover.fallback`; `tests/ground_cover.rs`.
- `terrain-foliage.settings.ron`: `foliage.groundcover_shadow_distance_m` (new, live).
- No new crate, no crate edge (`euc_terrain_render` already depends on `euc_materials`), no
  `layers.ron` change. Nothing in `euc_terrain` changes, so the scatter and its checksum stay.

**API.**

```rust
// euc_materials
pub enum MaterialDomain { /* … */ Foliage /* , Custom(u8) */ }
pub const STANDARD_FOLIAGE: &str = "standard.foliage";
pub fn standard_foliage_material() -> Material;      // base colour = vertex colour × factor
pub const FOLIAGE_TEMPLATE_WGSL: &str;               // FoliageVarying, the G-buffer write
pub struct FoliageStage {
    pub name: String,                // [a-z0-9_]{1,32}
    pub wgsl: String,                // groups 1 and 2 only; vertex entries return FoliageVarying
    pub vertex_entry: String,
    pub shadow_vertex_entry: Option<String>,   // None: `vertex_entry` in shadow views too
    pub layout: BindGroupLayoutDesc,           // group 1: the stage's data
    pub inputs_layout: BindGroupLayoutDesc,    // group 2: what it reads besides (wind, …)
    pub topology: PrimitiveTopology,
    pub vertex_buffers: Vec<VertexBufferLayout>,
}
pub struct FoliageStageId(pub u32);
pub enum FoliagePass { GBuffer, Shadow }
pub struct FoliageDraw { pub pipeline: PipelineHandle, pub bind_group: BindGroup, pub fallback: bool }
pub fn foliage_module(compiled: &CompiledGraph, stage: &FoliageStage) -> (String, ContentHash);
pub fn foliage_pipeline(label: &str, compiled: &CompiledGraph, stage: &FoliageStage,
                        pass: FoliagePass, scene: &SceneLayouts) -> PsoRecord;
impl MaterialRuntime {
    pub fn add_foliage_stage(&mut self, stage: FoliageStage) -> Result<FoliageStageId, MaterialError>;
    pub fn foliage_stage(&self, name: &str) -> Option<FoliageStageId>;
    pub fn foliage_draw(&mut self, material: Option<MaterialId>, stage: FoliageStageId,
                        pass: FoliagePass) -> Option<FoliageDraw>;
}
impl PsoCook { pub fn add_foliage_stage(&mut self, stage: FoliageStage) -> Result<(), MaterialError>; }
// MaterialCounters gains foliage_stages and foliage_fallback.

// euc_terrain_render
pub const GROUND_COVER_STAGE: &str = "ground_cover";
pub const GROUND_COVER_SHADOW_PASS: &str = "foliage.ground_cover_shadow";
pub const GROUND_COVER_SHADOW_DISTANCE: &str = "foliage.groundcover_shadow_distance_m";
pub const DEFAULT_GROUND_COVER_SHADOW_DISTANCE_M: f32 = 30.0;
pub fn ground_cover_stage() -> FoliageStage;
pub struct GroundCoverTypeDraw { /* … */ pub shadows: ShadowMode }
impl GroundCoverFeature {
    pub fn new(runtime: SharedRuntime, grid: GridDesc, rules: GroundCoverRules,
               draw: Vec<Option<GroundCoverTypeDraw>>) -> Result<Self, TerrainError>;
    pub fn shadow_distance_m(&self) -> f32;
}
impl GroundCoverHandle { pub fn set_material(&self, material: Option<MaterialId>);
                         pub fn material(&self) -> Option<MaterialId>; }
pub fn ground_cover_shadow_reach(draw: &GroundCoverTypeDraw, distance_m: f32,
                                 shadow_distance_m: f32) -> f32;   // 0: casts nothing
```

**Steps.**
1. **The domain.** A Foliage material's `evaluate_material(s)` sees the stage's varyings: `s.uv`
   (across the blade 0 to 1, tip at v 0), `s.color` (`material.vertex_color`: the plant's colour
   from its stage), `s.normal`, `s.world_position`, `s.time`. It reads base colour, normal,
   roughness, metallic, emissive, occlusion, `opacity_mask` and `alpha_cutoff`. The module's
   `fs_material_foliage` builds the surface with screen differences taken before any branch,
   cuts where the mask is below the cutoff and writes the G-buffer (no GPU-scene instance: ids 0,
   the graph's shading model in the model word, so a registered foliage model can come later);
   `fs_material_foliage_depth` cuts the same way and writes only depth. Both are drawn with no
   culling; a back face mirrors the normal across the vertical, as the tufts did.
2. **Pipelines.** Each Foliage module gets two pipelines a stage: `materials.<m>.foliage.<stage>`
   (G-buffer targets, reverse-Z depth) and `materials.<m>.foliage_shadow.<stage>` (depth only,
   the stage's shadow entry). `standard.foliage` is compiled with each stage, blocking, and draws
   while a module compiles (`mat.uber_fallback`); the cook writes the same records.
3. **The tuft stage.** The feature's vertex shader becomes the stage: group 1 the instances,
   chunk origins, type table and draw uniform; group 2 the wind volume. It reads every uniform
   before its first branch (GEOM-27). The fade and drop-out are measured from the main view's eye
   (in the draw uniform), so a shadow view draws exactly the tufts the camera sees; the shadow
   entry also hides a tuft past its type's shadow reach.
4. **Shadows.** A type's reach is 0 for `ShadowMode::None`, `min(cull, shadow distance)` for
   `Near` and its cull distance for `All`. In each shadow view the feature draws the chunks within
   the largest reach of the main eye that the view's frustum touches, one `draw_indirect` each,
   into `shadow.depth` after the terrain. `foliage.groundcover_shadow_distance_m` (0 to 250,
   default 30) sets `Near`'s distance.
5. **The material.** `GroundCoverHandle::set_material` picks a Foliage-domain instance for all
   ground cover; `None` is `standard.foliage`. A material in another domain is not drawn
   (counted as a fallback-less miss, nothing drawn).

**Tests.** `euc_materials` unit: `the_standard_foliage_material_compiles_to_gbuffer_and_depth_entries`,
`foliage_reads_the_surface_outputs_and_the_mask`, `vertex_colour_reads_the_stage_in_foliage`,
`a_foliage_stage_is_checked`, `foliage_permutations_count_twice_a_stage_against_the_surface_budget`,
`the_prewarm_gate_counts_a_foliage_fallback`, the cook's foliage records for each module and stage, G-buffer and shadow, and the standard material's (in `foliage_permutations_count_twice_a_stage_against_the_surface_budget`; reviews/done-sweep/batch33-ruling.md Q2), and
`other_modules_hash_as_before` (the standard opaque module's hash held as a constant).
`euc_terrain_render` unit: `the_shadow_reach_follows_the_mode_the_cull_and_the_setting`,
`the_stage_reads_its_uniforms_before_branching`. GPU (any adapter, numbers):
`the_grass_material_shades_the_ground_cover` (a red Foliage material turns the grass red; the
standard one draws the TERR-09 colours), `an_alpha_cut_material_draws_and_casts_nothing`,
`ground_cover_casts_shadows_where_its_tufts_stand` (a shadow view from above: covered texels
against the CPU scatter's tuft roots), `near_shadows_end_at_the_shadow_distance` (and `None`
casts nothing). The existing ground-cover tests pass unchanged in what they assert, and the
determinism gate's checksum is unchanged.

**Settings.** `foliage.groundcover_shadow_distance_m` (new, live). No materials setting.

**Done when.** `cargo test -p euc_materials -p euc_terrain -p euc_terrain_render`;
`cargo run -p xtask -- ci`.

**Review.** No other material module's hash changes (cooked PSO payloads stay valid); if one did,
this would say so loudly. Shaders read uniforms before branching. What grows is unchanged (the
checksum). Shadows are drawing only: they never change the set.

**Spec.** Task slicing step 10; What to build 8, 10 and 18; Everything needed (grass card shaders).

**Built (review).** As in Change, API and Tests. Provisional on: TERR-09 and TERR-19 (review),
MAT-16's staged-domain pattern (review). On lavapipe the tufts drawn through `standard.foliage`
write a G-buffer albedo byte-identical to TERR-09's own fragment (checked before and after the
change on the near-and-far and wind scenes; not kept as a test, since a byte hash holds for one
GPU class), every existing ground-cover test passes unchanged, and the determinism gate's
checksum `(34_471_878_904_926_925, 158_098)` is unchanged (nothing in `euc_terrain` changed).
**No other material module's hash changes**: the standard opaque module hashes to
`ContentHash(4357457279617358560)` on `main` and here, and `other_modules_hash_as_before` holds
it; cooked PSO payloads stay valid and need no new cook unless a game adds Foliage materials or
registers the ground-cover stage (then the payload gains their records). Choices the specs leave
open, made here for a person to confirm (confirmed as built, delegated, Decision Maker, 2026-11-29, reviews/done-sweep/batch33-ruling.md P9):
- **A new built-in domain, Foliage, not `Custom`.** The materials spec lists "plus registered
  domains from other crates" and a two-sided foliage shading model; `register_domain` is not
  built, and a domain other modules (geometry's cards, TERR-22's meshes, a future foliage
  shading model) will share belongs with the others. It is staged like Terrain and Volume: the
  caller's stage owns groups 1 and 2 and the vertex entries; the module owns the fragment.
- **Two pipelines a module and stage**, G-buffer and shadow, so a card's alpha mask cuts its
  shadow too; a stage may give a separate shadow vertex entry. Shadow pipelines take the
  renderer's shadow depth bias, as masked materials' do.
- **Foliage permutations count against `mat.surface_permutation_budget`**, as translucent ones
  do: no new materials setting. A library registers no stage, so its report counts none.
- **What a Foliage material sees**: `uv` across the blade and from tip (0) to root (1), the
  plant's colour as `material.vertex_color`, the stage's normal (a back face mirrors it across
  the vertical, as the tufts did), screen differences for normal maps; it may name a registered
  shading model. `standard.foliage` is vertex colour × factor × an optional card map, cut at
  0.5, roughness 0.85: TERR-09's tufts exactly with its defaults.
- **One material for all ground cover** (`GroundCoverHandle::set_material`), not one per type:
  per-type materials need per-type draws, which come with TERR-22's compaction. An id of another
  domain draws nothing and counts `ground_cover.unshaded`.
- **Shadows from the main view's eye.** The draw uniform carries the main eye, and every view
  fades by distance from it, so a shadow view draws exactly the tufts the camera sees; reach is
  0 for `None`, `foliage.groundcover_shadow_distance_m` (default 30 m, tiers 0/15/30/60, chosen
  here) for `Near`, the cull distance for `All`. Shadow views draw the chunks within the largest
  reach that their frustum touches. The type table gained a fourth row (the reach); changing
  the shadow distance rewrites it without scattering again.
- **GEOM-27's rule** holds in the new stage: `gc_vertex` reads `u_gc`, `u_view` and the wind
  volume's size before its first branch, and `gc_wind` takes the uniform as a value
  (`the_stage_reads_its_uniforms_before_branching`).
- **`GroundCoverFeature::new` takes the material runtime** (a breaking change to TERR-09's
  signature; its only caller was its own tests).
- **Split**: meshes are TERR-22 (outline).

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch33-ruling.md P9. The Foliage domain as a materials-module interface (MAT review): its inputs,
  outputs, the back-face normal, the budget it counts against, and the two pipelines a stage.
- Person check (delegated, Decision Maker, 2026-11-29): Carried to VER-20 (reviews/done-sweep/batch33-ruling.md P2). The ground-cover shadow budget ("Shadow passes share (terrain + foliage)",
  1.0 ms) on reference hardware: not measured; `bench_ground_cover` draws no shadow view yet.
- Person check (delegated, Decision Maker, 2026-11-29): Carried to VER-23 (reviews/done-sweep/batch33-ruling.md P1). A look at lit, shadowed ground cover in wind on real hardware (no golden added).
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch33-ruling.md P9. `foliage.groundcover_shadow_distance_m`'s default and tiers.
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The `eucalyptus` MCP server does not connect in this container, so the board was not updated.
  cargo-deny and Miri are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 12, with `reviews/done-sweep/retro-b33-prs.md`; D2 (Q2); its choices decided (P9); carries: the shadow budget to VER-20 (P2), the look to VER-23 (P1); record `reviews/done-sweep/TERR-21.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### TERR-22 Ground cover drawn as meshes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-21 | done |

**Goal.** Ground-cover types can be drawn as small meshes (flowers, pebbles, stones, leaf
litter) as well as TERR-09's tufts, through the same integer scatter and the Foliage domain, each
mesh type with a material of its own. What grows does not change: the scatter, its CPU twin and
the determinism gate's checksum stay as they are; meshes are drawing only. A type's draw entry
says whether it is a tuft or which of the feature's meshes it is; after a chunk is scattered, a
compaction pass sorts its mesh instances by type into a list and writes one `draw_indirect` a
mesh type and chunk, which a second Foliage stage of the feature (`ground_cover_mesh`) draws by
pulling the mesh's vertices and the instance from storage buffers. Mesh types fade, sway and
cast shadows by the same rules as tufts.

This WP was the outline "Ground cover drawn as meshes" (split from TERR-21). Per-type materials
for tufts, more than one level of detail a mesh, and mesh assets read by the asset pipeline stay
out (see Built).

**Read first.** Module spec: What to build 8 and 10, "Foliage and scatter" (the ground-cover
tier: "grass, flowers, small stones, leaf litter"), the ground-cover budget row, invariants 2
and 6. TERR-09, TERR-19 and TERR-21 above (the scatter's instance layout, the slot of a chunk,
the type table, the tuft stage, the shadow reach, GEOM-27's rule for uniforms). Materials:
`foliage.rs` (`FoliageStage`, a module's two pipelines a stage), `runtime.rs`
(`add_foliage_stage`, `foliage_draw`). `euc_geometry_format::FallbackMesh` (GEOM-14), the plain
indexed mesh a cook gives a mesh as.

**Change.**
- `euc_terrain_render` (`src/ground_cover.rs`): `GroundCoverShape` and
  `GroundCoverTypeDraw::shape`; `GroundCoverMesh` (one LOD as data) and its checks;
  `GroundCoverFeature::with_meshes`; the mesh table, the compaction pass
  (`foliage.ground_cover_compact`, run in the scatter's submission for the chunks it scattered),
  the per-slot instance list and mesh draw arguments; the mesh stage (`ground_cover_mesh_stage`,
  `GROUND_COVER_MESH_STAGE`); the mesh draws in the ground-cover pass and its shadow pass;
  `GroundCoverHandle::set_type_material`, `type_material` and `read_mesh_instances`; counter
  `ground_cover.mesh_drawn`; `lib.rs` exports. `tests/ground_cover.rs`.
- No change in `euc_terrain` (the scatter and its checksum), none in `euc_materials` (a second
  stage of the existing domain), so **no material module's hash changes**. No new crate, no crate
  edge (a `FallbackMesh` is copied field for field; the test uses the existing dev-dependency),
  no `layers.ron` change, no setting.

**API.**

```rust
// euc_terrain_render
pub const GROUND_COVER_MESH_STAGE: &str = "ground_cover_mesh";
pub const GROUND_COVER_COMPACT_PASS: &str = "foliage.ground_cover_compact";
pub const MAX_GROUND_COVER_MESHES: usize = 16;            // and mesh types
pub const MAX_GROUND_COVER_MESH_VERTICES: usize = 4096;   // a mesh
pub const MAX_GROUND_COVER_MESH_INDICES: usize = 12288;   // a mesh
pub enum GroundCoverShape { Tuft, Mesh(u16) }             // an index into the feature's meshes
pub struct GroundCoverTypeDraw { /* … */ pub shape: GroundCoverShape }
impl GroundCoverTypeDraw { pub fn mesh(ty: &FoliageType, mesh: u16) -> Self; }
/// One level of detail, in the type's space at scale 1: y up, the ground at y 0.
pub struct GroundCoverMesh { pub positions: Vec<[f32; 3]>, pub normals: Vec<[f32; 3]>,
    pub uv0: Vec<[f32; 2]>, pub colours: Vec<[f32; 4]>, pub indices: Vec<u32> }
impl GroundCoverMesh { pub fn validate(&self) -> Result<(), TerrainError>; }
impl GroundCoverFeature {
    pub fn with_meshes(self, meshes: Vec<GroundCoverMesh>) -> Result<Self, TerrainError>;
}
impl GroundCoverHandle {
    pub fn set_type_material(&self, type_index: u16, material: Option<MaterialId>);
    pub fn type_material(&self, type_index: u16) -> Option<MaterialId>;
    pub fn read_mesh_instances(&self, device: &Device, chunk: GroundCoverChunk)
        -> Option<Vec<(u16, Vec<GroundCoverInstance>)>>;   // by mesh type, sorted
}
pub fn ground_cover_mesh_stage() -> FoliageStage;
```

**Steps.**
1. **Shapes and meshes.** A type's draw entry has a shape: `Tuft` (TERR-09's three blades) or
   `Mesh(i)`, the feature's `i`th mesh. `with_meshes` checks every mesh (whole triangles,
   indices in range, finite, at most 4,096 vertices and 12,288 indices, normals, uvs and colours
   empty or one a vertex) and that every mesh shape names one, at most 16 mesh types, type
   indices below 256. Normals default to up, uvs to 0, colours to white.
2. **The type table.** A mesh type's tuft height is 0, so the tuft stage hides it (as it hides a
   type with no entry); its row 0 holds the mesh's top instead (for the sway), row 3 its class.
   The mesh table (a word a type: its class or none; four a class: first index, index count) and
   the pooled vertices and indices are uploaded once.
3. **Compaction.** For each chunk scattered this frame, one workgroup counts the chunk's mesh
   instances by class in workgroup memory, writes each class's `draw_indirect` arguments (the
   mesh's index count and first index, the count, the first instance in the slot's list) and then
   the list itself (indices into the instance buffer, grouped by class). It runs after the scatter
   in the same submission; with no mesh type nothing is compacted or allocated.
4. **The mesh stage.** `vs_ground_cover_mesh` reads the instance through the list, the index and
   vertex from the pools, turns the mesh by the instance's yaw, scales it by the type's scale range
   and the fade, bends it with the wind by its height over the mesh's top squared (a type whose
   stiffness is infinite stands still), and colours it vertex colour × base-to-tip × the
   instance's tint. It fades, drops out and stops casting by the main eye exactly as tufts do, and
   reads every uniform before its first branch (GEOM-27).
5. **Materials.** A mesh type draws with `set_type_material`'s instance, or the handle's ground
   cover material, or `standard.foliage`. Draws are grouped by material: one pipeline and group 3
   a mesh type and pass, then a `draw_indirect` a chunk in view. A material of another domain
   draws nothing for that type (`ground_cover.unshaded`).
6. **Shadows and culling.** Shadow views draw a mesh type in the chunks within the shadow reach;
   chunk boxes grow by the tallest and widest mesh.

**Tests.** `euc_terrain_render` unit: `a_ground_cover_mesh_is_checked`,
`mesh_types_have_a_class_and_no_tuft`, `the_mesh_stage_reads_its_uniforms_before_branching`, the
shader-layout test covers the compaction and mesh shaders. GPU (any adapter, numbers):
`the_compaction_sorts_each_chunks_mesh_instances_by_type` (every chunk's list for each mesh type
equals the CPU scatter's instances of that type, and the tufts' scatter still equals the CPU's),
`mesh_ground_cover_draws_where_the_scatter_put_it` (a top view: covered pixels lie on CPU
instances of the mesh type, and most instances in view cover a pixel),
`each_mesh_type_draws_with_its_own_material` (red and blue materials on two mesh types; clearing
one falls back), `mesh_ground_cover_casts_shadows_by_its_shadow_mode`. The existing ground-cover
tests pass unchanged in what they assert, and the gate's checksum is unchanged.

**Settings.** None. The ground-cover distance, density and shadow distance apply to meshes as to
tufts.

**Done when.** `cargo test -p euc_terrain -p euc_terrain_render`; `cargo run -p xtask -- ci`.

**Review.** What grows is unchanged (no change in `euc_terrain`; the checksum). No material
module's hash changes (no change in `euc_materials`). Shaders read uniforms before branching. The
compaction is drawing only: the list's order within a type is the GPU's, never read back as a
result.

**Spec.** Task slicing step 10; What to build 8 and 10; "Foliage and scatter" (ground cover).

**Built.** As in Change, API and Tests. Provisional on: TERR-09, TERR-19 and TERR-21
(review). On lavapipe every chunk's compacted list for a mesh type equals the CPU scatter's
instances of that type bit for bit (sorted), the tufts' scatter still equals the CPU's, every
existing ground-cover test passes unchanged in what it asserts, and nothing in `euc_terrain`
changed, so the determinism gate's checksum `(34_471_878_904_926_925, 158_098)` holds. **No
material module's hash changes**: nothing in `euc_materials` changed, and the tuft stage's text
is byte for byte TERR-21's (the mesh stage takes its shared functions out of that text rather
than the two being split). A cooked PSO payload gains two records,
`materials.<m>.foliage.ground_cover_mesh` and `materials.<m>.foliage_shadow.ground_cover_mesh`,
for each Foliage material, only when a game registers the mesh stage. Choices the specs leave
open, made here for a person to confirm:
- **Meshes as data, not assets.** `GroundCoverMesh` is one LOD (positions, normals, uvs, vertex
  colours, a triangle list) handed to `GroundCoverFeature::with_meshes`; a cooked `FallbackMesh`
  maps onto it field for field. Reading geometry's cooked meshes as assets would add an edge from
  `euc_terrain_render` to `euc_geometry_format` (a dev-dependency today) and belongs with the
  plugin that loads ground-cover types from files. At most 16 meshes and mesh types, 4,096
  vertices and 12,288 indices a mesh, type indices below 256.
- **Compaction, not a second scatter.** The scatter is untouched; a compaction pass in the same
  submission (`foliage.ground_cover_compact`, one 256-thread workgroup a chunk scattered that
  frame, counts in workgroup memory) writes each mesh type's list and `draw_indirect` arguments.
  It costs a list of a slot's capacity (61 KB a chunk slot) and 256 bytes of arguments a slot,
  allocated only when a feature has mesh types; with none, nothing is compacted or allocated and
  the feature behaves as TERR-21's.
- **Vertex pulling.** The mesh stage reads the instance through the list and the vertex through
  the pooled index buffer from storage buffers, the draw's first vertex being the mesh's first
  index, so one pipeline a material draws every mesh and `draw_indirect` suffices (no indexed
  indirect draw, no vertex buffers).
- **Tufts unchanged.** Tufts still draw a chunk's whole slot and hide what is not a tuft (a mesh
  type has tuft height 0), so their pixels are TERR-21's; mesh instances cost the tuft draw a
  hidden vertex shader run of 45 vertices each. Moving tufts onto the compacted lists too (and
  with that per-type tuft materials) is left for when the budget run asks for it.
- **Materials per mesh type**: `set_type_material`, else the handle's ground-cover material,
  else `standard.foliage`. A material of another domain draws nothing for that type
  (`ground_cover.unshaded`).
- **How a mesh is placed and moves**: upright at the instance (no alignment to the ground), turned
  by its yaw, scaled by the type's scale range and the fade; bent by the wind by its height over
  the mesh's top squared, so the ground stays put; an infinite stiffness holds a stone still.
  Colour is vertex colour × base-to-tip colour × the instance's tint. Fade, drop-out and shadow
  reach are the tufts'. Chunk boxes grow by the widest mesh.

Still open:
- Person check (delegated, Decision Maker, 2026-12-08): decided, reviews/done-sweep/batch41-ruling-a.md P4. Person check: the mesh path as an interface: `GroundCoverMesh`'s limits, the data-not-asset
  choice, per-type materials for meshes only, tufts left on the whole slot.
- (Carried to VER-20, batch41-ruling-a.md P2; needs TERR-35 for the mesh case.) Person check: the ground-cover budget with mesh types (the compaction counts under
  `foliage.scatter`, the mesh draws under `foliage.ground_cover`) on reference hardware: not
  measured; `bench_ground_cover` has no mesh type yet.
- (Carried to VER-23, batch41-ruling-a.md P1.) Person check: a look at lit, shadowed mesh ground cover in wind on real hardware (no golden
  added).
- Not built: mesh LODs, meshes from cooked geometry assets, alignment to the ground's normal.
- (Delegated, Decision Maker, 2026-12-08: moot: the full ci at 356e91b5 ran cargo-deny and Miri, and the marking records the status.) The `eucalyptus` MCP server does not connect in this container, so the board was not updated.
  cargo-deny and Miri are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-a.md` row 6; record `reviews/done-sweep/TERR-22.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`. Carried to VER-20 and VER-23: see its Person-check lines.

### TERR-44 Tree and rock colliders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-03, TERR-08, TERR-10 | review |

**Goal.** Trees and rocks are solid. While a cell is active, each of its instances whose type has a shape is in the
session's `PhysicsWorld`, where it is drawn, at its scale and turn. A hit says which tree it met. A felled tree is out
of the way in the tick it is removed, and stays out when its cell or a save loads again.

**Read first.** `reviews/next4-ruling.md`. In `euc_terrain`: `src/collider.rs`, `src/payload.rs`,
`src/foliage_removal.rs`. In `euc_physics`: `src/static_batch.rs`, `replace_statics_with_compounds` in
`src/world/bulk.rs`. In `euc_physics_format`: `StaticBatchData`, `ConvexHull`. TERR-03, TERR-10 and PHYS-56 in the build
specs. `euc_terrain_cook/tests/colliders.rs` and `tests/foliage_removal.rs`.

**Change.**

| File | What |
|---|---|
| `euc_terrain/src/prepare.rs` (new, feature `physics`) | `Slot`, `Batch`, `pool`, `free` and the spawn, moved out of `collider.rs` for the two that use them |
| `euc_terrain/src/collider.rs` | Uses it. `TerrainColliders::with_foliage` |
| `euc_terrain/src/foliage_collider.rs` (new, feature `physics`) | `FoliageShape`, `FoliageColliders`, `StreamedFoliage`, the cell's batch, taking parts out |
| `euc_terrain/src/payload.rs` | `FoliageKind` drives it. A staged list knows its data layer |
| `euc_terrain/src/foliage_removal.rs` | Both functions also take the parts out |
| `euc_terrain/src/types.rs`, `src/lib.rs` | `TerrainError::BadFoliageCollider(String)`, exports, the crate's text |
| `euc_terrain/tests/foliage_colliders.rs` (new) | Shapes, scales, hits |
| `euc_terrain_cook/tests/foliage_colliders.rs` (new) | Cells, layers, removal, saves, the forest, the measurement |
| `docs/guide/ground-3d.md` (new), `docs/guide/README.md` | How to stand on streamed ground, trees and rocks |

**API.**

```rust
// euc_terrain, feature `physics`

/// The solid part of one foliage type, at scale 1, in the instance's own frame: its foot at the origin, y up.
#[derive(Clone, Debug, PartialEq)]
pub enum FoliageShape {
    /// A capsule from the foot up to `height_m`. Its lower round end is under the ground.
    Trunk { radius_m: f32, height_m: f32 },
    /// A ball whose middle is `middle_m` above the foot.
    Ball { radius_m: f32, middle_m: f32 },
    /// A convex hull.
    Hull(Arc<ConvexHull>),
}
impl FoliageShape {
    /// The hull in a cooked `.mphys`. Refuses every other kind of shape.
    pub fn hull(mphys: &[u8]) -> Result<FoliageShape, TerrainError>;
}

/// Which foliage types are solid, and how. Fixed when the `"foliage"` kind is registered.
#[derive(Clone, Debug, Default)]
pub struct FoliageColliders { /* private */ }
impl FoliageColliders {
    pub fn new() -> FoliageColliders;
    /// Gives the type `id` (`FoliageType::id`) a shape. Refuses a shape that cannot be, and a type that has one.
    pub fn with_shape(self, id: u16, shape: FoliageShape, material: PhysicsMaterialId)
        -> Result<Self, TerrainError>;
    /// The collision layer of all of them: 0 unless set.
    #[must_use]
    pub fn on_layer(self, layer: CollisionLayer) -> Self;
    /// The `user_tag` of every hit on them: 0 unless set.
    #[must_use]
    pub fn with_user_tag(self, tag: u32) -> Self;
    /// Holds the shapes against the world's types: see step 3.
    pub fn check(&self, types: &[FoliageType]) -> Result<(), TerrainError>;
}

impl TerrainColliders {
    /// Trees and rocks too. `register_payload_kinds_with_colliders` hands them to the `"foliage"` kind.
    #[must_use]
    pub fn with_foliage(self, foliage: FoliageColliders) -> Self;
}
impl FoliageKind {
    /// For a game that registers the kinds one by one.
    #[must_use]
    pub fn with_colliders(self, grid: GridDesc, colliders: FoliageColliders) -> FoliageKind;
}

/// The resource that says which trees and rocks are in physics.
#[derive(Debug, Default)]
pub struct StreamedFoliage { /* private */ }
impl StreamedFoliage {
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_;     // ascending
    pub fn batch(&self, cell: CellId) -> Option<StaticBatchId>;
    /// The tree or rock that a query hit names by its `body` and `part`. `None` for anything else.
    pub fn instance_of(&self, body: BodyHandle, part: u32) -> Option<FoliageInstanceId>;
    pub fn memory_bytes(&self) -> usize;
    /// Batches and instances that did not go in, and parts that did not come out, each logged with why.
    pub fn refused(&self) -> u64;
}
```

**Steps.**

1. *Move, alone, as the first commit.* The job half of `collider.rs` into `prepare.rs`. The ground's tests pass
   unchanged, and its job keeps its name.
2. *Shapes.* `with_shape` refuses a size that is not finite or not above 0, a trunk no taller than its radius, a
   negative `middle_m`, and a hull that the format refuses. For the last, encode it and decode it with
   `CookedShapeRef::decode`; no check of its own.
3. *`check`.* Refuses, by the type's name: a `Persistent` type that is `Solid` and has no shape; a shape for a type that
   is `Soft`, `None`, `GroundCover` or not in the table; a hull that is over `MAX_HULL_HALF_EXTENT_M` at the top of the
   type's `scale_range`. It is the game's to call. The kind has no table, so it cannot.
4. *The cell's parts.* From the staged list, in its order: each instance whose type has a shape. The tick thread copies
   those instances and nothing else. Beside the batch keep each part's index in the list, ascending. A cell with none
   starts no job and has no batch, and needs no `PhysicsWorld`.
5. *The batch*, in the job. Origin: the cell's middle at height 0, which is what an instance's offset counts from. A
   part: `offset`, `rotation()`, the type's material, the layer and the tag. With `s = scale()`:
   - `Trunk`: a capsule of radius `r·s` with its straight part from the foot to `(height − r)·s`. So `half_height` is
     `(height − r)·s / 2`, and the middle is as far up the instance's own axis.
   - `Ball`: radius `radius·s`, its middle `middle·s` up the same axis.
   - `Hull`: each point times `s`, encoded once for each type and scale code in the cell.

   An instance whose hull is too large at its scale is left out, logged with its type and index, and counted. Then
   `prepare` with the region grid, or `prepare_at` the world's origin, as for the ground, and `destructible()`.
6. *Life of the cell*, as `TerrainTileKind` has it: a job that starts last in `on_loaded_staged`; `staged_ready`; in
   `on_activate` the list first, then the batch, then the removals; `on_deactivate`; `on_unloaded` cancels. A missing
   `PhysicsWorld` fails a cell that has parts, and says so. A batch that physics refuses is logged and counted, and the
   trees stay as they are today.
7. *Data layers.* Keep the layer beside the staged list, and copy what the tile kind does: a layer goes live with its
   own list only, one given up before that is dropped with its batch, and the heap charge is the resident list's again.
   A layer's list that did go live stays until the cell goes, as now.
8. *Removal.* In `remove_foliage` and `apply_foliage_removals`, note which indices the key names that are not removed
   yet, before `mark_removed`. Then take their parts out in **one** call to `replace_statics_with_compounds`, with no
   children. Find a part by binary search in step 4's list. An instance with no part is fine. If physics refuses, log it
   and count it; the removal stands.
9. *`instance_of`.* A map from the batch's body to its cell; then step 4's list. It answers for a removed instance too,
   since a hit may be a tick old.
10. *Docs*, below.

**Tests.** Seeded. *By hand*: make the change, see it fail, put it back, and say so in the PR.

| Test | Shows | Control |
|---|---|---|
| `a_trunk_stands_where_it_grows` | 200 trunks of random place, lean and scale. Level rays at half height, across each one's axis, hit at the radius times the scale, within 1 mm | *By hand*: leave out the scale; leave out the turn. Both fail |
| `a_trunk_has_its_height` | A ray down the axis hits at the height times the scale, within 1 mm. Nothing is hit just above. The foot's round end is under the origin | *By hand*: middle at half the height |
| `a_ball_and_a_hull_have_their_scale` | A ball, and a hull that is not the same on any two sides, at 5 scales and turned: 100 rays each, against the test's own ray and plane sums, within 1 mm | The hull turned the other way fails |
| `hulls_of_one_scale_are_shared` | 300 rocks in 4 scale codes put 4 shapes in the batch. Count on the data, before it is prepared | - |
| `shapes_that_cannot_be_are_refused` | Each refusal of steps 2 and 3, by the type's name | A right table passes |
| `a_hit_names_its_tree` | Rays, a ball's sweep and an overlap in a cell of 500, with bushes between so that part and index differ: the right `FoliageInstanceId`. A hit on the ground, and on a loose body, gives `None` | *By hand*: return the part as the index |
| `trees_come_and_go_with_their_cell` | With 0 and 2 workers: no hit before the cell is `Active`, a hit in the tick it is, none after. The physics state hash is then the one from before. Equal hits in both runs | - |
| `a_felled_tree_is_out_in_the_same_tick` | Hit, `instance_of`, `removal`, `remove_foliage`: the same ray goes through at once, and hits the tree behind. The neighbours stay. A ball that leans on the tree falls. Same with 40 felled in one tick | The tree that was not felled still stops the ray |
| `a_felled_tree_is_out_when_its_cell_loads_again`, `..._and_from_a_save` | Out in the tick the cell is `Active`, and so after a re-cook that renumbers the list | *By hand*: no taking out in `apply_foliage_removals` |
| `who_joins_late_has_the_same_handles` | One world fells three trees live. Another loads the cell with the three recorded. Equal body, equal parts on 200 hits | *By hand*: prepare without the felled ones (D4) |
| `a_layers_trees_replace_the_base` | As the ground's test of layers: one batch after the switch, and none when the cell goes. A layer given up while its job waits leaves the base's | - |
| `a_cell_without_a_physics_world_fails` | It says why. A cell with bushes only loads. Without colliders all is as today | - |
| `unloading_while_the_job_waits_leaves_nothing` | As the ground's | - |
| `a_walker_and_a_car_stop_at_a_tree` | A character that walks at a trunk stays outside it, and slides past when it comes off the middle. A dynamic box at 20 m/s does not pass through | The same runs with no colliders go through |
| `the_forest_is_solid` | `forest_dense(3)`: every conifer, broadleaf and rock of the middle cell is hit from above. Bushes and ferns are not | - |

Fast things and thin trunks: if the box at 20 m/s goes through a trunk of 0.2 m, that is the step's limit and not this
package's. Say at which speed, and turn on continuous detection for the test's body.

**Bench.** No new row, no baseline changed. `bench_tile_activation` does not move. `measure_foliage_colliders` (ignored,
release, with `bench::exclusive()`) prints, for the middle cell of `forest_dense(3)` with a hull of 20 points for the
rocks:

| Figure | Tell me if over |
|---|---|
| Parts and distinct shapes in the cell | no limit; I expect 600 to 1,500 parts |
| The job: making and preparing the batch | 3 ms |
| The tick thread at load: the scan and the copy | 0.05 ms |
| The tick thread at activation: the insert | 0.1 ms |
| One tree felled; and a cell that loads with 100 felled ones | 0.1 ms; 1 ms |
| Memory of the batch | 2 MB |
| A step of 100 awake boxes on 25 such cells, with and without the trees and with no box near one | 10 % more |

These limits are my estimates, from 3 ms to prepare and 0.036 ms to insert 5,000 parts. Over one of them: send the
number before you make anything faster. The 100 felled ones may be slow in the search by key, which is there today. If
so, one pass over the list for all keys is in this package.

**Settings.** None. **Goldens.** None. If one moves, stop.

**Done when.**
- `cargo test -p euc_terrain -p euc_terrain_cook -p euc_physics -p euc_world_physics`.
- `cargo check -p euc_terrain`, and `cargo tree -p euc_terrain -e normal` shows no `rapier3d`.
- The measurement is in **Built**, and each control by hand failed as told.
- `cargo run -p xtask -- ci --affected --test-jobs 4`, and before it `check-code-pins` and `check-feature-tests`.

**Review.** The Decision Maker, with the table of figures. I will look at: that the tick thread does nothing that grows
with the parts but the copy; that the first commit only moves code; that no path marks an instance removed through these
two functions and leaves its part; and that the default build of `euc_terrain` names no physics.

**Not in it.** The tree that falls over: a body the game makes from the instance's place, turn and scale. Bushes that
slow. Crowns and branches. Trees in the navmesh (TERR-45). Trees past the active cells. The hull of a rock cooked from
its mesh by the engine. A `foliage.remove` tool. Traffic cars, which follow their lane and meet nothing.

**Limits to write down.**
- A type without a shape is not solid, and nothing says so at run time. Call `check` in a test or at start.
- Only a removal through `remove_foliage`, or one that is recorded when the cell loads, takes the collider out.
  `FoliageInstances::mark_removed` and `insert` change the list alone.
- A crash into a tree raises no `CollisionEvent`: those need an entity on both sides, as for all static batches.
- Characters on a navmesh do not know of trees, and walk up to them.
- All peers register the same shapes. The engine does not compare them.
- A full `PhysicsWorld::restore` to before a cell came, or before a tree fell, leaves the two out of step.
- A shape is as large as the game says. Nothing compares it with the drawn mesh.

**Spec.** Terrain-foliage: "Collision, nav and surface exports", the API sketch, the physics row of Integration points,
Task slicing.

**Built (review).** `measure_foliage_colliders`, medians in release on a 4-core container. The middle cell of
`forest_dense(3)` has 79 solid instances, not the 600 to 1,500 that the ruling expected, so two more cells have 1,500 of
them each (900 trunks, 600 rocks of 20 points) among 8,108 bushes and ferns: one with 16 sizes of rock, one with the 75
from scale 0.4 to 2.0.

| Figure | Limit | `forest_dense(3)` | 1,500, 16 sizes | 1,500, 75 sizes |
|---|---|---|---|---|
| Parts, distinct hulls | | 79, 34 | 1,500, 16 | 1,500, 75 |
| The job | 3 ms | 1.88 ms | **4.31 ms** | **7.09 ms** |
| Tick thread at load: scan and copy | 0.05 ms | 0.009 ms | 0.016 ms | 0.017 ms |
| Tick thread at activation: the insert | 0.1 ms | 0.018 ms | 0.053 ms | 0.071 ms |
| One tree felled (without colliders) | 0.1 ms | 0.044 ms (0.023) | 0.090 ms (0.029) | 0.098 ms (0.026) |
| Activation with about 100 felled (without colliders) | 1 ms | 0.18 ms (0.10), 78 felled | **1.50 ms** (0.13) | **1.58 ms** (0.13) |
| Memory of the batch | 2 MB | 121 KB | 855 KB | 989 KB |

A step of 100 awake boxes on 25 cells takes 0.263 ms, and 0.273 ms (4 % more) with 1,500 parts in each cell.

The figures in bold are misses, recorded and accepted for cells about 19 times as thick as the dense forest
(`reviews/terr44-review.md`). They miss rows of the world-partition spec too, which hold for all cells of a tick
together: decode jobs, 4 ms of worker time; activation on the main thread, 1.0 ms. Nearly all of both is physics' own
preparing and cutting of a batch, which this package does not change: PHYS-86. Each size of a hull costs a cell about
0.05 ms. The reference machine has measured none of this.

Where it differs from the text above, or adds to it:
- **`euc_terrain` exports `ConvexHull`,** so that a game can write a hull out without a crate of its own for it.
- **A batch that physics cannot prepare** is logged and counted like one it does not take in, and the cell goes live
  without it. The ground's fails its cell.
- **Removals are one pass over the list** for all of a cell's keys, which also gives the indices to take out.
- **A list that a tool puts in** (`FoliageInstances::insert`) is not the one its cell's batch was made from. A removal
  then takes no part out, since the numbers may name other trees; it is logged and counted.
- **A data layer's list with nothing solid** in it takes the old list's colliders away when it goes live.
- **The world's scale range** is not all that an instance can have: a placement by hand may be larger, and a hull that
  is then over physics' largest is left out alone.

**Checked by hand**, each put back after it failed: no scale and no turn (`a_trunk_stands_where_it_grows`), the
middle at half the height (`a_trunk_has_its_height`), the part given as the index (`a_hit_names_its_tree`), nothing
taken out at load (both `a_felled_tree_is_out_when_its_cell_loads_...`), prepared without the felled ones
(`who_joins_late_has_the_same_handles`), a layer that takes any staged list
(`a_layers_list_and_its_colliders_go_live_together`), and no look at which list it is
(`a_list_put_in_by_a_tool_does_not_fell_the_old_ones_trees`). The box at 20 m/s stops at a trunk of 0.3 m with the
default continuous detection.

### TERR-45 Trees and rocks in the navmesh

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | TERR-44, TERR-11, NAV-05, NAV-30 | review |

**Goal.** A path goes round trunks and boulders. The bake cuts out what a solid instance stands on, from the shapes
that physics has. In a level with a `TileCache`, a tree that falls gives its ground back.

**Read first.** `reviews/terr45-ruling.md`. In `euc_nav_build`: `src/raster.rs` (`carve`, `Compact`), `src/cache.rs`,
`src/source.rs`, `src/links.rs` (`blocked`, `climbs`), `voxelise` and `build_tile` in `src/lib.rs`. In `euc_terrain`:
`src/foliage_collider.rs`, `src/nav.rs`. `euc_terrain_cook/tests/nav_export.rs` and `tests/foliage_colliders.rs`.
`NavCellLayout::bake_bounds` in `euc_nav_world`.

**Change.**

| File | What |
|---|---|
| `euc_nav_build/src/lib.rs` | `Obstacle::Turned`, `NavInput::obstacles` and its check, carving in `bake_tile`, `bake_level` and `bake_block` |
| `euc_nav_build/src/source.rs` | `NavGeometrySource::obstacles`, for `NavInput` and for `Vec<Obstacle>`; `gather` collects them |
| `euc_nav_build/src/raster.rs` | `carve` walks only the columns that an obstacle covers, and knows `Turned` |
| `euc_nav_build/src/links.rs` | Baked obstacles block every link |
| `euc_nav_build/src/cache.rs` | Baked obstacles have ids; obstacles by tile |
| `euc_terrain/src/foliage_nav.rs` (new, feature `physics`) | `FoliageFootprint`, `FoliageColliders::footprints` |
| `euc_nav_build/tests/obstacles.rs` (new) | The bake, the links, the cache |
| `euc_terrain_cook/tests/foliage_nav.rs` (new) | Terrain, trees and nav together; two cells; the measurement |
| `docs/guide/ground-3d.md`, `docs/guide/navigation-3d.md` | See The rest |

**API.**

    // euc_nav_build

    pub enum Obstacle {
        Cylinder { .. },   // as it is
        Box { .. },        // as it is
        /// A box turned about up. `center` is the middle of its base. Its own x axis points along
        /// `(cos yaw, 0, -sin yaw)`, so a yaw of 0 is along the axes.
        Turned { center: Vec3, half_x: f32, half_z: f32, yaw_rad: f32, height: f32 },
    }

    pub struct NavInput {
        // ...
        /// What stands on the ground and is not ground: trees, rocks, posts. The bake cuts them
        /// out, grown by the agent's radius, and no automatic link crosses them.
        pub obstacles: Vec<Obstacle>,
    }

    pub trait NavGeometrySource {
        // ...
        /// Appends the obstacles that touch `bounds`. Sources without any add none.
        fn obstacles(&self, _bounds: Aabb, _out: &mut Vec<Obstacle>) {}
    }
    impl NavGeometrySource for Vec<Obstacle> { /* obstacles only */ }

    impl TileCache {
        /// The id of `NavInput::obstacles[index]`, to take it out when it falls. `None` past the
        /// input's end, or once it was removed.
        pub fn baked_obstacle(&self, index: usize) -> Option<ObstacleId>;
    }

    // euc_terrain, feature `physics`

    /// Who the footprints are for: the step and height of the agent that the bake is for.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct FoliageNavAgent { pub step_m: f32, pub height_m: f32 }

    /// What one solid instance blocks, for the navmesh builder.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct FoliageFootprint {
        /// The instance's place in its cell's list ([`FoliageInstanceId::index`]).
        pub index: u32,
        /// The middle of the outline, at the lowest point of the solid part.
        pub base: WorldPos,
        pub outline: FootprintOutline,
        /// From `base` to the top.
        pub height_m: f32,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum FootprintOutline {
        Round { radius_m: f32 },
        /// Turned about up; its own x axis points along `(cos yaw, 0, -sin yaw)`.
        Box { half_x_m: f32, half_z_m: f32, yaw_rad: f32 },
    }

    impl FoliageColliders {
        /// What `trees` of `cell` block, in the order given. Types without a shape block nothing,
        /// and neither does what the agent steps over.
        pub fn footprints<'a>(
            &self,
            grid: &GridDesc,
            cell: CellId,
            trees: impl IntoIterator<Item = (u32, &'a FoliageInstance)>,
            agent: &FoliageNavAgent,
        ) -> Vec<FoliageFootprint>;
    }

`trees` fits both `(0..).zip(&data.instances)` in a cook and `FoliageInstances::live(cell)` in a running game.

**Steps.**

1. **The least that can be measured.** `NavInput::obstacles`, the carving in the three offline bakes, `carve` by
   columns, `footprints`, and `measure_trees_in_the_navmesh`. Send the figures. **If a limit under Measurement is
   missed, stop there.**
2. **Carving.** After `erode` and `mark_volumes`, per tile, the obstacles that reach the tile and its border.
   `voxelise` stays as it is and returns the grid from before. The offline bakes carve it and give no tile when
   nothing in the interior is left.
3. **`carve`.** From the obstacle's extent and the radius, the range of columns; then the same test as now on their
   cells. `Turned`: the distance from the cell's middle to the box is at most the radius, so its corners are round.
   `Cylinder` and `Box` keep their tests to the letter. Sines from `euc_math::det`.
4. **The check.** Every number is finite, and no size is below 0 (for `Box`, `max` is not below `min`). Else
   `NavError::BadGeometry` names the obstacle's index.
5. **Links.** Before the link pass, the columns under each baked obstacle, not grown, get a solid from its base with
   no upper end. Only the bake with `auto` does this. Obstacles that a game adds while it runs change no link, as
   today.
6. **`TileCache::build`.** The cache keeps the grid from before the carving, and builds the tile from a carved copy.
   Baked obstacles get the first ids, in the input's order. A tile that they cover whole stays in the cache and gives
   an empty tile, as a rebuild does today.
7. **Obstacles by tile.** A map from a tile to the ids that reach it, kept by add, remove and move. `rebuild` reads it
   and no longer walks all obstacles. `tiles_over` works out its range of tiles instead of asking each.
8. **`footprints`.** All sizes times the instance's scale, turned by its rotation, from the cell's middle at height 0:
   - *Trunk:* the axis from the foot, `height_m - radius_m` long, cut where it passes `agent.height_m` above the foot.
     The circle's middle is half way along that, seen from above. Its radius is the trunk's and half the length seen
     from above.
   - *Ball:* its middle and radius.
   - *Hull:* the box, along the instance's own x axis seen from above, that holds all points. If that axis is steeper
     than 80 degrees, its z axis.
   - The base is the lowest point of the solid part, the top is the highest.
   - Left out: no shape for the type; top at most `step_m` above the foot; base more than `height_m` above the foot.
9. **Tests, texts, the wider checks.**

**Tests.**

| Test | What must hold | By hand, must fail |
|---|---|---|
| `a_baked_cylinder_is_a_hole` | No mesh within the obstacle's radius. Walkable at the radius, the agent's and 0.35 m. A path across is longer than the straight line | Do not carve |
| `a_turned_box_blocks_what_it_covers` | 6 by 1 m at 30 degrees: closed along it, open 1.5 m beside its middle. The same at -30 degrees is another hole | Turn the other way |
| `carve_by_columns_is_carve_by_cells` | 500 random obstacles of the three kinds, some half outside: the same cells as the plain loop, which the test holds | One column too few |
| `the_same_bytes_without_obstacles` | `encode_tiles` of a test map before and after an empty list is gathered; no golden moves | - |
| `a_bad_obstacle_is_refused` | NaN, a radius below 0, `max` below `min`: `BadGeometry` with the index | Skip the check |
| `no_link_crosses_a_baked_obstacle` | Drops, jumps, mantles and climbs on, a row of 3 m trunks on flat ground: no automatic link. A real gap beside them has its jump | Leave out step 5 |
| `a_baked_obstacle_goes_and_comes_back` | `remove_obstacle(baked_obstacle(i))` and `update`: the ground is walkable. `add_obstacle` with the same: a hole again. The others stay | Keep the carved grid in the cache |
| `a_covered_tile_comes_back` | A box over a whole tile and its border: nothing to stand on. Removed: the tile is joined to its neighbours | Leave the tile out of the cache |
| `a_cache_and_a_bake_agree` | `TileCache::build` and `bake_level` with obstacles give the same tiles | Carve only one of them |
| `only_its_tiles_are_rebuilt` | 4,000 obstacles over 8 by 8 tiles, one removed: only the tiles it reaches are rebuilt. Moving one across a tile's edge too | Do not take the old tile's entry out |
| `footprints_hold_the_shapes` | Trunk, ball and hull at scales 0.4, 1 and 2, upright and leaning 20 degrees: points on the solid part, from the foot to the agent's height, are inside the outline | Leave out the scale; leave out the turn |
| `what_one_steps_over_is_left_out` | A ball whose top is 0.35 m up blocks nothing for a step of 0.4 and blocks for 0.3. Bushes block nothing | Leave out the rule |
| `a_path_goes_round_the_trees` | The forest's middle cell with its terrain, one tile of the thick cell: 200 paths, no point of any inside a solid part, none lost that exists without trees and does not end in a hole | Pass no footprints |
| `two_cells_agree_on_a_boulder` | A boulder on the edge of two cells, each baked with `bake_block` from its own corner with both lists: the hole is whole, a path passes it across the edge, and the edges of both tiles join | Give each cell only its own list |
| `a_felled_tree_opens_the_way` | A fence of trunks across a level: no path. `remove_foliage` for one, its id out of the cache: a path through the gap | Skip `update` |

Tests build at most one thick tile. The rest is in the measurement.

**Measurement.** `measure_trees_in_the_navmesh` in `euc_terrain_cook/tests/foliage_nav.rs`, ignored, `--release`,
alone. One cell of 128 m, tiles of 32 m, the default agent and config, the same ground each time:

| Cell | Solid |
|---|---|
| Empty | 0 |
| Forest | The middle cell of `forest_dense(3)`: 79 |
| Thick | TERR-44's `thick`, 1,500 |
| Thicker | The same, at 1.8 m by 1.8 m, as many as fit |

For each: tiles, polygons, vertices, split regions and dropped contours; bytes for the mean tile, the largest and the
cell; time of the bake per tile, and of the carving alone; time to take one tree out of a `TileCache` and update;
1,000 paths across: found, mean time, nodes; 200 agents of a `Crowd` with one target on the far side: time of a step,
ticks until the flow field covers all of them, ticks until 95 % arrive, and how many ever stood inside a solid part.

| Limit | Where from |
|---|---|
| Dropped contours: 0, everywhere | A dropped contour is floor that is missing |
| Forest: at most 40 KB for the mean tile and 0.6 MB for the cell | The navigation spec's row for a dense city |
| Thick and thicker: at most 120 KB for the mean tile and 2 MB for the cell | An estimate of the ruling's |
| Bake of a thick tile: at most 3 times the empty one | An estimate of the ruling's |
| Agents inside a solid part: 0 | |
| 95 % arrive in at most twice the ticks of the empty cell | An estimate of the ruling's |

The rest has no limit. Write all of it under **Built**. The time of a rebuild in the thick cell stands beside the
spec's row of 1 ms for one tile; a miss is recorded there, not repaired here.

**Settings.** None. The step and the height are the agent's.

**Goldens.** None new, none changed.

**The rest.**
- `docs/guide/ground-3d.md`: a section "Keep characters off the trees", with the join written out: footprints,
  `Obstacle`, `gather`, `bake_block`. The lists of the eight neighbours go in too. "Good to know" and "Not built yet"
  lose their lines on TERR-45 and get: a felled tree leaves its hole in a streamed world (NAV-29). "Changing a shape
  cooks nothing again" gets: but bake the navmesh again. A data layer with trees of its own needs nav tiles of its
  own.
- `docs/guide/navigation-3d.md`: a row for what stands still and may fall (`NavInput::obstacles`, `baked_obstacle`),
  and `Obstacle::Turned` for a cart at an angle. With `PhysicsSource`: either the trees in physics or footprints, not
  both, and only footprints can fall.
- Both module specs: Implementation status, and the terrain spec's list of what is missing. Both rows in `progress.md`.

**Limits.**
- Nobody walks on a boulder on the mesh. For one that is a hill, use a mesh collider and `PhysicsSource`.
- A hull blocks the box around it, at the width of its widest part.
- A path passes a trunk with about 0.1 m to spare at worst: the edge of a navmesh is that exact, at walls too.
- Automatic links do not change when a tree falls.
- One set of footprints for each agent, as with the bake.

**Not in it.** Streamed tiles while the game runs (NAV-29). Trees that grow back in `FoliageInstances`. Bushes that
cost more to walk through. A command that cooks a world's nav. Trees in flight volumes, traffic lanes or pavements.
New settings for the bake.

**Done when.** Every test holds and every control by hand has failed once; the measurement is in **Built** and inside
its limits; no golden moved; the texts are right; `cargo run -p xtask -- ci --affected --test-jobs 4` passes.

**Review.** To the Decision Maker, with the figures, the list of controls, and what is different from this text.

**If it grows past an M.** Steps 6 and 7 with their tests go to a package of their own. Then the offline bake has
trees, and `TileCache::build` refuses a `NavInput` with obstacles by name rather than leaving them out.

**Built, and what differs.** As written, with these differences:

- *A leaning trunk* is cut where the last of its underside passes the agent's head, `agent.height_m + radius_m` times the
  sine of the lean, and not where its axis does.
- *Links* are walled off in every column that an outline touches, half a column's diagonal round it, so that a thin
  post stands in one at least. By the review the wall ends at what is over the obstacle, so a trunk under a deck leaves
  the deck's links alone.
- *Places.* `baked_obstacle` counts in the input that was built from, after `gather`. The guide sets the obstacles after
  it.
- *Arrival* in the measurement is within 6 m of the goal, and whoever arrives is taken out: the packing round a goal is
  not what is measured. A fifth cell has the thick one's trees at full size.
- `carve_by_columns_is_carve_by_cells` is in `src/raster.rs`, since `carve` is not public.
- *One control shows nothing.* An obstacle's id left with a tile it has moved from costs a look at each rebuild and
  changes no tile, since the carving goes by where the obstacle is. All others have failed by hand: no carving, the
  turn the other way, one column too few, no check, a bad obstacle dropped by `gather`, no wall for links, the carved
  grid kept in the cache, a covered tile left out, a cache that does not carve, a move that forgets the old tile; no
  scale, no turn, no rule for the step or the head, no footprints, a cell with its own list only, no `update`.
- *Physics and floor inside.* A solid box 3 m high that stands on the ground, baked as triangles, leaves no floor inside
  it. One of 2 to 4 m a side whose underside is 0.05 to 0.6 m below the ground does leave an island inside, as
  rocks usually would (NAV-34; older than this package). Obstacles leave none.

`measure_trees_in_the_navmesh` on the 4-core container, 2026-12-29, with NAV-30's crowd:

| Cell | Solid, obstacles | Mean tile, largest, cell | Bake of a tile | One felled, a tile | 1,000 paths: found, mean, times straight | Crowd: a step, 95 % there |
|---|---|---|---|---|---|---|
| Empty | 0, 0 | 2.4 KB, 2.4 KB, 0.04 MB | 39 ms | | all, 0.006 ms, 1.00 | 0.41 ms, 2,169 ticks |
| Forest | 79, 77 | 7.7, 11.1, 0.12 | 27 | 11.1 ms | all, 0.05 ms, 1.03 | 0.42, 2,586 |
| Thick | 1,500, 1,085 | 26.9, 35.9, 0.43 | 22 | 4.8 | all, 0.37 ms, 1.04 | 0.49, 2,590 |
| Thicker | 4,900, 3,550 | 78.5, 89.5, 1.26 | 25 | 7.8 | all, 1.25 ms, 1.04 | 0.63, 3,430 |
| Thick, full size | 1,500, 1,500 | 36.1, 46.3, 0.58 | 21 | 5.6 | all, 0.58 ms, 1.06 | 0.54, 3,125 |

The carving was not timed alone: a tile with trees bakes faster than an empty one. No contour was dropped, no path
and no agent was ever inside a solid part, and the flow field covered all 200 agents
after 18 ticks at most. Every limit holds. A felled tree misses the spec's row of 1 ms for a tile, as every obstacle
does at the default 32 m and 0.15 m (NAV-31).
