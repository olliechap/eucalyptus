# World partition build spec (`euc_world`)

| | |
|---|---|
| Module spec | [world/world-partition.md](../../modules/world/world-partition.md) |
| Crates | `euc_world`, `euc_world_cook` |
| Level now | interiors and portals (WPART-15, done); the cell grid, the manifest, the cell state machine, the planner and look-ahead and activation (WPART-01 to WPART-06, done); the spatial index and queries (WPART-12, done); data layers and level instances (WPART-10 and WPART-11, done); persistence hooks (WPART-13, done); HLOD proxies as merged meshes and impostor placements, cached per cell (WPART-08, WPART-19 and WPART-20, done) |
| Next level | v1 (P4), interiors and in-house index (P5), batched server membership (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

The cell grid is built (WPART-01, done): `GridDesc`, `CellId`, cell bounds, loose assignment and
the cook's `assign_objects`, with the plain-data types of the API sketch. So is the world manifest
(WPART-02, done): `WorldManifest` reads it and `ManifestBuilder` writes it. The cell state machine
(WPART-03, done) runs on a scripted IO and a fake activator, and the planner (WPART-04, done)
drives it from streaming sources, looking ahead of moving ones (WPART-05, done). Activation (WPART-06, done) spawns a
cell's entities a slice at a time and runs other modules' payload kinds; `WorldPartition` ties the
three together. Data layers (WPART-10, done) have three states, conditions and an override
order, and switch on active cells as a diff. Level instances (WPART-11, done) place a level
cooked once many times, with derived guids, transforms and overrides. Persistence hooks (WPART-13,
review) keep what the player changed in a cell as a `CellDelta` of reflection patches, captured as
the cell unloads and applied as it loads; the save system's side is GAME-45. The spatial index is built too
(WPART-12, done): `SpatialIndex`, an in-house loose quadtree of entity bounds, and the
`SpatialQuery` trait over it; nothing feeds it from the ECS yet. The cook builds HLOD proxies
(WPART-08, done): `build_hlod` merges the content below every cell at level 1 and above into
one cooked mesh within a triangle budget, with a descriptor (`HlodDesc`), and lists both in the
manifest. `HlodCooker` (WPART-19, done) cooks the same proxies through the derived-data
cache, one step per proxy, so an edit rebuilds only the proxies above it. From level 2 up an object
with an impostor asset is placed in the descriptor, not merged (WPART-20, done); geometry's
baker (GEOM-05, done) makes that asset, and nothing in this cook calls it yet. With
`HlodSettings::atlas_px` above 0 (`world.hlod_atlas_px`, 512 by default and read by
`eucalyptus-cook world hlod` since WPART-45, review)
the cook merges a proxy's materials before simplifying and bakes it a CPU material
atlas (albedo, normal, orm, emissive; `MHLD` v3, the `hlod_atlas` payload in `MHAT`), which the
runtime reads with the proxy (WPART-16, done) and `euc_world_render` draws it with (WPART-42,
review). The HLOD runtime (WPART-09, done) keeps the proxies near the sources resident, shows one
for each region whose content is not live, and holds a released cell until its proxy is on screen; `euc_world_render` draws them (WPART-27, done). `WorldPartition` reads
its settings, moves the origin, counts cells, pop-ins, holes and deadlines, keeps a timeline, and
runs from the kernel's tick through `WorldPartitionPlugin` (WPART-14, done). A region can
be pinned, and the `world_*` agent surface in `euc_world_cook` gives a headless session a
generated world to stream, steer and read (WPART-21, done). Verification's streaming gates
(VER-06, done) drive, fly and teleport a source through a generated 8 km city on this module and
pass the Target limits; in a release build the partition's update cost about 2.7 ms a tick there,
which wants a profile before the P4 world. Memory's cell arenas (MEM-06, review) exist; staging a
cell's data in one is WPART-22. Nav tiles stream as the `nav` payload kind from `euc_nav_world`
(NAV-07, done). Interiors and portals (WPART-15, done) are in the manifest (version 2), searched per source
through a `PortalGraph` with door state, and streamed and activated as a diff on their active
host; their gate, `interior_hop` (WPART-39, review), walks 88 doors of a generated street. A world
file can list interiors and portals, and `WorldStatics` draws the meshes inside (WPART-41, review). Each
want of a cell or an interior is judged once against when a source was predicted to need it, and
the streaming gates hold the time-to-need row (WPART-47 and WPART-48, review). Proxies are read ahead
of a source and with a pinned region, and one in range and not resident is counted and held to the
HLOD gap row (WPART-49, review); each such read carries the tick it is needed by, and proxies' bytes
are counted (WPART-50, review). What a source sees
through portals decides which rooms are live at a distance and, from deep inside, which exterior
cells stay in full (WPART-40, review). The
module is first needed at P4, when the P4 game's 11 km × 11 km world frame has to stream with no
loading screens. The other work packages are outlines; each is expanded into a full WP against
the code as it stands when it starts.

Settings: 29 keys, 15 live. Each WP makes the keys it reads live.

## Work packages

### WPART-01 API skeleton and cell grid

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-03, MATH-01 | done |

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

**Built (review).** As above.
Three choices the module spec leaves open, made here and for a person to confirm:
- A slab-0 cell, and the world, span ±2^20 m in height (`VERTICAL_HALF_EXTENT_M`) on every grid,
  so bounds stay finite and a small world still holds tall things.
- Slab `s` (1 to 63) covers heights `(s − 32) × slab_height_m` upwards, so slab 32 starts at
  height 0. No cook writes slabs before WPART-18, which may change this.
- `GridDesc` keeps the spec's `world_half_extent_m` field; `new` takes `size_log2` and
  `validate` requires the side to be a power-of-two number of leaves.

Still open:
- Person check (delegated, Decision Maker, 2026-11-20): the empty bench_sphere_query baseline row matches the module spec's budget row (4 µs, 10 µs), met; batch6-ruling-b B8.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-b.md` B8, with the architect's sign-off (delegated) for its `engine/layers.ron` rows and peer edge and the qa-lead's for `verify/baselines/reference/euc_world.json`, and its baseline Person check met (delegated); record `reviews/done-sweep/WPART-01.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### WPART-02 Cell manifest format, writer and reader

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-01 | done |

**Goal.** A world has one cooked manifest (`.mwm`) that lists every cell with content: its
payloads by asset id with their sizes, the assets it depends on, its data layers, height range
and flags. The cook writes it with the same bytes on every cook; the runtime checks it once at
open and then reads it in place.

**Read first.** Module spec: What to build item 2, "Data formats and schemas" (world manifest),
invariant 6, the first Known trap, Testing (the golden and fuzz rows), Human review required.
`euc_world/src/grid.rs` (`CellId::morton_key`); `AssetId` in `euc_asset_db/src/id.rs`;
`IoSource::Asset` in `euc_io/src/sched.rs` (how a payload is asked for); `engine/fuzz`.

**Change.**
- `euc_world/src/manifest.rs` (the layout, the reader and its tests), `src/types.rs`
  (`WorldError::BadManifest`), `src/lib.rs`; new dependency `euc_asset_db` (L1).
- `euc_world_cook/src/manifest.rs` (the writer), `tests/manifest.rs`; new dependencies
  `euc_asset_db` and `thiserror`.
- `engine/fuzz`: target `world_manifest` and its seed.

**API.**

```rust
// euc_world::manifest (re-exported from the crate root except `layout`)
pub const MANIFEST_MAGIC: [u8; 4] = *b"MWMF";
pub const MANIFEST_VERSION: u16 = 1;
pub const MANIFEST_SCHEMA_HASH: u64;
pub const MAX_LAYERS: usize = 64;
pub const CELL_FLAG_VERTICAL: u16 = 1;
pub mod layout { /* record sizes and field offsets, shared with the writer */ }
pub const fn payload_kind_hash(name: &str) -> u64; // FNV-1a 64
pub fn layer_kind_to_u8(kind: DataLayerKind) -> u8;

pub struct ManifestLayer { pub id: DataLayerId, pub kind: DataLayerKind, pub priority: i16, pub replicated: bool }
pub struct PayloadRecord {
    pub kind: u64, pub layer: Option<DataLayerId>, pub asset: AssetId, pub level: u8,
    pub stored_bytes: u32, pub raw_bytes: u32,
}
pub struct CellRecord {
    pub index: u32, pub id: CellId, pub layers_mask: u64, pub flags: u16,
    pub min_y: f32, pub max_y: f32, pub bytes: u32, /* ranges */
}
impl CellRecord {
    pub fn payload_count(&self) -> u16;
    pub fn dependency_count(&self) -> u16;
    pub fn content_bounds(&self, grid: &GridDesc) -> DAabb;
}

pub struct WorldManifest<B = Vec<u8>> { /* bytes and section offsets */ }
impl<B: AsRef<[u8]>> WorldManifest<B> {
    pub fn open(bytes: B) -> Result<Self, WorldError>; // checks everything; never panics
    pub fn as_bytes(&self) -> &[u8];
    pub fn grid(&self) -> &GridDesc;
    pub fn cell_count(&self) -> u32;
    pub fn layer_count(&self) -> u16;
    pub fn payload_count(&self) -> u32;
    pub fn dependency_count(&self) -> u32;
    pub fn layer(&self, index: u16) -> Option<ManifestLayer>;
    pub fn layers(&self) -> impl ExactSizeIterator<Item = ManifestLayer> + '_;
    pub fn layer_index(&self, id: DataLayerId) -> Option<u16>;
    pub fn kinds(&self) -> impl ExactSizeIterator<Item = u64> + '_;
    pub fn cell(&self, index: u32) -> Option<CellRecord>;
    pub fn cells(&self) -> impl ExactSizeIterator<Item = CellRecord> + '_;
    pub fn find(&self, id: CellId) -> Option<CellRecord>;            // binary search
    pub fn level_range(&self, level: u8) -> Range<u32>;
    pub fn descendants(&self, ancestor: CellId, level: u8) -> Range<u32>;
    pub fn payloads(&self, cell: &CellRecord) -> impl ExactSizeIterator<Item = PayloadRecord> + '_;
    pub fn dependencies(&self, cell: &CellRecord) -> impl ExactSizeIterator<Item = AssetId> + '_;
}

// euc_world_cook
pub struct ManifestBuilder { /* grid, layers, cells */ }
impl ManifestBuilder {
    pub fn new(grid: GridDesc) -> Self;
    pub fn add_layer(&mut self, layer: ManifestLayer) -> &mut Self;
    pub fn add_payload(&mut self, cell: CellId, payload: PayloadRecord) -> &mut Self;
    pub fn add_dependency(&mut self, cell: CellId, asset: AssetId) -> &mut Self;
    pub fn include_height(&mut self, cell: CellId, min_y: f32, max_y: f32) -> &mut Self;
    pub fn add_flags(&mut self, cell: CellId, flags: u16) -> &mut Self;
    pub fn cell_count(&self) -> usize;
    pub fn finish(&self) -> Result<Vec<u8>, ManifestError>;
}
pub enum ManifestError { BadGrid, LayerConflict, TooManyLayers, CellOutsideGrid, UnknownLayer,
    NoAsset, PayloadConflict, BadHeight, TooManyEntries, CellTooLarge, TooMany, Unreadable }
```

**Steps.**
1. The layout (version 1, little-endian), documented at the top of `manifest.rs`: a 64-byte
   header (magic, version, header length, schema hash, the grid, five counts), then fixed-size
   tables: layers (8 B, ascending by id, at most 64), payload kinds (8 B hashes, ascending),
   cells (48 B, ascending by `morton_key`), payloads (32 B, grouped by cell in cell order) and
   dependencies (16 B, grouped by cell in cell order). A file has one valid encoding of its
   content: sorted tables, contiguous ranges, zero padding, exact length.
2. `open` checks all of it once, in u64 arithmetic so no count overflows: every index in
   range, every order strict, every cell in the grid, each cell's layer mask and byte total
   equal to what its payloads say. After that the accessors have no error path.
3. A payload is `(kind hash, data layer or none, asset id, level, stored and raw bytes)`. The
   runtime asks `euc_io` for `IoSource::Asset { id, level }`; the manifest holds no file
   offsets, so repacking a package never invalidates it.
4. `ManifestBuilder` takes content in any order and checks nothing until `finish`, which sorts
   everything, writes, and opens its own output with the reader before returning it.
5. The fuzz target walks whatever opens; its seed is an empty world.

**Tests.** `euc_world/src/manifest.rs`: `an_empty_manifest_opens_and_has_nothing`,
`header_faults_are_refused_with_a_reason`, `random_bytes_never_panic` (20,000 cases, half with a
valid start), `payload_kind_hash_is_fnv1a_and_const`, `layer_kinds_round_trip_through_their_byte`.
`euc_world_cook/tests/manifest.rs`: `a_manifest_reads_back_what_was_written`,
`the_bytes_do_not_depend_on_the_order_of_the_cook` (200 shuffles, with repeats),
`grid_test_manifest_is_bit_identical_across_cooks` (the golden: a checked-in hash of a generated
world's bytes), `find_level_range_and_descendants_match_a_scan`,
`bad_content_is_refused_with_the_cell_named`, `a_damaged_manifest_never_panics_the_reader`
(30,000 cases of bit flips, random bytes, truncation and filled runs on a real manifest),
`every_single_byte_truncation_is_refused`, `the_fuzz_seed_is_current`.

**Settings.** None.

**Done when.** `cargo test -p euc_world -p euc_world_cook` and `cargo run -p xtask -- ci` pass.

**Review.** No `HashMap` in the writer. No slice index in the reader that `open` has not
bounded. The golden hash changes only on purpose.

**Built (review).** As above. Differences from the module
spec's sketch of the format, each chosen here:
- **No memory map yet.** `euc_io` has no mapping API, so the reader is generic over
  `AsRef<[u8]>` and decodes nothing up front; it reads a `Vec<u8>` now and a map later with no
  change. About 48 B a cell plus 32 B a payload, against the spec's ≈ 64 B a cell.
- **No asset-pipeline processor yet.** The pipeline has no `Processor` trait to register with;
  the writer is a plain builder that a processor will call.
- **Payloads are named by `AssetId` and level, not by `PackageEntry`**, so the manifest does
  not depend on package layout.
- **Bounds are not stored.** A cell's ground bounds follow from its id and the grid; the
  record keeps the height range. HLOD is a payload kind, not a field.
- **Layers are in the manifest** (id, kind, priority, replicated), at most 64, so
  `layers_mask` has a meaning without loading layer assets.
- `WorldError::BadManifest` carries a reason, not an `AssetId`: the reader sees bytes, not the
  asset they came from.

Still open:
- Person check (delegated, Decision Maker, 2026-11-20): the manifest format, version 1: met, reviews/done-sweep/batch9-ruling-a.md A7.
- Person check (delegated, Decision Maker, 2026-11-20): the world_manifest fuzz hour on nightly-2026-10-01: met, ci-logs/done-sweep/wpart02-fuzz-hour.log:42 to :45 (596,374,355 runs in 3,601 s, exit 0, no crash artefacts).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/mcp06-nav12-pr528-review.md` Y1 to Y16, which closes `reviews/done-sweep/batch9-ruling-a.md` A14, with A7's and A15's person checks made (delegated); record `reviews/done-sweep/WPART-02.md`; merged in #528 (adc5c164), with its logs `ci-logs/mcp06-nav12-pr1-ci-0befb514.log`, `ci-logs/mcp06-nav12-pr1-dbg-0befb514.log`, `ci-logs/mcp06-nav12-pr1-targeted-cfd60ea1.log` and main's full ci at the merge, `ci-logs/done-sweep/main-ci-adc5c164.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### WPART-03 Cell state machine on fake IO

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-02, IO-01 | done |

**Goal.** `CellStreamer` moves every wanted cell of a manifest through `Unloaded → Requested →
Loaded → Activating → Active` and every unwanted one back through `Deactivating → Unloading →
Unloaded`, once per tick, with timeouts, cancellation and retry. It does no IO and touches no
entity itself: reads go through the `CellIo` trait and activation through `CellActivator`.

**Read first.** Module spec: What to build item 7, "Cell state machine", invariants 1 to 3,
Testing (the fake-IO integration row), the Known traps on instant fake IO and on spawning a
whole cell at once. `euc_world/src/manifest.rs`; `euc_io/src/sched.rs` (`Io`, `IoRequest`,
`RequestHandle`, `Deadline`) and `sim.rs` (`SimulatedBackend`).

**Change.** `euc_world`: `src/stream.rs` (the machine and its traits), `src/scripted.rs`
(`ScriptedIo`), `src/bridge.rs` (`IoBridge` over `euc_io`), `tests/streaming.rs`; new dependency
`euc_io` (L1) and dev-dependency `euc_world_cook` (the tests build manifests with the writer).

**API.**

```rust
pub struct IoTicket(pub u64);
pub struct PayloadRequest { pub cell: CellId, pub asset: AssetId, pub level: u8,
    pub stored_bytes: u32, pub due_tick: Option<u64> }
pub enum IoPoll { Pending, Ready(Vec<u8>), Failed(String) }
pub trait CellIo {
    fn request(&mut self, request: &PayloadRequest) -> IoTicket;
    fn poll(&mut self, ticket: IoTicket) -> IoPoll; // never called again after Ready or Failed
    fn cancel(&mut self, ticket: IoTicket);
}

pub struct LoadedPayload { pub record: PayloadRecord, pub bytes: Vec<u8> }
pub struct ActivationBudget { pub entities_left: u32 }
pub enum StepProgress { Working, Done }
pub trait CellActivator {
    fn activate(&mut self, cell: CellId, payloads: &[LoadedPayload], budget: &mut ActivationBudget)
        -> Result<StepProgress, WorldError>;
    fn deactivate(&mut self, cell: CellId, budget: &mut ActivationBudget) -> StepProgress;
    fn may_deactivate(&self, cell: CellId) -> bool { true } // the HLOD gate (WPART-09)
}

pub struct StreamConfig { pub request_timeout_ticks: u32, pub max_retries: u8,
    pub retry_backoff_ticks: u32, pub activate_slice_entities: u32 } // 600, 3, 30, 2,000
pub struct CellTransition { pub tick: u64, pub cell: CellId, pub from: CellState, pub to: CellState }
pub struct StreamCounters { /* requests, reads_done, cancelled, read_failures, timeouts,
    cells_failed, activated, deactivated */ }

pub struct CellStreamer<B = Vec<u8>> { /* manifest, per-cell entries */ }
impl<B: AsRef<[u8]>> CellStreamer<B> {
    pub fn new(manifest: WorldManifest<B>, config: StreamConfig) -> Self;
    pub fn manifest(&self) -> &WorldManifest<B>;
    pub fn config(&self) -> &StreamConfig;
    pub fn set_wanted(&mut self, cell: CellId, wanted: bool, due_tick: Option<u64>) -> bool;
    pub fn is_wanted(&self, cell: CellId) -> bool;
    pub fn set_layer_loaded(&mut self, layer: DataLayerId, loaded: bool);
    pub fn state(&self, cell: CellId) -> CellState;
    pub fn failure(&self, cell: CellId) -> Option<&str>;
    pub fn cells_in_state(&self, state: CellState) -> impl Iterator<Item = CellId> + '_;
    pub fn resident_cells(&self) -> usize;
    pub fn in_flight_bytes(&self) -> u64;
    pub fn counters(&self) -> StreamCounters;
    pub fn drain_transitions(&mut self) -> std::vec::Drain<'_, CellTransition>;
    pub fn update(&mut self, tick: u64, io: &mut dyn CellIo, activator: &mut dyn CellActivator);
}

pub struct ScriptedIo; // new(seed), insert, set_latency(base, jitter), fail_next, set_stalled,
                       // set_tick, outstanding, log, requests_for; impl CellIo
pub enum IoEvent { Requested { .. }, Delivered { .. }, Failed { .. }, Cancelled { .. } }
pub struct IoBridge;   // new(Arc<euc_io::Io>), set_time(tick, now, tick_len), outstanding; impl CellIo
```

**Steps.**
1. Time is the tick `update` is given; cells are visited by due tick, then id; a cell makes one
   transition a tick (a cell with nothing to read goes `Unloaded → Requested → Loaded` at once).
   Nothing waits, and no `HashMap` is iterated.
2. `Requested`: every payload of the cell that is base content or in a loaded layer is one
   read. Unwanted before the reads are back: cancel them, back to `Unloaded`. A failed read, or
   reads not all back after `request_timeout_ticks`, cancels the rest, drops what came back and
   returns the cell to `Unloaded`; it is asked again after `retry_backoff_ticks`, doubling each
   time, and after `max_retries` retries it stays `Unloaded` with a `failure` until it is
   unwanted and wanted again.
3. `Activating` and `Deactivating` call the activator every tick with one shared
   `ActivationBudget`; the soonest-due cell is served first. An activator error marks the cell
   failed and deactivates what was done. An unwanted `Active` cell starts to go only when
   `may_deactivate` allows it. A cell wanted again while it deactivates finishes going, then
   loads again.
4. `ScriptedIo`: no threads, no clock; reads come back after a set number of ticks plus seeded
   jitter (so out of order), and can fail or stall. Public, because every payload kind's own
   tests need it.
5. `IoBridge`: one `IoRequest` in the `World` category per read, polled through its handle.
   `set_time` gives it the tick's wall time so a due tick becomes a `Deadline`; it reads no
   clock.

**Tests.** `tests/streaming.rs`: `a_wanted_cell_walks_every_state_and_back`,
`a_cell_the_manifest_does_not_have_is_never_wanted`,
`a_cell_with_nothing_to_read_goes_straight_to_loaded`,
`a_layers_payloads_are_read_only_while_the_layer_is_on`,
`unwanting_a_requested_cell_cancels_its_reads`, `unwanting_a_loaded_cell_drops_it_without_activating`,
`unwanting_an_activating_cell_undoes_the_part_done`,
`wanting_a_cell_again_while_it_deactivates_reloads_it_afterwards`,
`activation_is_sliced_and_the_soonest_cell_goes_first`,
`a_failed_read_is_retried_with_a_doubling_backoff`,
`a_cell_out_of_retries_fails_until_it_is_wanted_again`,
`a_read_that_never_comes_back_times_out_and_is_retried`, `a_held_cell_stays_active_until_it_may_go`,
`a_cell_the_activator_refuses_is_undone_and_not_retried`,
`a_thousand_runs_on_slow_jittery_failing_io_never_double_spawn_or_leak` (the spec's gate: 1,000
seeded runs of 24 cells over 50 to 500 ms latency, out-of-order completion, failures and a stall,
with what is live checked against the states every tick) and
`the_same_seed_gives_the_same_transitions`. `src/bridge.rs`:
`reads_come_back_through_the_simulated_device`,
`a_missing_asset_fails_and_a_cancelled_ticket_is_forgotten`,
`due_ticks_become_deadlines_once_the_time_is_set`.

**Settings.** None change. `StreamConfig::default()` carries `world.activate_slice_entities`'
default; the timeout, retry and backoff values have no setting yet.

**Done when.** `cargo test -p euc_world` and `cargo run -p xtask -- ci` pass.

**Review.** No blocking call in `stream.rs` or `bridge.rs`. Every path out of `Requested`
leaves no ticket outstanding. The soak fails if a cancel is dropped or a cell activates twice.

**Built (review).** As above. Provisional on: WPART-02 (review), IO-01 (review). Choices made
here:
- **The machine sees IO through a trait, not `euc_io` directly.** `euc_io` completes reads on
  real threads against wall-clock deadlines, so a state machine written on it cannot be tested
  deterministically. The deterministic gate runs on `ScriptedIo`; `IoBridge` is the thin
  `euc_io` side, tested on `euc_io`'s simulated device.
- **Activation is a trait too** (`CellActivator`), with a fake in the tests. WPART-06 builds the
  real one (decode, sliced `spawn_batch`, payload kinds, the `CellActivated` event from the
  transition log).
- **The HLOD rule is a gate on leaving `Active`** (`may_deactivate`), not on `Unloading`: the
  invariant is that visible content stays until its stand-in is resident.
- A failed cell is not retried for ever: it waits for the planner to unwant and want it.
- Payload bytes are owned `Vec<u8>` for now (`euc_io` hands them out that way); the spec's
  `StreamHandle` and frame-allocator staging come with WPART-06.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B1 (sample, passed), with WPART-23 filed; record `reviews/done-sweep/WPART-03.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### WPART-04 Streaming sources and the planner

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-03 | done |

**Goal.** `StreamingSource` marks what the world streams around, and `StreamingPlanner` decides
each tick which cells the `CellStreamer` should hold: the cells of each level within that
level's load radius of any source, asked for nearest and highest priority first, within the
in-flight byte and resident cell budgets. No prediction and no HLOD yet.

**Read first.** Module spec: What to build items 4 and 6, "Streaming loop" steps 1 and 3 to 5,
the "Cell hierarchy" table (radii), module rule 6, the Known trap on inflating radii, Testing
(the hole property row). `euc_world/src/stream.rs`, `grid.rs` (`cell_range`, `loose_bounds`),
`manifest.rs` (`find`, `level_range`).

**Change.** `euc_world`: `src/planner.rs`, `tests/planning.rs`, `src/lib.rs`.

**API.**

```rust
pub enum MotionModel { Static, Ground { max_speed_mps: f32 },
    Air { max_speed_mps: f32, max_turn_rate_rad_s: f32 } } // read by WPART-05

pub struct StreamingSource { // Component
    pub position: WorldPos, pub velocity_m_s: Vec3, pub priority: SourcePriority,
    pub motion: MotionModel, pub radius_scale: f32, pub layers: Vec<DataLayerId>,
}
impl StreamingSource {
    pub fn new(position: WorldPos, priority: SourcePriority) -> Self;
    pub fn planner_source(&self) -> PlannerSource;
}
pub struct PlannerSource { pub position: WorldPos, pub priority: SourcePriority, pub radius_scale: f32 }
pub fn gather_sources(world: &mut World, out: &mut Vec<PlannerSource>);

pub struct PlannerConfig {
    pub load_radius_m: [f32; 16],   // per level; INFINITY = the level is always loaded
    pub keep_margin: f32,           // 0.25
    pub max_resident_cells: u32,    // 6,000
    pub stream_inflight_bytes: u64, // 512 MiB
}
pub struct PlanStats { pub examined: u32, pub desired: u32, pub requested: u32,
    pub deferred: u32, pub released: u32, pub wanted: u32 }

pub struct StreamingPlanner { /* wanted set, scratch */ }
impl StreamingPlanner {
    pub fn new(config: PlannerConfig) -> Self;
    pub fn config(&self) -> &PlannerConfig;
    pub fn wanted(&self) -> impl ExactSizeIterator<Item = CellId> + '_;
    pub fn plan<B: AsRef<[u8]>>(&mut self, tick: u64, sources: &[PlannerSource],
        streamer: &mut CellStreamer<B>) -> PlanStats;
}
```

**Steps.**
1. For each source and each level with a finite radius: the candidate cells are
   `grid.cell_range` over the source's keep radius plus half a cell (a cell's content reaches
   its loose bounds), each one binary search in the manifest. The distance is on the ground
   plane, from the source to the cell's loose bounds. Within the load radius the cell is
   desired; within the keep radius (`load × (1 + keep_margin)`) a cell already wanted stays.
2. Levels with an infinite radius are always loaded; their cells are listed once, on the first
   plan, and rank ahead of everything but the cells under a source.
3. A cell's score is (under a source or not, the best source's priority, distance). The target
   set is the cells under a source plus the best of the rest up to `max_resident_cells`. Wanted
   cells outside the target are released; target cells not yet wanted are asked for best
   first, and stop while `stream_inflight_bytes` are in flight. The cells under a source ignore
   both budgets and get the current tick as due tick; nothing else has a due tick until
   WPART-05.
4. Player and server sources outrank cinematics, then cameras, then the editor.
5. `StreamingSource` carries its own position and velocity. World partition has no crate edge
   to anything that owns transforms, and a camera is no physics body, so whoever moves the
   entity writes them.

**Tests.** `tests/planning.rs`: `the_planner_wants_exactly_the_cells_within_each_levels_radius`
(against a scan), `no_sources_and_bad_sources_want_nothing`,
`radius_scale_grows_and_shrinks_the_set`, `a_cell_is_kept_until_it_is_past_the_margin`,
`levels_with_an_infinite_radius_are_always_loaded`,
`the_in_flight_budget_holds_back_all_but_the_cells_under_the_source`,
`new_cells_are_asked_for_nearest_first_as_reads_come_back`,
`the_resident_budget_caps_the_wanted_cells`, `a_player_is_served_before_a_camera_or_an_editor`,
`planning_cost_does_not_grow_with_the_world` (the same cells examined in a world 64 times
larger) and `ten_thousand_random_paths_leave_no_hole` (the gate). `src/planner.rs`:
`gather_collects_every_source_in_the_world`,
`ground_distance_is_zero_inside_and_euclidean_outside`, `default_config_matches_the_spec_table`.

**Settings.** None change. `PlannerConfig::default()` carries the defaults of
`world.load_radius_l0_m` to `l3_m`, `world.max_resident_cells` and `world.stream_inflight_mb`;
no key is live until a WP reads it from a game's resolved values (WPART-14 wires the plugin).

**Done when.** `cargo test -p euc_world` and `cargo run -p xtask -- ci` pass.

**Review.** No loop over all the manifest's cells per tick. The radii are the spec's, not
inflated. Sorting uses scores and ids only, so the plan is the same for any source order.

**Built (review).** As above. Provisional on: WPART-03 (review). Choices made here:
- **The hole gate is stated for a source that has stood still for eight ticks**, on unlimited
  IO: three for a cell that was on its way out to finish leaving, then requested, loaded,
  activating, active. For a source that keeps moving, the same promise needs look-ahead, which
  is WPART-05; until then a moving source sees a cell a few ticks after it comes into range.
- **Fidelity is full or nothing.** "Evict to HLOD" under budget pressure becomes "release the
  farthest cells" until WPART-09.
- **The planner is a plain struct called once a tick**, not yet a kernel job in `PreTick`;
  WPART-14 adds the plugin, the `euc.world.plan` span and its budget monitor.
- `StreamingSource` has position and velocity fields the spec's sketch does not. `layers` is a
  `Vec`, not a `SmallVec`: the workspace has no `smallvec`, and a source is not on a hot path.
- Prefetch hints (streaming loop step 6) wait for the look-ahead band of WPART-05.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B9 to B14; record `reviews/done-sweep/WPART-04.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### WPART-05 Predictive look-ahead

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-04 | done |

**Goal.** The planner looks ahead of a moving source: it samples where the source is expected
to be over the next seconds, wants the cells within the load radius of each sample, and gives
each the tick the source gets there as its due tick. A car at 300 km/h never arrives at a cell
that is not there yet.

**Read first.** Module spec: What to build item 5, "Streaming loop" steps 2 and 4, WORLD-D3,
the budget rows for `drive_300` and `fly_500`, the Risk "Prediction misses", the Known trap on
inflating radii. `euc_world/src/planner.rs`; `PayloadRequest::due_tick` in `stream.rs`;
`IoBridge` (due tick to `Deadline`).

**Change.** `euc_world`: `src/planner.rs`, `src/scripted.rs` (`IoEvent::Requested` records the
due tick), `tests/lookahead.rs`.

**API.**

```rust
pub enum MotionModel { Static, Ground { max_speed_mps: f32 },
    Air { max_speed_mps: f32, max_turn_rate_rad_s: f32 }, Scripted }

// StreamingSource and PlannerSource gain:
pub acceleration_m_s2: Vec3,          // zero when the owner does not know it
pub future: Vec<(f32, WorldPos)>,     // for Scripted: (seconds from now, position)
// PlannerSource also gains velocity_m_s and motion, is no longer Copy, and has
impl PlannerSource { pub fn new(position: WorldPos, priority: SourcePriority) -> Self; }

// PlannerConfig gains:
pub lookahead_s: f32,     // 4.0; 0 turns look-ahead off
pub air_lookahead_s: f32, // 8.0
pub tick_hz: u32,         // 60

pub const MAX_LOOKAHEAD_SAMPLES: usize = 16;
pub struct LookaheadSample { pub time_s: f32, pub position: WorldPos, pub spread_m: f32 }
pub fn lookahead_samples(source: &PlannerSource, config: &PlannerConfig, cell_size_m: f64,
    out: &mut Vec<LookaheadSample>);
```

**Steps.**
1. `lookahead_samples`, per source and level: the position now, then, for `Ground` and `Air`,
   positions at constant acceleration (`p + v t + ½ a t²` on the ground plane, no further than
   the top speed allows) spaced no more than half a cell of that level apart over the horizon,
   at most 16. `Air` uses the longer horizon and gives each sample a spread, half the sideways
   reach of a turn at its maximum rate, which widens the load radius there. `Scripted` uses the
   owner's `future` entries within the horizon as they are. `Static`, a stopped source and bad
   numbers give the position alone.
2. Each sample is one visit of the planner. At the position now, cells are kept out to the keep
   margin as before. At a predicted position, cells within the load radius (plus the spread)
   are wanted.
3. A cell's time-to-need is the time of the sample *before* the first one that reaches it: it
   came into reach some time after that, so the due tick is never late. The score is (under a
   source, ticks until needed, source priority, distance), so requests go out soonest needed
   first. A cell kept only by the margin, or always loaded, has no due tick. A wanted cell
   that becomes due sooner has its due tick brought forward.
4. Radii are unchanged: look-ahead adds cells along the predicted path, not all round.

**Tests.** `tests/lookahead.rs`: `drive_300_in_a_straight_line_has_no_pop_in` (the gate: a
launch at 10 m/s² to 300 km/h and 60 s across `grid_test`, on a disk of 200 to 500 ms per read
with 600-entity cells, counting every in-range cell that is not active each tick),
`drive_300_round_a_bend_has_no_pop_in` (a 1 km radius bend), `without_look_ahead_the_same_drive_pops`
(the same drive with `lookahead_s` 0 has over 1,000 pop-ins),
`cells_ahead_are_asked_for_with_the_tick_the_source_gets_there`,
`a_source_that_stops_lets_go_of_what_was_only_ahead`,
`a_ground_source_is_not_looked_ahead_faster_than_its_top_speed`,
`fly_500_through_a_turn_has_no_pop_in` (an aircraft that reports no acceleration, covered by
its turn-rate spread), `a_scripted_source_has_its_next_place_ready_before_it_cuts_there`.
`src/planner.rs`: `a_static_or_stopped_source_is_sampled_where_it_is`,
`a_ground_source_is_sampled_along_its_velocity_every_half_cell`,
`acceleration_bends_and_stretches_the_samples`,
`an_aircraft_looks_further_and_spreads_with_its_turn_rate`,
`a_scripted_source_is_sampled_where_its_owner_says`.

**Settings.** None change. `PlannerConfig::default()` carries `world.lookahead_s`' default; the
air horizon has no setting yet.

**Done when.** `cargo test -p euc_world` and `cargo run -p xtask -- ci` pass.

**Review.** The gate fails with look-ahead off. No radius grew. The cells examined per tick
stay bounded at any speed (the straight drive asserts under 1,500).

**Built (review).** As above. Choices made here:
- **Sources report acceleration.** The spec's ground model is constant acceleration; without
  it a launch from rest and a fast bend both outrun a straight-line guess. The owner of the
  entity (a vehicle, a character controller) knows it; zero is a valid answer.
- **No road graph.** The spec clamps a ground vehicle's prediction to the road it is on; the
  lane graph is not built (terrain's roads are TERR-07, traffic later). Acceleration carries
  the bend instead.
- **`Scripted` replaces `Path` and `Cinematic`.** Whoever owns the spline or the camera samples
  it into `future`, so this crate needs neither the spline asset nor the camera entity, and a
  cinematic cut is one entry.
- **Samples are per level, half a cell apart**, not the spec's fixed 0, 0.5, 1, 2, 4 s: a fixed
  list leaves gaps at speed on small cells and wastes visits on large ones.
- **The first second of a launch from rest is outside the gate.** Nothing can see a standing
  start coming: a cell a metre past the radius is asked for when the car first moves and
  arrives after the disk's latency. The tests count pop-ins from one second in.
- `drive_300` and `fly_500` here are tests on a generated grid with a scripted disk, not the
  verification bots on the P4 world; those, and the `world.pop_in` metric, are WPART-14's.
- Prefetch hints for the 4 to 12 s band (streaming loop step 6) are not sent: `euc_io` takes
  them by manifest target, which the bridge does not have yet.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-c.md` C10, with WPART-29 filed for the spread through `det::sin` (C11); record `reviews/done-sweep/WPART-05.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### WPART-06 Activation pipeline and payload kinds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-03, ECS-06 | done |

**Goal.** A loaded cell becomes live content and goes away again, a slice at a time: its
entity payloads become entities with their guids and reflected components, every other payload
goes to the `CellPayloadKind` another module registered, and `CellActivated` and
`CellDeactivated` are sent. `WorldPartition` runs the planner, the state machine and
activation together once a tick.

**Read first.** Module spec: What to build items 3 and 8, "Cell state machine" (the Loaded →
Active bullets), "Data formats" (cell entity payload), the level-instance Resolution on
`DuplicateGuid`, invariants 3 and 7, the Known trap on spawning a whole cell at once.
`euc_world/src/stream.rs` (`CellActivator`); `euc_ecs/src/lib.rs` (`spawn`, `assign_guid`,
`guid_entity`, `set_value`, `register_reflect`, `despawn`, `send_event`);
`euc_reflect::{to_binary, from_binary}`.

**Change.** `euc_world`: `src/entities.rs` (the entity payload reader), `src/activate.rs`,
`src/partition.rs`, `tests/activation.rs`; new dependency `euc_reflect`.
`euc_world_cook`: `src/entities.rs` (the writer); new dependency `euc_reflect`.

**API.**

```rust
// euc_world
pub const ENTITIES_KIND: &str = "entities";
pub const ENTITY_PAYLOAD_MAGIC: [u8; 4] = *b"MCEL";
pub const ENTITY_PAYLOAD_VERSION: u16 = 1;
pub struct PayloadComponent<'a> { pub type_path: &'a str, pub value: &'a [u8] }
pub struct EntityPayload<'a> { /* checked view */ }
impl<'a> EntityPayload<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, String>; // never panics
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn types(&self) -> &[&'a str];
    pub fn guid(&self, index: usize) -> Option<u64>;
    pub fn components(&self, index: usize) -> impl Iterator<Item = PayloadComponent<'a>> + '_;
}

pub trait CellPayloadKind: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn server_relevant(&self) -> bool;
    fn on_loaded(&mut self, cell: CellId, layer: Option<DataLayerId>, bytes: &[u8],
        world: &mut World) -> Result<(), WorldError>;
    fn on_activate(&mut self, cell: CellId, world: &mut World);
    fn on_deactivate(&mut self, cell: CellId, world: &mut World);
    fn on_unloaded(&mut self, cell: CellId, world: &mut World);
}

pub struct ActivationCounters { pub entities_spawned: u64, pub entities_despawned: u64,
    pub guids_already_live: u64, pub unknown_kind_payloads: u64, pub client_only_payloads: u64 }
pub struct Activation { /* kinds, live cells */ }
impl Activation {
    pub fn new(role: PartitionRole) -> Self;
    pub fn register_payload_kind(&mut self, kind: Box<dyn CellPayloadKind>) -> Result<(), WorldError>;
    pub fn payload_kinds(&self) -> impl Iterator<Item = &'static str> + '_;
    pub fn counters(&self) -> ActivationCounters;
    pub fn entities(&self, cell: CellId) -> &[Entity];
    pub fn live_entities(&self) -> usize;
    pub fn with_world<'a>(&'a mut self, world: &'a mut World) -> WorldActivator<'a>; // CellActivator
}

pub struct WorldPartition<B = Vec<u8>> { /* planner, streamer, activation */ }
impl<B: AsRef<[u8]>> WorldPartition<B> {
    pub fn new(manifest: WorldManifest<B>, role: PartitionRole, planner: PlannerConfig,
        stream: StreamConfig) -> Self;
    pub fn register_payload_kind(&mut self, kind: Box<dyn CellPayloadKind>) -> Result<(), WorldError>;
    pub fn update(&mut self, tick: u64, world: &mut World, io: &mut dyn CellIo) -> PlanStats;
    pub fn update_with_sources(&mut self, tick: u64, sources: &[PlannerSource], world: &mut World,
        io: &mut dyn CellIo) -> PlanStats;
    pub fn planner(&self) -> &StreamingPlanner;
    pub fn streamer(&self) -> &CellStreamer<B>;
    pub fn streamer_mut(&mut self) -> &mut CellStreamer<B>;
    pub fn activation(&self) -> &Activation;
    pub fn manifest(&self) -> &WorldManifest<B>;
    pub fn cell_state(&self, cell: CellId) -> CellState;
    pub fn cells_in_state(&self, state: CellState) -> impl Iterator<Item = CellId> + '_;
    pub fn is_region_ready(&self, bounds: DAabb) -> bool;
}

// euc_world_cook
pub struct EntityPayloadBuilder; // new, add_entity, add_component, add_value, len, is_empty, finish
pub enum EntityPayloadError { ZeroGuid, EmptyTypePath(u64), ComponentConflict { .. },
    TooMany(&'static str), Unreadable(String) }
```

**Steps.**
1. The entity payload (`MCEL`, version 1, little-endian): a 16-byte header, a sorted table of
   component type paths, then entities ascending by guid, each with its components ascending
   by type, each value `euc_reflect::to_binary` of the reflected value. One valid encoding of a
   content; `parse` checks the structure once and never panics. The cook's builder takes
   entities and components in any order.
2. `Activation::activate`, called every tick while the cell is `Activating`: on the first call
   every entity payload is parsed (so damage fails the cell with nothing spawned) and every
   other payload goes to its kind's `on_loaded`; then entities are spawned while the tick's
   budget lasts: `spawn`, `assign_guid`, `set_value` per component by its path. When the last
   is in, each loaded kind gets `on_activate` in registration order and `CellActivated` is sent.
3. An authored entity whose guid a live entity already holds is skipped and counted, and the
   live one is left alone (the spec's Resolution: carried or persistent entities). The cell
   never fails for it and never despawns it.
4. `deactivate`: `on_deactivate` in reverse order (only if the cell was activated), entities
   despawned newest first within the budget (one the game already despawned is not an error),
   then `on_unloaded` in reverse order for every kind that was loaded, and `CellDeactivated` if
   the cell had been activated.
5. A payload whose kind nobody registered is skipped and counted. On a server a payload whose
   kind is not server-relevant is skipped and counted; entities are always spawned.
6. `WorldPartition`: gather sources, plan, step the streamer with the activation over the
   world. `is_region_ready` is true when every cell with content that can reach into the
   bounds is `Active`.

**Tests.** `tests/activation.rs`: the payload (`an_entity_payload_reads_back_what_was_written`,
`the_payload_bytes_do_not_depend_on_the_order_of_the_cook`, `bad_entity_content_is_refused`,
`a_damaged_entity_payload_never_panics_the_reader`); activation
(`a_cells_entities_are_spawned_with_their_guids_and_components`,
`spawning_and_despawning_never_exceed_the_slice_in_a_tick`,
`an_entity_whose_guid_is_already_live_is_not_spawned_again`,
`an_entity_despawned_by_the_game_is_not_missed_at_deactivation`,
`a_damaged_entity_payload_fails_the_cell_before_anything_is_spawned`,
`a_component_the_world_does_not_know_fails_the_cell_and_undoes_the_part_done`); kinds
(`payload_kinds_get_their_callbacks_in_order_around_the_entities`,
`a_server_skips_kinds_that_are_not_server_relevant`,
`a_kind_is_registered_once_and_never_as_entities`,
`a_kind_that_refuses_its_payload_fails_the_cell_and_is_told_to_unload`); the whole partition
(`a_source_in_the_world_streams_entities_in_and_out`,
`wandering_over_slow_io_never_double_spawns_or_leaks`: 40 seeded runs of 500 ticks over
jittery, failing IO with a 25-entity slice, checking every tick that each live guid is on the
entity its cell spawned and that the world holds exactly the cells' entities).

**Settings.** None change.

**Done when.** `cargo test -p euc_world -p euc_world_cook` and `cargo run -p xtask -- ci` pass.

**Review.** `euc_world` names no component type and no other module's payload. No path
spawns more than the budget in a tick. Every `on_loaded` is matched by one `on_unloaded`.

**Built (review).** As above. Provisional on: WPART-03 (review), ECS-06 (review). Differences
from the module spec's sketch, each chosen here:
- **Callbacks take `&mut World`, not `Commands`.** `update` holds the world exclusively at the
  one point in the tick its caller chooses, which is the sync point the invariant asks for; a
  kind can do what it needs without a second deferral. The trait also takes `&mut self`, gets
  the payload's layer, and has `on_unloaded`, so a kind can free what it staged.
- **Entities are spawned one by one through reflection** (`set_value` by type path). The ECS
  has no `spawn_batch`, and this way `euc_world` needs no knowledge of archetypes. Decode and
  spawn both happen in the slice on the calling thread; decode on worker jobs into staged
  columns, and frame-allocator staging, are for when the ECS has a batch path and a budget row
  shows the need.
- **The slice is counted in entities, not milliseconds.** `world.activate_budget_ms` needs a
  clock, which simulation code does not read; the entity count is the deterministic stand-in,
  and the span and budget monitor (WPART-14) will show whether it holds the 1 ms row.
- **Positions are whatever the components hold.** The spec's "`f32` offsets from the cell
  centre, widened on activation" needs this crate to know which component is a position; a
  reflected `WorldPos` already round-trips in `f64`.
- **Cross-cell references need no step here**: components refer to other entities by
  `EntityGuid`, which the ECS resolves when asked.
- The payload is not compressed by this crate: `euc_io` hands back decompressed bytes.
- `WorldPartition` is a plain struct beside the world, not a `Resource`, because `update`
  takes the world exclusively. The kernel plugin that owns it is WPART-14's.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): the entity payload format (MCEL version 1: the 16-byte header with magic, version and zero padding; type paths sorted and unique; guids ascending and non-zero; counts refused before allocation; trailing bytes refused; one valid encoding): met, reviews/done-sweep/batch12-ruling-b.md B1. Values carry no type version and no cook key covers component layouts: WPART-26.
- The activation budget bench (`euc.world.activate` ≤ 0.6 ms, 1.0 ms hard) is not measured
  here; it needs the span and the reference machine (WPART-14).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B1, with the entity payload format checked (delegated), WPART-24 filed, and WPART-26 filed for keying payload values by component layout; record `reviews/done-sweep/WPART-06.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### WPART-07 Origin rebasing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-04, MATH-06 | done |

**Goal.** `OriginPolicy` owns the local origin every `f32` consumer on a client works in: it
keeps the origin within `world.rebase_distance_m` of the primary streaming source, on a 1 km
grid, and when it moves the origin it publishes one `OriginShift` at the tick boundary. Servers
never rebase. The renderer can take its scene origin from the policy.

**Read first.** Module spec: What to build item 12, "Origin rebasing and coordinates",
`world.rebase_distance_m` in the settings table, the origin shift rows of Performance budgets
and Testing, invariants 4 and 5, WORLD-D5, and the trap about `f32` positions in persistence.
Math spec: "Coordinate spaces and precision"; MATH-06's Built paragraph (what an `f32` frame
holds at 2 km). `euc_world/src/types.rs` (`OriginShift`, `PartitionRole`), `src/planner.rs`
(`PlannerSource`, `gather_sources`, the priority order). `euc_renderer/src/renderer.rs`
(`REBASE_DISTANCE_M` and the rebase in `render`), `src/scene.rs` (`GpuScene::rebase`);
`euc_vfx/src/feature.rs` (`sim_origin`); `euc_audio_world/src/lib.rs` (positions are `WorldPos`).

**Change.**
- `crates/world/euc_world/src/origin.rs` (new): the policy, its config, the `LocalOrigin`
  resource, `update_origin`, and `OriginShift::delta_m` and `rebase_local`.
- `crates/world/euc_world/tests/origin.rs` (new): the long-path tests.
- `crates/world/euc_world/src/lib.rs`: the `mod` line and re-exports only.
- `crates/rendering/euc_renderer/src/renderer.rs`: `Renderer::set_origin` and
  `external_origin`; `tests/external_origin.rs` (new).

**API.**

```rust
// euc_world
pub struct OriginConfig { pub rebase_distance_m: f64, pub snap_m: f64, pub role: PartitionRole }
impl Default for OriginConfig; // 2,000 m, 1,000 m, Client
impl OriginConfig {
    pub fn for_rebase_distance(rebase_distance_m: f64, role: PartitionRole) -> OriginConfig;
    pub fn validate(&self) -> Result<(), WorldError>;
}
pub struct LocalOrigin(pub WorldPos); // Resource
impl LocalOrigin {
    pub fn to_local(&self, pos: WorldPos) -> Vec3;
    pub fn to_world(&self, local: Vec3) -> WorldPos;
}
pub struct OriginStats { pub shifts: u64, pub last_shift_tick: Option<u64> }
pub struct OriginPolicy { /* config, origin, stats */ }
impl OriginPolicy {
    pub fn new(config: OriginConfig) -> Result<OriginPolicy, WorldError>;
    pub fn config(&self) -> &OriginConfig;
    pub fn local_origin(&self) -> WorldPos;
    pub fn stats(&self) -> OriginStats;
    pub fn snap(&self, pos: WorldPos) -> WorldPos;
    pub fn primary_source<'a>(&self, sources: &'a [PlannerSource]) -> Option<&'a PlannerSource>;
    pub fn update(&mut self, tick: u64, sources: &[PlannerSource]) -> Option<OriginShift>;
}
impl OriginShift {
    pub fn delta_m(&self) -> DVec3;
    pub fn rebase_local(&self, local: Vec3) -> Vec3;
}
pub fn update_origin(world: &mut World, policy: &mut OriginPolicy, tick: u64,
    scratch: &mut Vec<PlannerSource>) -> Option<OriginShift>;

// euc_renderer
impl Renderer {
    pub fn set_origin(&mut self, origin: Option<WorldPos>);
    pub fn external_origin(&self) -> Option<WorldPos>;
}
```

**Steps.**
1. `update` runs once a tick at the tick boundary. It picks the primary source, and when that
   is farther than the rebase distance from the origin it moves the origin to the grid point
   nearest the source and returns the shift with the tick. One shift a tick at most; a teleport
   is one shift, not a walk.
2. The distance and the grid are 3D. The spec says "the nearest 1 km grid point under the
   source"; on the ground that is the same thing (a source below 500 m keeps the origin's
   height at 0), and an aircraft at 10 km gets an origin near it, which it needs: an `f32`
   height of 10,000 m has 1 mm steps.
3. The primary source is the one of highest priority in the planner's order; among equals, the
   one nearest the current origin, so two split-screen players far apart do not pull the
   origin back and forth. Non-finite positions are passed over. The choice does not depend on
   the order of the sources.
4. An origin is a whole number of metres on every axis, so origins and their differences are
   exact in `f32` and `f64`, and an origin has one bit pattern (no −0.0). `validate` requires
   the rebase distance to be at least the snap: after a shift the source is within 0.87 of a
   snap of the new origin, so it must travel before the next shift, and a source pacing across
   the boundary shifts the origin once.
5. A server's policy never moves: `update` returns `None` and the origin stays at the world
   origin. An editor rebases as a client does.
6. `update_origin` is the ECS form: it gathers the world's `StreamingSource`s, updates the
   policy, keeps the `LocalOrigin` resource equal to it and sends the `OriginShift` event. ECS
   events sent in one tick are read in the next, which is the spec's "published in `PostTick`,
   applied before the next `Extract`".
7. Consumers. Positions in this engine are stored as `WorldPos` and converted each frame, so
   a consumer rebases by using the new origin, not by patching stored `f32`s;
   `OriginShift::rebase_local` is there for one that does keep `f32` positions (it sums in
   `f64` and rounds once). The renderer already rebases its GPU scene by itself, to the main
   camera at 2,048 m; `Renderer::set_origin` hands that origin to the policy's owner instead,
   and the scene is rebased at the start of the next `render`. VFX reads the scene's origin
   each frame and already moves its simulated particles by the difference (`sim_origin`), so
   it follows the renderer in the same frame. The audio engine and `euc_audio_world` hold
   `WorldPos` and work relative to the listener: they have no local frame to rebase. Physics
   is not touched.

**Tests.** `euc_world/src/origin.rs`: `default_config_matches_the_settings`,
`a_config_that_could_not_hold_the_origin_steady_is_refused`,
`the_origin_stays_while_the_source_is_within_the_rebase_distance`,
`a_shift_snaps_to_the_grid_point_nearest_the_source`,
`a_shift_happens_once_and_the_origin_then_holds`, `servers_never_rebase`,
`the_primary_source_is_the_highest_priority_then_the_nearest`,
`two_players_far_apart_do_not_pull_the_origin_back_and_forth`,
`rebasing_a_local_position_matches_converting_it_afresh` and
`update_origin_sends_the_event_and_keeps_the_resource`. `euc_world/tests/origin.rs`:
`the_origin_stays_within_reach_over_ten_thousand_tick_paths` (invariant 4: 24 seeded paths on
foot, by car, by aircraft and by debug camera, some with teleports, under four configs),
`the_same_path_gives_the_same_shifts`, `shifts_are_far_apart_without_teleports`,
`a_source_pacing_across_the_boundary_shifts_once` and
`a_shift_moves_nothing_a_viewer_could_see`. `euc_renderer/tests/external_origin.rs` (GPU; they
return early with no adapter): `an_origin_shift_does_not_change_the_picture` and
`a_set_origin_is_kept_until_it_is_handed_back`.

**Settings.** None change. `OriginConfig::default()` carries the default of
`world.rebase_distance_m`, and `OriginConfig::for_rebase_distance` takes a resolved value; the
key is not live until the plugin reads it from a game's resolved values (WPART-14).

**Done when.** `cargo test -p euc_world -p euc_renderer` and `cargo run -p xtask -- ci` pass.

**Review.** No clock and no hash container in `origin.rs`. `update` cannot panic on any `f64`.
The origin is the same for any order of sources. The renderer's own rebase rule is unchanged
when no origin is set. `euc_world` gains no dependency and the renderer gains no edge to it.

**Built (review).** As above. Provisional on: WPART-04 (review), MATH-06 (review). What the
tests measured: across the shifts of a 30,000-tick flight, the vector from the viewer to a
thing within 100 m changes by at most 0.144 mm, all of it the rounding of the frame being
left; on lavapipe, a picture of four cubes 7.5 km out drawn before and after a 1.4 km shift of
the scene origin differs in 0 pixels. Choices made here:
- **3D distance and a 3D grid** (step 2), for games that fly.
- **The nearest of several equal sources** (step 3). One origin cannot serve two players
  4 km apart; a game with such a split screen gives each view its own renderer origin, which
  this does not forbid.
- **The grid shrinks with a small rebase distance** (`for_rebase_distance`: half the
  distance, in whole metres, below 1 km), so every value in the setting's 500 m to 10 km range
  gives a steady config. The spec fixes the grid at 1 km; that holds from 1 km up.
- **`WorldError::BadGrid` carries a bad origin config**: `types.rs` is shared with sessions
  building other parts of this crate, and a new variant there was not worth the collision.
- **The policy is a plain struct updated once a tick**, like the planner. `WorldPartition`
  (WPART-06) does not hold one yet, so the sketch's `WorldPartition::local_origin` is
  `OriginPolicy::local_origin` and the `LocalOrigin` resource for now.
- **The renderer takes an origin, not an event**: `euc_renderer` has no crate edge to
  `euc_world` (the spec lists the peer edge; `layers.ron` does not have it yet), and a
  `WorldPos` setter needs none.

The gate (renderer, audio and VFX rebasing in the same tick with no visible jump, physics
unaffected) is met in parts, and what is left is named:
- Renderer and VFX: built and tested as above, driven by hand in the test.
- Audio: nothing to rebase (step 7).
- **Follow-up, WPART-14 (the plugin):** a client system that calls `update_origin` in
  `PostTick` and passes each `OriginShift::new_origin` to `Renderer::set_origin`, with the
  `euc.world.origin_shift` span and its 0.2 ms budget monitor, and `world.rebase_distance_m`
  read from the game's resolved settings and made live. Nothing calls `update_origin` outside
  tests until then, so a game still gets the renderer's own rebase.
- **Follow-up, WPART-14:** `WorldPartition::local_origin` once the struct holds the policy.
- **Follow-up, with the plugin:** the spec's physics test (100 stacked boxes and a car at
  80 m/s, trajectories with and without forced shifts, error ≤ 0.1 mm, no impulse). Physics
  never reads the origin, so it holds by construction; the test belongs in a crate above
  both, `euc_verify_scenes`, when a scene has a partition.
- **Follow-up, REND:** `REBASE_DISTANCE_M` stays the renderer's fallback for games without a
  partition; geometry, lighting and environment features read `ctx.scene.origin()` each frame
  and were not audited one by one for state kept across an origin change (the VFX feature was).

Still open:
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-22): watch a shift on a real GPU in the P4 game once the plugin exists (the lavapipe test compares still pictures, not motion).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-b.md` B2 (sample, passed), with its Person check carried to VER-23; record `reviews/done-sweep/WPART-07.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### WPART-08 HLOD proxies: data model and merged meshes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-02, APIPE-09 | done |

The outline "HLOD builder" was sized XL and is split in three, in this order: this WP (what a
proxy is, and building one for every cell from the cells below it), WPART-19 (rebuilding only
what an edit changed, through the shared cache) and WPART-20 (impostors at level 2 and above).

**Goal.** `build_hlod` gives every cell at level 1 and above that has content below it one HLOD
proxy: a cooked mesh that merges that content within a triangle budget, and a descriptor that
names its materials. The manifest lists both as payloads of the cell. The same world gives the
same bytes whatever order its objects arrive in.

**Read first.** Module spec: What to build item 10, "HLOD", "Data formats and schemas" (HLOD
assets), invariant 6, the `meshopt` and `xatlas` rows of "Open-source starting points", and the
Known traps. WPART-01 and WPART-02 above. `euc_world_cook/src/lib.rs` and `manifest.rs`;
`euc_world/src/manifest.rs` (`PayloadRecord`, `payload_kind_hash`); the asset pipeline's
`mesh.rs` (`optimize_mesh`, `encode_cooked_mesh`, `decode_cooked_mesh`, `build_meshlets`) and
`ir.rs` (`MeshIr`, `Submesh`); `AssetId::derive` and `ContentHash` in `euc_asset_db/src/id.rs`;
`engine/layers.ron` and `xtask/src/server.rs`.

**Change.**
- `euc_asset_pipeline/src/mesh.rs` and `lib.rs`: `simplify_mesh`, the engine's wrapper over
  meshoptimizer's simplifier, beside `optimize_mesh` (feature `mesh`). No cooked byte of an
  existing asset changes, so `MESH_PROCESSOR_VERSION` stays.
- `euc_world/src/hlod.rs` (new) and `lib.rs`: the cooked descriptor `HlodDesc`, its two payload
  kinds and `hlod_origin`. The runtime (WPART-09) reads what the cook writes, as with the
  manifest.
- `euc_world_cook/src/hlod.rs` (new), `lib.rs`, `tests/hlod.rs` (new), `Cargo.toml`: the
  builder. New dependency `euc_asset_pipeline` (L1, below the cook's L3) with its `mesh`
  feature. `euc_world_cook` does not name `meshopt`.
- `world-partition.settings.ron`: three `world.hlod_*` keys.

No new third-party crate, no `xatlas` and no material atlas (v2).

**API.**

```rust
// euc_asset_pipeline (feature `mesh`)
pub struct SimplifySettings { pub max_triangles: usize, pub max_error: f32, pub force_count: bool }
pub struct SimplifyStats { pub triangles_in: usize, pub triangles_out: usize, pub error: f32,
    pub sloppy_submeshes: usize }
pub fn simplify_mesh(mesh: &MeshIr, settings: &SimplifySettings)
    -> Result<(MeshIr, SimplifyStats), AssetError>;

// euc_world
pub const HLOD_MESH_KIND: u64; // payload_kind_hash("hlod"): the proxy mesh, a cooked MSH2
pub const HLOD_DESC_KIND: u64; // payload_kind_hash("hlod_desc"): the descriptor below
pub const HLOD_DESC_MAGIC: [u8; 4] = *b"MHLD";
pub const HLOD_DESC_VERSION: u16 = 1;
/// The cell's centre on the ground plane, at height 0: where proxy positions are measured from.
pub fn hlod_origin(cell: CellId, grid: &GridDesc) -> WorldPos;
pub struct HlodDesc {
    pub cell: CellId, pub mesh: AssetId, pub source_count: u32, pub triangle_count: u32,
    pub error_m: f32, pub bounds_min: [f32; 3], pub bounds_max: [f32; 3],
    pub materials: Vec<AssetId>, // submesh k of the mesh is drawn with materials[k]
}
impl HlodDesc {
    pub fn encode(&self) -> Result<Vec<u8>, WorldError>;
    pub fn decode(bytes: &[u8]) -> Result<HlodDesc, WorldError>; // never panics
}

// euc_world_cook
pub struct HlodSource {
    pub guid: u64, pub cell: CellId, pub mesh: AssetId, pub mesh_hash: ContentHash,
    pub position: WorldPos, pub rotation: Quat, pub scale: Vec3, pub materials: Vec<AssetId>,
}
pub trait HlodMeshes: Sync {
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String>; // MSH2 bytes
}
impl HlodMeshes for BTreeMap<AssetId, Vec<u8>> { /* ... */ }
pub struct HlodSettings { pub max_triangles: u32, pub max_error: f32, pub min_size_ratio: f32 }
pub struct HlodProxyStats { pub direct_sources: u32, pub skipped_small: u32,
    pub child_proxies: u32, pub triangles_in: u32, pub triangles_out: u32 }
pub struct HlodProxy { pub cell: CellId, pub mesh_id: AssetId, pub desc_id: AssetId,
    pub mesh: Vec<u8>, pub desc_bytes: Vec<u8>, pub desc: HlodDesc, pub stats: HlodProxyStats }
pub struct HlodBuild { pub proxies: Vec<HlodProxy> } // in manifest order
impl HlodBuild {
    pub fn proxy(&self, cell: CellId) -> Option<&HlodProxy>;
    pub fn add_to_manifest(&self, manifest: &mut ManifestBuilder);
}
pub fn hlod_asset_ids(world: AssetId, cell: CellId) -> (AssetId, AssetId); // mesh, descriptor
pub fn build_hlod(grid: &GridDesc, world: AssetId, sources: &[HlodSource],
    meshes: &dyn HlodMeshes, settings: &HlodSettings) -> Result<HlodBuild, HlodError>;
pub enum HlodError { BadSettings, BadGrid, DuplicateGuid, CellOutsideGrid, BadTransform, Mesh,
    StaleMesh, Proxy }
```

**Steps.**
1. `simplify_mesh`: weld with `optimize_mesh` (the simplifier keeps two vertices at one
   position as a seam, so an unwelded mesh does not reduce), give each submesh a share of the
   triangle budget in proportion to its size, run meshoptimizer's `simplify` on each within
   `max_error` (a share of the mesh's extent), and, when `force_count` is set and the error
   bound stopped it short, finish with `simplify_sloppy`. Drop the submeshes left empty and run
   `optimize_mesh` again to drop unused vertices. Vertices are never moved or made.
2. The grid's levels are the HLOD levels. The proxy of a cell stands for everything in the
   cells below it, and is built from its four children only: the objects placed in them and
   the children's own proxies. A level 1 proxy merges the objects of its leaf cells; a level 2
   proxy merges four level 1 proxies and the objects placed at level 1; and so on to the top
   of the grid. An object placed in a top-level cell is in no proxy. No proxy reads more than
   its children, whatever the size of the world.
3. One proxy: take the children's proxies in cell order, then the objects in guid order.
   Place each object's vertices by its scale, rotation and position, adding the offset from
   the cell's `hlod_origin` in `f64` before narrowing to `f32`; put normals through the
   inverse scale; reverse the winding of a mirrored object. Leave out an object whose largest
   scaled extent is below `min_size_ratio` of the cell's edge. Group triangles by material
   `AssetId` (a submesh's material index into the object's `materials`; none or out of range is
   the default material, the zero id), one submesh per material in id order. Keep positions,
   normals and the first UV set; drop tangents, second UVs, colours, skin and blend shapes.
4. Cut the merged mesh to `max_triangles` with `simplify_mesh` (`force_count` on: the budget
   is a hard cap) and write it with `encode_cooked_mesh`, so it has meshlets and geometry
   draws it as any cluster mesh. The descriptor records the materials of the submeshes that
   are left, the bounds, the object count and `error_m`: the largest child's error plus this
   cut's.
5. A parent reads its children's proxies by decoding their cooked bytes, never the mesh in
   memory before encoding, so a proxy read back from a cache (WPART-19) gives the same parent.
6. A mesh's bytes must hash to the `mesh_hash` its object names (`StaleMesh` otherwise), so a
   proxy is a function of the hashes its sources carry: WPART-19 keys on them.
7. Asset ids are sub-assets of the world: `AssetId::derive(world, "hlod/<cell>/mesh")` and
   `".../desc"`. `add_to_manifest` adds both payloads to the cell (no data layer, level 0),
   the non-default materials as its dependencies, and the proxy's height range.
8. `HlodDesc` (72 bytes and 16 per material, little-endian) has one valid encoding: materials
   strictly ascending, a zero reserved field, exact length. `decode` checks all of it.

**Tests.** `euc_asset_pipeline/src/mesh.rs`:
`simplify_reaches_the_triangle_budget_and_keeps_the_shape`,
`simplify_shares_the_budget_between_submeshes`,
`simplify_stops_at_the_error_bound_unless_the_count_is_forced`,
`simplify_only_optimises_a_mesh_within_the_budget`, `simplify_repeats_and_refuses_bad_input`.
`euc_world/src/hlod.rs`: `a_descriptor_reads_back_what_was_written`,
`what_no_descriptor_may_hold_is_refused_both_ways`,
`every_truncation_and_random_bytes_are_refused_without_a_panic` (20,000 seeded cases),
`the_origin_is_the_cell_centre_on_the_ground`. `euc_world_cook/tests/hlod.rs`, on generated
boxes and spheres: `a_proxy_merges_the_objects_below_its_cell`,
`sources_are_turned_scaled_and_mirrored_into_place`, `a_far_cell_keeps_its_precision` (60 km
from the origin, exact), `a_proxy_has_one_submesh_per_material_in_id_order`,
`a_proxy_stays_within_its_triangle_budget` (at every level, with the error never shrinking
upwards), `objects_too_small_for_a_level_are_left_out`,
`every_cell_above_an_object_gets_a_proxy_of_everything_below_it` (a seeded town of 300 objects
at every level, against a scan), `the_proxies_do_not_depend_on_the_order_of_the_sources` (13
shuffles with the simplifier running at every level), `proxies_are_listed_in_the_manifest_as_hlod_payloads`,
`bad_sources_and_settings_are_refused_with_the_object_named`,
`default_settings_match_the_settings_file`.

**Settings.** New, not live: `world.hlod_max_triangles` (256 to 1,000,000, default 20,000),
`world.hlod_max_error` (0 to 0.1, default 0.005) and `world.hlod_min_size_ratio` (0 to 0.25,
default 1/128). `HlodSettings::default()` carries the defaults; a key goes live when a cook
reads a game's resolved values.

**Done when.** `cargo test -p euc_world -p euc_world_cook`,
`cargo test -p euc_asset_pipeline --features mesh --lib simplify`,
`cargo run -p xtask -- check-deps`, `check-server` and `ci` pass.

**Review.** No `HashMap` and no `meshopt` name in `euc_world_cook`. `euc_world` gains no
dependency. The order test fails if sources or children are merged in arrival order. A proxy's
triangle count can never pass the budget. `HlodDesc::decode` indexes nothing it has not
bounded.

**Built (review).** As above. Provisional on: WPART-02 (review), APIPE-09 (review; this WP
uses none of its code, WPART-19 does). Choices made here, for a person to confirm:
- **The grid's levels are the HLOD levels, and a proxy is built from its children.** The
  module spec speaks both of a proxy "for every cell at L1 and above" and of HLOD "level 1"
  and "level 2+" inside one `HlodSet`. Here a cell has one proxy, and a coarser view of the
  same ground is its parent's proxy. Building from children, not from every object below,
  bounds the work of any one proxy and is what lets WPART-19 rebuild only the chain above an
  edit. The cost is that error adds up level by level (`error_m` carries the sum).
- **A proxy is two payloads.** `hlod` is a regular cooked mesh, so geometry needs nothing new
  to draw it; `hlod_desc` (`MHLD`) carries the material of each submesh, the bounds, the
  object count and the error, which a bare mesh has no place for. The manifest format is
  unchanged: HLOD is a payload kind, as WPART-02 chose.
- **No material atlas.** "Simplified materials" at level 1 means one submesh per source
  material, with tangents, second UVs and vertex colours dropped. The baked albedo, normal
  and ORM atlas and the night emissive mask need `xatlas` or a chart packer and are v2
  (WPART-16). A proxy of a city block with many materials has that many draws.
- **Submeshes are simplified one at a time**, so an edge two materials share can open by up to
  the error; the scene-aware merge of v2 closes it.
- **The triangle budget wins over the error bound.** When the careful pass stops short,
  meshoptimizer's sloppy pass finishes, which ignores topology. Memory and draw cost stay
  bounded in any world; a dense cell's proxy gets rougher instead of larger.
- **`simplify_mesh` lives in the asset pipeline**, which already wraps meshoptimizer for the
  mesh cook, so the engine has one wrapper. The cook crate now depends on the pipeline with
  its `mesh` feature (importers and the collider cook come with it); `euc_world` reaches it
  only through its dev-dependency on the cook, which no server links.
- **Inputs are plain data.** There is no cell entity payload or cook processor trait to read
  objects from yet, so `build_hlod` takes `HlodSource`s and an `HlodMeshes` reader. A source is
  a static mesh with a transform; terrain, foliage instances and skinned meshes are not
  sources (terrain skirts are the terrain module's).
- **Small objects**: the floor is a share of the proxy's cell (1/128: 2 m at level 1), applied
  where an object first enters a proxy. What is in a child's proxy stays in its parent's.
- **Everything is returned in memory** (`HlodBuild`), fine for the P4 world; a sink that
  writes each level as it finishes is for the flagship world.
- Not built: registering the builder as an asset-pipeline `Processor` (there is no such trait
  yet), vertical slabs beyond what `CellId::parent` gives, and the `world.rebuild_hlod` tool
  (WPART-14).

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): the proxy format, MHLD version 1 as carried into version 2 (the header, the two payload kinds, sorted materials, positions from the cell centre, the exact length): met, reviews/done-sweep/batch12-ruling-b.md B4. The version 2 impostor record is WPART-20's own Person check.
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-21): WPART-08: the defaults of the three world.hlod_* settings, against real content, now that WPART-09 can draw a proxy.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B4, with the MHLD format checked (delegated), the `world.hlod_*` defaults carried to VER-23, and WPART-25 filed; record `reviews/done-sweep/WPART-08.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### WPART-19 Incremental HLOD rebuild through the shared cache

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-08, APIPE-09 | done |

**Goal.** `HlodCooker::cook` builds the same proxies as `build_hlod` through the derived-data
cache. Each proxy is a cook step keyed by what it is built from, so a cook reads the proxies
nothing changed under from the cache, local or shared, without reading a mesh, and an edit to
one building rebuilds only the proxies above it.

**Read first.** Module spec: What to build item 10, "Data formats and schemas" (HLOD assets),
the budget row "Cook: incremental HLOD rebuild after editing one building", Risks ("HLOD cook
time"), invariant 6. WPART-08 above. `euc_ddc/src/step.rs` (`CookStep`, `CookCtx`,
`StepInputs`, `StepRunner::run` and `double_cook`, `Determinism`), `cache.rs` and `shared.rs`
(`FolderShare`); `Cooker::step_runner` in the asset pipeline's `cook.rs`;
`euc_world_cook/src/hlod.rs`.

**Change.** `euc_world_cook`: `src/hlod_cache.rs` (new), `src/hlod.rs` (the level walk shared
by both cooks, three error variants), `src/lib.rs`, `tests/hlod_cache.rs` (new),
`tests/common/mod.rs` (new: the generated meshes and towns both test files use, moved out of
`tests/hlod.rs`), `Cargo.toml` (new dependency `euc_ddc`, L0).

**API.**

```rust
pub const HLOD_STEP_NAME: &str = "euc.world.hlod_proxy";
pub const HLOD_STEP_VERSION: u32 = 1;

#[derive(Clone, Copy)]
pub struct HlodCooker<'a> {
    pub grid: &'a GridDesc,
    pub world: AssetId,
    pub meshes: &'a dyn HlodMeshes,
    pub settings: HlodSettings,
    pub runner: &'a StepRunner, // Cooker::step_runner(): cache, sample, host tag
    pub workers: usize,         // threads over the cells of one level
}
impl HlodCooker<'_> {
    pub fn cook(&self, sources: &[HlodSource]) -> Result<HlodCook, HlodError>;
    /// The cells whose two cooks past the cache differ: none, for a deterministic cook.
    pub fn double_cook(&self, sources: &[HlodSource]) -> Result<Vec<CellId>, HlodError>;
}
pub struct HlodCook {
    pub build: HlodBuild,     // the same as build_hlod gives
    pub rebuilt: Vec<CellId>, // steps cooked this time, in manifest order
    pub cached: u32,          // steps answered from the cache
    pub verified: u32,        // steps the double-cook sample checked
}
// HlodError gains Step { cell, reason }, NotDeterministic { cell, detail } and Cache(String).
```

**Steps.**
1. One step per proxy, `euc.world.hlod_proxy`, with these inputs: `recipe` (the grid, the
   world's id, the cell, the settings, and every object placed in the cell's children: guid,
   cell, mesh id, the content hash of its cooked mesh, transform and materials, in guid order)
   and one `child.<cell bits in hex>` per child proxy, holding the child's packed proxy. The
   runner hashes each input into the key.
2. Mesh bytes are not an input. The step reads them through `HlodMeshes` and WPART-08's check
   refuses bytes that do not hash to what the recipe names, so the output is still a function
   of the key, and a cache hit reads no mesh.
3. The output is the packed proxy: the five `HlodProxyStats` counters, the descriptor's
   length, the descriptor, the mesh. A cell with no proxy packs to nothing, and that is cached
   too.
4. Both cooks share one level walk (`walk_levels`): level 1 up, the cells of a level on up to
   `workers` threads, results taken in cell order so the first error does not depend on the
   thread count. `build_hlod` calls the builder directly; `HlodCooker` calls it inside the
   step.
5. An edit changes the recipe of the proxy above the edited cell. That step is a miss; its
   new bytes are a new `child` input for the proxy above; and so on to the top of the grid.
   Every other step keeps its key. If the rebuilt proxy has the bytes it had, the chain stops.
6. The step is `Determinism::PerHost`: meshoptimizer's simplifier is third-party
   floating-point code, so the runner's host tag is in the key and one kind of host never
   serves another's proxies from a shared cache.
7. `double_cook` runs `StepRunner::double_cook` on every step (one worker, then several) and
   the normal cached run beside it, to have each step's children.

**Tests.** `tests/hlod_cache.rs`, on seeded towns:
`a_second_cook_reads_every_proxy_from_the_cache_and_no_mesh` (also from a reopened cache, and
equal to `build_hlod` bit for bit), `an_edit_to_one_building_rebuilds_only_the_proxies_above_it`
(the gate: exactly the seven proxies above the building are rebuilt, every other proxy is the
bytes it was, meshes are read only for objects that go straight into those seven, and undoing
the edit is all hits), `an_edit_under_a_tight_budget_stays_on_its_chain`,
`adding_and_removing_an_object_rebuilds_its_chain`,
`a_changed_mesh_rebuilds_the_proxies_above_every_object_that_uses_it`,
`an_edit_that_leaves_a_proxy_as_it_was_stops_there`,
`the_cached_cook_is_bit_identical_for_any_input_order_and_worker_count` (five shuffles on 1, 2,
3, 8 and 64 workers, each into an empty cache), `every_proxy_step_double_cooks_to_the_same_bytes`
(the determinism job, and the cook's own sample at 100% on misses and on hits),
`a_shared_cache_serves_another_machine_of_the_same_kind` (and not one of another kind),
`a_failed_step_names_its_cell_and_caches_nothing`.

**Settings.** None. The cache, its shared address, the double-cook sample and the worker
count are the asset pipeline's (`ddc.*`, `cook.verify_sample_pct`, `cook.workers`), carried by
the `StepRunner` the cooker hands over.

**Done when.** `cargo test -p euc_world -p euc_world_cook`, `cargo run -p xtask -- check-deps`
and `cargo run -p xtask -- ci` pass.

**Review.** The recipe holds everything `build_proxy` reads but the children and the mesh
bytes, and the mesh bytes are checked against it. No step output depends on the worker count
or on what else is in the cache. The gate test fails if a proxy's key takes in anything
outside its own children (the whole source list, say).

**Built (review).** As above. Choices
made here, for a person to confirm:
- **Keyed by content hashes, not by mesh bytes.** `StepInputs` takes bytes, and hashing every
  mesh of the world on every cook would cost what the cache is meant to save. The recipe names
  each mesh by the hash of its cooked bytes and the step checks what it reads against it. This
  is the one place the step reads something that is not a declared input, and the check is
  what keeps it honest.
- **A parent is keyed by its children's bytes**, not by their keys. That costs one hash of
  each child proxy per cook, and buys the early stop: an edit that does not change a proxy
  does not rebuild what is above it.
- **Per-host determinism.** The mesh cook treats meshoptimizer's reordering as strict; the
  simplifier does far more floating-point work, and nothing here can show two kinds of host
  agree. A team on one kind of machine shares everything; a mixed team shares per kind.
- **The cost of an edit** is one proxy per level: seven steps in the default grid, each
  merging at most its direct objects and four child proxies of at most
  `world.hlod_max_triangles`. It does not grow with the world. The budget row (20 s target,
  60 s limit) is a cook-farm metric on real content and is not measured here.
- **Removed proxies stay in the cache** until the cache's own size cap evicts them; undoing
  an edit is all hits.
- Not built: handing the `Cooker`'s runner to this cook from `eucalyptus-cook` (no command
  cooks a world yet), and reporting why a proxy was rebuilt.

Still open:
- Carried to WPART-28 (delegated review, Decision Maker, 2026-11-21): measure the incremental rebuild on the P4 world's cook and compare with the budget row (20 s target, 60 s hard limit); it has no bench here.
- Person check (delegated, Decision Maker, 2026-11-21): per-host keys for HLOD proxies confirmed (host tag ARCH-OS plus maths fingerprint, euc_asset_pipeline cook.rs:709 to :720); a strict step waits for a cross-host agreement run: met, reviews/done-sweep/batch14-ruling-b.md B4.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-b.md` B4, with the per-host check met (delegated) and WPART-28 filed for the rebuild measurement; record `reviews/done-sweep/WPART-19.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### WPART-20 HLOD at level 2 and above: impostors by reference

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-19 | done |

**Goal.** From the impostor level up (level 2 by default), an object that has an impostor
asset is drawn as that impostor: the proxy's descriptor lists where, and the merged mesh holds
only what has no impostor. The cook names impostor assets by `AssetId` and never bakes one.

**Read first.** Module spec: What to build item 10, "HLOD" ("Geometry bakes the impostors;
this cook only references them by `AssetId`"), the geometry row of Integration points.
WPART-08 and WPART-19 above. Geometry's build spec, GEOM-05 (the impostor baker: an outline,
not built). `euc_world/src/hlod.rs`, `euc_world_cook/src/hlod.rs` and `hlod_cache.rs`.

**Change.**
- `euc_world/src/hlod.rs`, `lib.rs`: `HlodImpostor`; `HlodDesc` version 2 with the impostor
  list, and a descriptor with no mesh.
- `euc_world_cook/src/hlod.rs`: `HlodSource::impostor`, `HlodSettings::impostor_level`,
  `HlodProxyStats::impostors`, placement in `build_proxy`, the second build below the impostor
  level in `walk_levels`, the manifest's dependencies. `hlod_cache.rs`: the recipe's flag and
  each object's impostor; `HLOD_STEP_VERSION` 2.
- `euc_world_cook/tests/hlod_impostors.rs` (new); `tests/common/mod.rs`.
- `world-partition.settings.ron`: `world.hlod_impostor_level`.

No crate edge to geometry, and no new dependency.

**API.**

```rust
// euc_world
pub const HLOD_DESC_VERSION: u16 = 2;
pub struct HlodImpostor {
    pub asset: AssetId,
    pub position: [f32; 3], // from the cell's hlod_origin
    pub rotation: [f32; 4], // unit quaternion, x y z w
    pub scale: [f32; 3],
}
impl HlodImpostor {
    /// By asset, then position, rotation and scale: the order a descriptor stores them in.
    pub fn order(&self, other: &HlodImpostor) -> std::cmp::Ordering;
}
pub struct HlodDesc { /* as WPART-08, and: */ pub impostors: Vec<HlodImpostor> }
// HlodDesc::mesh is AssetId::NONE for a proxy of impostors alone.

// euc_world_cook
pub struct HlodSource { /* as WPART-08, and: */ pub impostor: Option<AssetId> }
pub struct HlodSettings { /* as WPART-08, and: */ pub impostor_level: u8 } // default 2
pub struct HlodProxyStats { /* as WPART-08, and: */ pub impostors: u32 }
// HlodProxy::mesh is empty for a proxy of impostors alone.
```

**Steps.**
1. An object says whether it has an impostor (`HlodSource::impostor`); what bakes it, and
   which objects get one, is geometry's and the content's business. `Some(AssetId::NONE)` is
   refused.
2. A proxy at or above `impostor_level` places each such object: asset, position from the
   cell's `hlod_origin` (subtracted in `f64`), rotation and scale. The object's triangles stay
   out of the mesh. The size floor of WPART-08 applies before either. The object still counts
   in `source_count`, and the eight corners of its mesh's box, placed, widen the proxy's
   bounds.
3. A parent copies its children's impostors, moved by the difference of the two origins, and
   widens its bounds by each such child's bounds. Impostors are sorted by
   `HlodImpostor::order`, so the list does not depend on the order of objects or children.
4. Below `impostor_level` a proxy merges everything, so it cannot hand its parent the objects
   apart. A cell below the level with an impostor object under it is therefore built twice:
   the proxy that is shown (children's shown proxies, everything merged) and the proxy its
   parent is built from (children's upward proxies, impostors placed). The second is never
   listed in the manifest. With the default level that is level 1 only, and only where such an
   object is.
5. A proxy whose content is all impostors has no mesh: `HlodProxy::mesh` is empty,
   `HlodDesc::mesh` is the zero id with no triangle and no material, and the manifest lists
   the descriptor alone. Impostor assets are added to the cell's dependencies beside the
   materials, each once.
6. `HlodDesc` version 2: the reserved field is the impostor count, and 56 bytes per impostor
   follow the materials. `decode` checks the length in `u64`, every asset, every number
   finite, and the order.
7. The cache: the recipe carries each object's impostor and one flag, whether this proxy
   places impostors. The level itself is not in the recipe, so moving it keeps every step it
   does not change. The two builds of one cell are two steps that differ in the flag.
   `HlodCook::rebuilt` lists a cell once if either was cooked.

**Tests.** `euc_world/src/hlod.rs` (extended): the round trip with impostors and with no mesh,
the faults refused both ways (no mesh and no impostor, triangles without a mesh, an impostor
with no asset, a number that is not finite, impostors out of order, a count past the bytes),
truncation and 20,000 seeded cases. `euc_world_cook/tests/hlod_impostors.rs`:
`below_the_impostor_level_everything_is_merged`,
`from_the_impostor_level_up_an_object_with_an_impostor_is_placed_not_merged`,
`a_proxy_of_impostors_alone_has_no_mesh`, `the_impostor_level_is_a_setting`,
`every_proxy_places_each_impostor_object_below_it_once` (a seeded town of 300, against a scan,
at every level), `small_objects_are_left_out_as_impostors_too`,
`impostors_do_not_depend_on_the_order_of_the_sources`,
`the_cached_cook_places_the_same_impostors_and_rebuilds_only_the_chain_above_an_edit` (also
the double cook, the step count of the second builds, and moving the level),
`an_impostor_keeps_its_place_through_every_level` (52 km from the origin).

**Settings.** New, not live: `world.hlod_impostor_level` (1 to 16, default 2).

**Done when.** `cargo test -p euc_world -p euc_world_cook` and `cargo run -p xtask -- ci`
pass.

**Review.** `euc_world_cook` gains no dependency and names nothing of geometry's. An object
is never both merged and placed in one proxy, nor dropped between levels. The descriptor's
reader cannot be made to index past its bytes by any count.

**Built (review).** As above. Provisional on: WPART-19 (review). Choices made here, for a
person to confirm:
- **The bake is a dependency of the content, not of this code.** Geometry's impostor baker
  (GEOM-05) is an outline and nothing bakes an impostor today. This cook works without it: an
  object with no impostor asset is merged at every level, as in WPART-08. When GEOM-05 lands,
  whatever lists a world's objects fills in `HlodSource::impostor` with the baked asset's id,
  and the proxies above pick it up. Until then the impostor path is proved on asset ids alone.
- **Impostors are placements in the descriptor, not an atlas of the cell.** The spec's "HLOD"
  section says level 2+ is "octahedral impostors for buildings and trees"; one impostor asset
  per kind of object, placed many times, shares its atlas across the world and needs no
  per-cell bake. A runtime that wants one draw per cell can batch by asset: the list is
  sorted by it.
- **Impostors are kept to the top of the grid**, with no thinning by distance or size above
  the level where they enter. A 16 km proxy lists every impostor object under it (56 bytes
  each). Dropping small ones at high levels needs each impostor's size in the descriptor and
  is left for when WPART-09 shows what it costs.
- **Two builds below the impostor level**, only for cells with an impostor object under them.
  The alternative, keeping every proxy's impostor objects apart at every level, would make
  level 1 proxies carry a second mesh in the shipped data.
- **`world.hlod_impostor_level` may be 1**, though the spec has merged meshes at level 1: a
  sparse world of large objects can use impostors one level sooner. Above the grid's top it
  means never.
- **Terrain skirts** ("merged terrain skirts" at level 2+) are not here: terrain is not an
  HLOD source, and its tiles' own LODs are the terrain module's.
- The descriptor moved to version 2 with no reader for version 1: nothing shipped version 1.

Still open:
- Person check (delegated, Decision Maker, 2026-11-22): the `MHLD` version 2 format (the impostor record and the mesh-less proxy):
  accepted, one valid encoding with its length checked against its counts (`reviews/done-sweep/batch23-ruling-b.md` B7).
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-22): once GEOM-05 bakes impostors, cook a world whose objects name them and look at a level 2 proxy in WPART-09's runtime; nothing draws an impostor yet.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-b.md` B7, with one Person check made (delegated) and one carried to VER-23; record `reviews/done-sweep/WPART-20.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### WPART-09 HLOD runtime

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-08, WPART-06 | done |

**Goal.** The proxies the cook built are loaded near the sources, exactly one stands in for
each region whose content is not live, they fade in and out, and a cell the planner has
released stays active until its proxy is fully on screen. A fast aircraft over a slow disk
sees no hole.

**Read first.** Module spec: What to build item 11, "HLOD", "Cell state machine" (the last
bullet), invariant 2, WORLD-D4, the budget row for `fly_500`. `euc_world/src/hlod.rs`
(`HlodDesc`, the two payload kinds, `hlod_origin`), `stream.rs` (`CellActivator::may_deactivate`,
the payload loop in `Unloaded`), `activate.rs` (`WorldActivator`), `partition.rs`, `planner.rs`
(`PlannerSource`).

**Change.** `euc_world`: `src/hlod_runtime.rs` (new), `src/stream.rs` (a cell's own load skips
proxy payloads), `src/activate.rs` (`WorldActivator::holding`), `src/partition.rs`,
`tests/hlod.rs`.

**API.**

```rust
pub fn is_hlod_kind(kind: u64) -> bool;
pub fn has_content<B: AsRef<[u8]>>(manifest: &WorldManifest<B>, record: &CellRecord) -> bool;

pub struct HlodConfig {
    pub radius_m: [f32; 16],   // per proxy level; INFINITY = every proxy; negative = off
    pub min_screen_ratio: f32, // 1/64
    pub hysteresis: f32,       // 0.1
    pub fade_ticks: u32,       // 8
    pub retry_ticks: u32,      // 30
}
pub struct HlodDraw { pub cell: CellId, pub opacity: f32 }
pub struct HlodCounters { pub requests: u64, pub loaded: u64, pub dropped: u64,
    pub failures: u64, pub held_cell_ticks: u64 }

pub struct HlodRuntime { /* proxies, shown list, held set */ }
impl HlodRuntime {
    pub fn new(config: HlodConfig) -> Self;
    pub fn config(&self) -> &HlodConfig;
    pub fn counters(&self) -> HlodCounters;
    pub fn update<B: AsRef<[u8]>>(&mut self, tick: u64, sources: &[PlannerSource],
        streamer: &CellStreamer<B>, io: &mut dyn CellIo);
    pub fn is_resident(&self, cell: CellId) -> bool;
    pub fn desc(&self, cell: CellId) -> Option<&HlodDesc>;
    pub fn mesh_bytes(&self, cell: CellId) -> Option<&[u8]>;
    pub fn resident_count(&self) -> usize;
    pub fn shown(&self) -> &[HlodDraw];          // ascending by cell
    pub fn opacity(&self, cell: CellId) -> f32;
    pub fn holds(&self, cell: CellId) -> bool;
    pub fn held(&self) -> impl ExactSizeIterator<Item = CellId> + '_;
    pub fn is_represented<B: AsRef<[u8]>>(&self, cell: CellId, streamer: &CellStreamer<B>) -> bool;
}

impl<'a> WorldActivator<'a> { pub fn holding(self, hold: &'a dyn Fn(CellId) -> bool) -> Self; }
impl<B: AsRef<[u8]>> WorldPartition<B> {
    pub fn with_hlod(self, config: HlodConfig) -> Self;
    pub fn hlod(&self) -> &HlodRuntime;
}
```

**Steps.**
1. A cell's own load skips `hlod` and `hlod_desc` payloads. They are the runtime's, read
   through the same `CellIo`.
2. Residency: every proxy cell within its level's radius of a source (256 m cells to 3 km,
   512 m to 6 km, 1 km to 12 km, 2 km and larger always). A failed read is retried; a
   descriptor that does not decode, or names another cell, is given up on. A proxy out of
   range is dropped once it has faded out.
3. Selection, coarsest level first. A proxy is shown unless: a shown proxy above already
   covers it; everything below it is live (every content cell active and still wanted); it is
   too small on screen (cell size over distance below `min_screen_ratio`, with hysteresis); or
   its children can take over (each child cell's own content live, and each child's subtree
   live or with a resident proxy). One region is never under two shown proxies.
4. Fade: a shown proxy's opacity rises by `1 / fade_ticks` a tick, a hidden one's falls;
   `shown()` lists every proxy above 0.
5. The hold: a released, still-active content cell stays active while the proxy that will
   stand in for it is in range and usable but not fully in: fading, or still loading.
   Releasing the cell is what starts the fade, so the wait is one fade. A proxy that is out
   of range, broken, or resident but too small to show holds nothing.
6. `WorldPartition::update` runs plan, then the HLOD update, then the state machine with the
   hold. A server's partition has every proxy level off.

**Tests.** `tests/hlod.rs`: `proxy_payloads_are_never_part_of_a_cells_own_load`,
`a_standing_source_sees_live_cells_near_and_one_proxy_per_region_far`,
`a_proxy_fades_in_over_eight_ticks_and_the_cell_waits_for_it`,
`a_cell_is_held_while_its_proxy_is_still_loading`,
`a_proxy_out_of_range_or_broken_holds_nothing`, `a_failed_proxy_read_is_tried_again`,
`a_proxy_too_small_on_screen_is_not_shown_with_hysteresis`,
`levels_with_an_infinite_radius_keep_every_proxy_and_a_server_none`,
`fly_500_over_a_slow_disk_has_no_hole` (the gate: 500 km/h for 35 s with full content taking 4
to 6 s a read; every content cell within 1.5 km is active or under a fully faded-in proxy on
every tick), `without_proxies_the_same_flight_is_full_of_holes`,
`the_same_run_gives_the_same_proxies`, `a_world_without_proxies_asks_for_nothing`.

**Settings.** None change. `HlodConfig::default()` carries `world.hlod_hysteresis`' default;
the radii, the size ratio and the fade length have no setting yet.

**Done when.** `cargo test -p euc_world` and `cargo run -p xtask -- ci` pass.

**Review.** No content cell leaves `Active` while `holds` says it must stay. No two shown
proxies are one above the other. The gate fails with the proxies off.

**Built (review).** As above. Choices
made here:
- **Proxies follow cell states, not screen size.** The spec's selection by projected screen
  size would put a second set of thresholds beside the planner's radii, and the two could
  disagree into a hole or a double draw. Here a proxy shows exactly when what is below it is
  not live, and gives way to its children when they can cover the region; screen size only
  hides a proxy too small to matter.
- **This is the CPU side.** It decides, loads and holds; it draws nothing. `shown()` is what
  a render feature draws (the proxy mesh through geometry, the descriptor's impostors once
  GEOM-05 bakes them), in a client crate like `euc_terrain_render`: follow-up work, with the
  spec's golden screenshots.
- **The fade counts ticks, not frames**, so the hold is deterministic; a render feature can
  interpolate the opacity between ticks.
- **No `HlodSet` component.** The spec's per-group component would put the selection in the
  ECS; the runtime owns it beside the planner, and nothing else needs to query it yet.
- **Whether everything below a proxy is live is checked by walking its descendants**, stopping
  at the first cell that is not. That is cheap where it matters (a far proxy fails at once, a
  near one has few descendants) but is work per proxy per tick; counting from the state
  machine's transitions is the next step if the `euc.world.plan` span says so (WPART-14).
- The proxy's emissive night mask and a "cell group" coarser than one cell are not built.

Still open:
- Carried to WPART-27 (delegated review, Decision Maker, 2026-11-21): a look at proxies fading in a viewport once a render feature draws them, and the golden screenshots (module spec, Testing).
- The `fly_500` bot on the P4 world. VER-06 built the case (`euc_verify_bots::streaming`) and it
  has no hole on a generated 8 km city; the P4 game's world and a gate in `verify/gates/engine.ron`
  are left.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-b.md` B7, with WPART-27 filed and the viewport look carried to it; record `reviews/done-sweep/WPART-09.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### WPART-10 Data layers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-06 | done |

**Goal.** A data layer has a record (`DataLayer`: name, kind, priority, replicated, condition) and
one of three run-time states (inactive, loaded, active), set by hand, by a condition or, for a
replicated layer, by the server. Changing a layer's state on cells that are already active is a
diff: only that layer's payloads are read and activated, or deactivated and dropped; the cell
stays `Active` and its base content is neither despawned nor read again. Layers that hold the same
object override it in priority order, and what is live depends only on which layers are on.

**Read first.** Module spec: What to build item 9, the `DataLayer` block of the API sketch,
"Network messages" under Data formats, WORLD-D8, invariants 3 and 7. `euc_world/src/stream.rs`
(the request-time layer filter of WPART-03), `src/activate.rs` and `src/entities.rs` (WPART-06),
`src/manifest.rs` (`ManifestLayer`, a cell's `layers_mask`), `src/partition.rs`.

**Change.** `euc_world`: new `src/layers.rs` (records, conditions, the table), `src/stream/layers.rs`
(the per-cell layer slots of the state machine), `src/activate/layers.rs` (what each layer has
live, and overrides), `tests/layers.rs`; edits to `src/stream.rs` (layer states in place of the
loaded set, two defaulted `CellActivator` methods, the slot hooks), `src/activate.rs` (three
defaulted `CellPayloadKind` methods, per-layer bookkeeping), `src/partition.rs` (the table and its
hand-over to the streamer), `src/types.rs` (`WorldError::BadLayers`, serde on three types),
`src/lib.rs` (a `mod` line and re-exports); new dependency `serde`. No manifest or payload format
change, and no cook change.

**API.**

```rust
// ---------- layers.rs ----------
pub const LAYER_SEASONS: usize = 4;  pub const MAX_CONDITION_DEPTH: usize = 8;
pub enum LayerCondition { Manual, Always, HourRange { from: f32, to: f32 },
    Seasons { in_season: [bool; LAYER_SEASONS] }, Flag(String), Not(Box<LayerCondition>),
    All(Vec<LayerCondition>), Any(Vec<LayerCondition>) }
impl LayerCondition { pub fn holds(&self, context: &LayerContext) -> bool; }
pub struct LayerContext { pub hour: f32, pub season: u8, pub flags: BTreeSet<String> }
pub struct DataLayer { pub id: DataLayerId, pub name: String, pub kind: DataLayerKind,
    pub priority: i16, pub replicated: bool, pub condition: LayerCondition }
impl DataLayer { pub fn from_manifest(layer: ManifestLayer) -> Self;
    pub fn manifest_layer(&self) -> ManifestLayer; }
pub struct LayerStateMsg { pub layer: DataLayerId, pub state: LayerState, pub tick: u64 }
pub struct DataLayerTable;
impl DataLayerTable {
    pub fn new(role: PartitionRole, layers: Vec<DataLayer>) -> Result<Self, WorldError>;
    pub fn from_manifest<B: AsRef<[u8]>>(role: PartitionRole, manifest: &WorldManifest<B>) -> Self;
    pub fn from_ron(role: PartitionRole, text: &str) -> Result<Self, WorldError>;
    pub fn to_ron(&self) -> Result<String, WorldError>;
    pub fn check_against<B: AsRef<[u8]>>(&self, manifest: &WorldManifest<B>) -> Result<(), WorldError>;
    pub fn role(&self) -> PartitionRole;  pub fn len(&self) -> usize;  pub fn is_empty(&self) -> bool;
    pub fn get(&self, id: DataLayerId) -> Option<&DataLayer>;
    pub fn by_name(&self, name: &str) -> Option<&DataLayer>;
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&DataLayer, LayerState)> + '_;
    pub fn state(&self, id: DataLayerId) -> LayerState;
    pub fn is_overridden(&self, id: DataLayerId) -> bool;
    pub fn revision(&self) -> u64;
    pub fn override_order(&self) -> Vec<DataLayerId>;   // lowest first: priority, then id
    pub fn winner(&self, a: DataLayerId, b: DataLayerId) -> Option<DataLayerId>;
    pub fn priorities(&self) -> BTreeMap<DataLayerId, i16>;
    pub fn set_state(&mut self, id: DataLayerId, state: LayerState, tick: u64) -> Result<(), WorldError>;
    pub fn clear_override(&mut self, id: DataLayerId);
    pub fn evaluate(&mut self, tick: u64, context: &LayerContext) -> usize;
    pub fn drain_messages(&mut self) -> std::vec::Drain<'_, LayerStateMsg>;  // server
    pub fn replicated_states(&self, tick: u64) -> Vec<LayerStateMsg>;        // server, for a joiner
    pub fn apply_message(&mut self, message: LayerStateMsg) -> bool;         // client
}

// ---------- stream.rs, stream/layers.rs ----------
pub trait CellActivator { /* as before, plus, both defaulted to Done: */
    fn activate_layer(&mut self, cell: CellId, layer: DataLayerId, payloads: &[LoadedPayload],
        budget: &mut ActivationBudget) -> Result<StepProgress, WorldError>;
    fn deactivate_layer(&mut self, cell: CellId, layer: DataLayerId,
        budget: &mut ActivationBudget) -> StepProgress;
}
pub struct LayerChange { pub tick: u64, pub cell: CellId, pub layer: DataLayerId, pub state: LayerState }
pub struct LayerCounters { /* requests, reads_done, cancelled, read_failures, failed, activated,
    deactivated */ }
impl<B: AsRef<[u8]>> CellStreamer<B> {
    pub fn set_layer_state(&mut self, layer: DataLayerId, state: LayerState);
    pub fn set_layer_loaded(&mut self, layer: DataLayerId, loaded: bool); // Active or Inactive
    pub fn layer_state(&self, layer: DataLayerId) -> LayerState;
    pub fn layer_states(&self) -> impl Iterator<Item = (DataLayerId, LayerState)> + '_;
    pub fn cell_layer_state(&self, cell: CellId, layer: DataLayerId) -> LayerState;
    pub fn layer_failure(&self, cell: CellId, layer: DataLayerId) -> Option<&str>;
    pub fn layers_settled(&self) -> bool;
    pub fn layer_counters(&self) -> LayerCounters;
    pub fn drain_layer_changes(&mut self) -> std::vec::Drain<'_, LayerChange>;
}

// ---------- activate.rs, activate/layers.rs ----------
pub trait CellPayloadKind { /* as before, plus: */
    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World); // default: on_activate
    fn on_layer_deactivate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World); // default: nothing
    fn on_layer_unloaded(&mut self, cell: CellId, layer: DataLayerId, world: &mut World);   // default: nothing
}
pub struct CellLayerActivated { pub cell: CellId, pub layer: DataLayerId }    // Event
pub struct CellLayerDeactivated { pub cell: CellId, pub layer: DataLayerId }  // Event
pub struct ActivationCounters { /* as before, plus overrides_applied, overrides_restored,
    override_components_skipped */ }
impl Activation {
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16);
    pub fn layer_entities(&self, cell: CellId, layer: DataLayerId) -> &[Entity];
    pub fn overridden_entities(&self, cell: CellId) -> usize;
}

// ---------- partition.rs, types.rs ----------
impl<B: AsRef<[u8]>> WorldPartition<B> {
    pub fn set_layer_table(&mut self, table: DataLayerTable) -> Result<(), WorldError>;
    pub fn layers(&self) -> &DataLayerTable;
    pub fn layers_mut(&mut self) -> &mut DataLayerTable;
    pub fn set_layer_state(&mut self, layer: DataLayerId, state: LayerState, tick: u64) -> Result<(), WorldError>;
    pub fn layer_state(&self, layer: DataLayerId) -> LayerState;
    pub fn evaluate_layers(&mut self, tick: u64, context: &LayerContext) -> usize;
    pub fn layers_settled(&self) -> bool;
}
pub enum WorldError { /* as before, plus */ BadLayers(String) }
```

**Steps.**
1. **States.** The streamer keeps a state per layer. A cell requested afterwards reads the
   payloads of every layer that is `Loaded` or `Active` with its base content. When it starts
   activating, what was read is sorted: base content, then each active layer by priority then
   id, goes to the activator in one call, as before; a `Loaded` layer's bytes are kept staged;
   a layer switched off since the request is dropped.
2. **The diff.** An `Active` cell whose layers are stale (a layer epoch says so, so an idle cell
   costs one comparison a tick) walks the layers in its `layers_mask`. Per cell and layer a slot
   goes `Reading → Staged → Activating → Active` and back through `Deactivating`; `Staged` is
   the `Loaded` state. Reads are cancelled when the layer goes off or the cell goes, time out and
   retry with the cell machine's backoff, and a layer out of retries or refused by the activator
   is failed on that cell until it is switched off and on. An active layer keeps no bytes, so
   `Active → Loaded` reads that layer again. The cell makes no transition for any of it.
3. **Activation.** `Activation` records what each layer spawned on a cell. `activate_layer` stages
   the layer's payloads with their kinds (`on_loaded`, then `on_layer_activate`), spawns its
   entities within the budget and sends `CellLayerActivated`; `deactivate_layer` is the reverse.
   A whole cell going takes its layers with it through the cell callbacks alone.
4. **Overrides.** For each guid, the sources are the base payload and the active layers of the
   cell that hold it, in override order. The lowest source owns the entity, which has exactly
   that source's components; each higher source's values win on the components the entity has.
   A component the owner lacks is not added (the ECS cannot remove a component by path, so it
   could not be undone) and is counted. When the owner leaves or a source arrives below it, the
   entity is spawned again from the new owner, so the result is what a fresh load gives. An
   entity that is live but not the cell's is left alone, as in WPART-06.
5. **Records and conditions.** `DataLayerTable` holds the records and states. `evaluate` sets
   every conditioned layer from a caller-filled `LayerContext` (hour, season, flags);
   `set_state` on a conditioned layer is an override until `clear_override`. A replicated layer
   is the server's: on a client its condition is not evaluated and `set_state` is refused; the
   server queues a `LayerStateMsg` per change and a client applies them, ignoring one older than
   the last. `WorldPartition` builds the table from the manifest, takes a richer one from RON
   after `check_against`, and hands its states to the streamer whenever they change.

**Tests.** `tests/layers.rs`. The table: `conditions_hold_by_hour_season_and_flag`,
`a_table_refuses_records_it_cannot_run`, `a_table_round_trips_and_is_checked_against_the_manifest`,
`conditions_switch_layers_and_an_override_holds_until_cleared`,
`a_replicated_layer_is_the_servers_to_decide`, `the_override_order_is_priority_then_id`. On live
cells: `a_night_layer_toggles_without_the_base_being_despawned_or_read_again` (the gate: three
toggles, the same base entities alive with their values, the base asset read once, no cell
transition, only the layer's entities ever despawned),
`a_cell_requested_with_the_layer_on_comes_up_with_it_in_one_load`,
`a_loaded_layer_is_staged_and_goes_live_without_another_read`,
`a_layer_the_cell_has_nothing_in_costs_nothing`,
`an_override_changes_an_entity_of_the_cell_and_is_put_back`,
`the_highest_active_layer_wins_whatever_the_order_of_switches`,
`an_override_does_not_add_a_component_the_entity_lacks`,
`a_layer_does_not_override_an_entity_that_is_not_the_cells`,
`a_layer_switch_is_sliced_by_the_activation_budget`,
`switching_off_while_the_layer_is_coming_cancels_or_undoes_it`,
`a_failed_layer_read_is_retried_then_fails_until_switched_off_and_on`,
`a_layer_payload_that_does_not_decode_fails_the_layer_not_the_cell`,
`a_cell_that_goes_takes_its_layers_with_it`,
`a_payload_kind_is_told_when_a_layer_comes_and_goes_on_a_live_cell`,
`random_layer_switches_end_where_a_fresh_load_does` (property: 60 seeded runs of cells coming and
going and three layers moving between all three states on slow, jittery, failing IO with a small
slice; what is live at the end equals a fresh load of the same cells and states, no guid is ever
live twice, and no wanted cell leaves `Active`), `the_same_seed_gives_the_same_layer_changes`,
`the_partition_switches_layers_by_condition_around_a_source`.

**Settings.** None: the module has no layer setting, and no key becomes live.

**Done when.** `cargo test -p euc_world`, `cargo run -p xtask -- check-server` and
`cargo run -p xtask -- ci` pass.

**Review.** The gate fails if a layer switch sends the cell through `Deactivating`. `euc_world`
still names no component type: overrides go through `get_value` and `set_value` by path. No
`HashMap` and no clock in the new files. A cell with no stale layer does no layer work.

**Built (review).** As above. Differences from the module
spec's sketch and choices made here:
- **A layer's records come from two places.** The manifest already lists id, kind, priority and
  replicated; it has no room for a name or a condition, and its format is not changed here. The
  rest is a RON list of `DataLayer` records (`DataLayerTable::from_ron`), checked against the
  manifest. `DataLayer` is not a `Reflect` asset yet: nothing in this module is, and the
  condition tree needs `Box`, which reflection does not have.
- **Conditions read plain data.** `euc_world` has no clock and may not depend on time-weather or
  gameplay (both depend on it), so the caller fills a `LayerContext`. Seasons are four indices
  the caller maps its calendar onto.
- **Loaded means staged bytes, nothing live**, per cell. An active layer keeps no bytes, so
  going back to `Loaded` costs one read of that layer; keeping every active layer's bytes would
  double its memory for a rare switch.
- **Overrides are order-independent by construction** (step 4), which costs a respawn of a
  shared entity when its owner changes: its guid stays and its `Entity` id changes. The
  alternative, first-come ownership, made the world depend on the order of switches.
- **An override changes components and does not add them.** Lifting that needs
  `World::remove_value` by path in `euc_ecs`. A layer cannot hide a base object either; put the
  object in a layer that is on when it should show.
- **Payload kinds get three new callbacks with defaults**, so the kinds other modules already
  have keep compiling: by default a layer that arrives on a live cell is made live with
  `on_activate`, and its data stays until the cell goes. A kind whose data must leave with its
  layer implements all three.
- **`CellActivated` is not sent for a layer switch**; `CellLayerActivated` and
  `CellLayerDeactivated` are, and `LayerChange` is the streamer's log of the same.
- **The table decides, the streamer follows.** `WorldPartition` hands the table's states over
  each time they change, so a state set on its streamer directly is replaced; standalone
  streamers still use `set_layer_state`.
- `LayerStateMsg` is plain data: replication carries it (the spec's server event), and
  `replicated_states` gives a joining client the current states. Nothing in `euc_replication`
  sends it yet.
- Not built: `StreamingSource::layers` (extra layers one source needs) is still not read by
  the planner; it needs per-cell wanted layers and is left to a later package. A layer switch
  has no IO priority of its own: its reads carry the cell's due tick.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): the three-state semantics and the override rule (lowest source owns, higher sources win on its components, order base then priority then id, independent of switch order): met; adding and removing components waits for ECS-28, reviews/done-sweep/batch13-ruling-b.md B5.
- ECS-28 (`World::remove_value` by component path) lifts "an override changes components and does not add them".

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-b.md` B5, with the person check met (delegated), ECS-28 filed and WPART-24 widened to the layer path; record `reviews/done-sweep/WPART-10.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### WPART-11 Level instances

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-06, WPART-10 | done |

**Goal.** A sub-level is cooked once and placed many times. A level instance places a cooked
level in a cell, or inside another level to depth 4, with a transform and overrides; at
activation its entities are spawned with guids derived from the instance's at each level of
nesting, their components placed in the world and the overrides patched in.

**Read first.** Module spec: What to build item 14, "Level instances" with its Resolution
paragraph (binding), the `LevelInstance` block of the API sketch, invariant 7.
`euc_ecs::EntityGuid::derive`; `euc_reflect::Patch`; `euc_world/src/entities.rs` and
`src/activate.rs` (WPART-06), `src/activate/layers.rs` (WPART-10);
`euc_world_cook/src/entities.rs`.

**Change.** `euc_world`: new `src/instance.rs` (the two formats, their readers, the transform,
the expansion), `src/activate/instances.rs` (spawning), `tests/instances.rs`; edits to
`src/activate.rs` (staging the two built-in kinds, the placer registry, two counters) and
`src/activate/layers.rs` (the same for a layer's list), `src/partition.rs` (one passthrough),
`src/types.rs` (`WorldError::BadInstances`), `src/lib.rs` (a `mod` line and re-exports).
`euc_world_cook`: new `src/instances.rs` and `tests/instances.rs`; `src/lib.rs` (a `mod` line and
re-exports). No change to the manifest or the entity payload.

**API.**

```rust
// ---------- euc_world: instance.rs ----------
pub const INSTANCES_KIND: &str = "instances";   pub const LEVEL_KIND: &str = "level";
pub const INSTANCE_LIST_MAGIC: [u8; 4] = *b"MLIN";  pub const LEVEL_MAGIC: [u8; 4] = *b"MLVL";
pub const INSTANCE_FORMAT_VERSION: u16 = 1;
pub const MAX_INSTANCE_DEPTH: u8 = 4;           pub const MAX_EXPANDED_INSTANCES: usize = 65_536;
pub const MAX_EXPANDED_OVERRIDES: usize = 4 * MAX_EXPANDED_INSTANCES;   // done sweep, batch 13
pub mod instance_layout { LIST_HEADER_LEN = 16; LEVEL_HEADER_LEN = 24; RECORD_LEN = 72; }

pub struct InstanceTransform { pub position: WorldPos, pub rotation: Quat, pub scale: f32 }
impl InstanceTransform {
    pub const IDENTITY: Self;
    pub fn at(position: WorldPos) -> Self;
    pub fn vector(&self, local: DVec3) -> DVec3;      // scaled and rotated, in f64
    pub fn point(&self, local: DVec3) -> WorldPos;    // and moved
    pub fn orientation(&self, local: Quat) -> Quat;
    pub fn length(&self, local: f32) -> f32;
    pub fn then(&self, inner: &InstanceTransform) -> InstanceTransform;
}
pub struct LevelInstance { pub level: AssetId, pub transform: InstanceTransform, pub depth: u8,
    pub parent: Option<EntityGuid> }                  // Component
pub trait InstancePlacer: Send + Sync + 'static {    // also any matching closure
    fn place(&self, value: &mut Value, transform: &InstanceTransform) -> Result<(), String>;
}
pub struct InstanceRecord<'a> { pub guid: u64, pub level: AssetId, pub transform: InstanceTransform, .. }
impl InstanceRecord<'_> { pub fn override_count(&self) -> usize;
    pub fn overrides(&self) -> impl Iterator<Item = InstanceOverrideRef<'_>>; }
pub struct InstanceOverrideRef<'a> { pub type_path: &'a str, pub patch: &'a [u8], .. } // path()
pub struct InstanceList<'a>;   // parse, len, is_empty, get, iter
pub struct LevelPayload<'a>;   // parse, entities() -> &EntityPayload, instances() -> &InstanceList
pub struct ExpandedInstance { pub guid: EntityGuid, pub parent: Option<EntityGuid>,
    pub level: AssetId, pub transform: InstanceTransform, pub depth: u8 }
pub struct ExpandedOverride { pub type_path: String, pub patch: Patch, pub depth: u8 }
pub struct InstanceExpansion { pub instances: Vec<ExpandedInstance>,
    pub overrides: BTreeMap<u64, Vec<ExpandedOverride>> }  // overrides_of(guid)
pub fn expand_instances<'a>(list: &InstanceList<'_>,
    level: &dyn Fn(AssetId) -> Option<&'a [u8]>) -> Result<InstanceExpansion, WorldError>;
pub fn derive_instance_guid(instance: u64, local: u64) -> u64;

impl Activation { pub fn register_instance_placer(&mut self, type_path: &str,
    placer: Box<dyn InstancePlacer>) -> Result<(), WorldError>; }   // and on WorldPartition
pub struct ActivationCounters { /* plus instances_spawned, instance_overrides_applied */ }
pub enum WorldError { /* plus */ BadInstances(String) }

// ---------- euc_world_cook: instances.rs ----------
pub struct InstanceOverride { pub path: Vec<u64>, pub type_path: String, pub patch: Patch }
pub struct InstanceDesc { pub guid: u64, pub level: AssetId, pub transform: InstanceTransform,
    pub overrides: Vec<InstanceOverride> }
pub struct InstanceListBuilder;  // new, add, len, is_empty, levels, finish -> MLIN bytes
pub struct LevelBuilder { pub entities: EntityPayloadBuilder, pub instances: InstanceListBuilder }
                                 // new, finish -> MLVL bytes
pub struct InstanceCheck { pub instance_guids: Vec<u64>, pub entity_guids: Vec<u64>,
    pub levels: BTreeSet<AssetId> }
pub fn check_instances(list: &[u8], levels: &BTreeMap<AssetId, Vec<u8>>, placed: &[u64])
    -> Result<InstanceCheck, InstanceError>;
pub enum InstanceError { ZeroGuid, NoLevel(u64), InstanceConflict(u64), BadTransform { .. },
    BadOverridePath { .. }, EmptyTypePath { .. }, OverrideConflict { .. }, TooMany(&'static str),
    Entities(EntityPayloadError), Unreadable(String), Expansion(WorldError), DuplicateGuid(u64),
    UnusedOverride { .. } }
```

**Steps.**
1. **Formats.** A cooked level (`MLVL`) holds the sub-level's entities as an entity payload
   with guids local to the level, and the instance records placed inside it. A cell's own
   instances are an instance list (`MLIN`). A record is 72 bytes (guid, level asset, position
   in `f64`, rotation, uniform scale) plus its overrides, each a path of local guids, a
   component path and a `euc_reflect` patch. Both have one valid encoding, are checked once by
   a reader that never panics, and are written by a builder that takes content in any order.
2. **Shared, not copied.** A level is one asset. Every cell that holds an instance of it lists
   that asset as a payload of kind `level`, with one for each level nested in it, beside the
   cell's list of kind `instances`; both kinds are built in, like `entities`. The streamer and
   the manifest need no change: the same asset in many cells is already allowed.
3. **Expansion** (`expand_instances`, used by the cook's check and by activation): depth first,
   each list ascending by guid. An instance placed in a cell keeps its record's guid; a nested
   one gets `derive(outer instance guid, its local guid)`; transforms compose. An override's
   path is walked with the same derivation to the guid of the entity it changes. Nesting past
   depth 4 is `InstanceDepth`, which also stops a level that places itself.
4. **Activation.** The cell's list is expanded when the cell is staged, before anything is
   spawned, so a missing or damaged level fails the cell with nothing to undo. Then, sliced by
   the activation budget after the cell's own entities: each instance's own entity (its guid
   and a `LevelInstance` component), then its level's entities with guid
   `derive(instance guid, local guid)`. Each component's value is decoded, given to the
   `InstancePlacer` registered for its path if there is one, patched by the overrides for that
   entity and component (the deepest instance's first, so the outermost placement wins), and
   set through reflection. A derived guid that is already live is skipped and counted, never a
   failure. The entities join the cell's list, or the layer's when the list is a layer's.
5. **The cook's check** (`check_instances`) expands a list as activation will and refuses a
   guid used twice among instances, their entities and the directly placed objects it is given,
   a missing level, nesting past the limit and an override that names nothing. It returns the
   expanded guids and the levels the cell must list.

**Tests.** `euc_world/tests/instances.rs`: `transforms_place_and_compose`,
`an_instance_spawns_its_level_with_derived_guids_at_its_transform`,
`three_thousand_instances_share_one_cooked_payload` (the gate: 3,000 placements over two cells,
72 bytes each, the level's asset read once per cell, 12,000 entities with distinct guids),
`nested_instances_derive_again_at_every_level`, `nesting_goes_four_deep_and_no_deeper`,
`overrides_patch_components_and_the_outermost_placement_wins`,
`instance_spawning_is_sliced_and_undone_part_way`,
`an_instance_entity_that_is_already_live_is_skipped_not_failed`,
`a_cell_whose_instances_do_not_expand_fails_before_anything_spawns`,
`instances_in_a_layer_come_and_go_with_it`,
`the_instance_kinds_and_placers_are_registered_once`, `the_same_content_spawns_the_same_way`.
`euc_world_cook/tests/instances.rs`: `a_level_and_a_list_read_back_what_was_written`,
`the_bytes_do_not_depend_on_the_order_of_the_cook`, `bad_instances_are_refused_by_the_writer`,
`damaged_bytes_never_panic_the_readers` (every truncation, and 20,000 seeded byte changes),
`check_instances_lists_what_the_world_will_hold`,
`check_instances_refuses_what_would_not_expand_cleanly`.

**Settings.** None.

**Done when.** `cargo test -p euc_world -p euc_world_cook`, `cargo run -p xtask -- check-server`
and `cargo run -p xtask -- ci` pass.

**Review.** No entity of an instance ever holds a level's local guid. `euc_world` names no
component type: placement goes through `InstancePlacer` by path. The readers allocate nothing a
count in the bytes asks for before the bytes are checked to hold it.

**Built (review).** As above. Differences
from the module spec's sketch and choices made here:
- **A sub-level is one cooked payload, not "its own cell manifest".** The spec's wording would
  have a level be a small world with cells of its own. A level here is a single entity payload
  plus nested instances, which is what a building, a camp or a petrol station is; it streams
  with the host cell that lists it. A sub-level large enough to need its own cells is not
  built: it would be a second manifest streamed by the host's planner.
- **The transform is applied by registered placers.** The spec says entities are "spawned with
  the instance transform applied", but invariant 7 forbids this crate from knowing which
  component is a position. Whoever owns such a component registers an `InstancePlacer` for its
  path; a component with none is spawned as authored. The transform is a position in `f64`, a
  rotation and a uniform scale, composed in `f64`, so a level placed far from the origin keeps
  its precision.
- **Overrides are patches by local-guid path**, one per entity and component, stored on the
  instance record. They are applied after placement, so an override of a position sets the
  world value. The outermost placement wins.
- **`LevelInstance` is a marker on the instance's own entity** (level, composed transform,
  depth, parent), not the authoring record of the sketch: the overrides stay in the cooked
  list. A top-level instance keeps its record's guid, as a placed object; only what is inside
  an instance is derived.
- **The level's bytes are found among the cell's payloads**, so a layer's instance list needs
  its levels listed under that layer too; `check_instances` gives the cook the set.
- **Caps**: depth 4 (the spec's), 65,536 expanded instances per list, 262,144 expanded
  overrides per list (`MAX_EXPANDED_OVERRIDES`), 65,535 overrides per record.
- **Fixed in the done sweep** (reviews/done-sweep/batch13-ruling-b.md B6). `expand_instances`
  re-parsed a level for every instance of it and kept a decoded copy of its overrides each
  time, so about 4 MB of nested levels could ask for over 4 GB. It now parses each level once
  for the call, decodes each override in the input once, and every instance that repeats a
  level's override shares that copy (`ExpandedOverride` holds `Arc<str>` and `Arc<Patch>`).
  The expanded overrides are capped at `MAX_EXPANDED_OVERRIDES`, past which the list is
  refused with `WorldError::Budget`, like the instance cap. `check_instances` in the cook parses
  each level once too. No format changes. Tests: `tests/instance_alloc.rs` (its own binary,
  with the counting allocator) expands a cell whose three nested levels repeat 49 overrides of
  16 KiB to 4,369, and bounds what the expansion keeps by the input's bytes twice over plus
  256 bytes for each instance and override placed (a copy per instance would keep about
  70 MB), and its allocations by two for each instance and override placed (parsing a level
  again for each instance makes over ten); `overrides_repeated_past_the_cap_are_refused` expands 64 overrides on each of 4,096
  placements (the cap exactly) and refuses 65. Activation still parses an instance's level
  each time it spawns a slice of it, inside the activation budget.
- The cook side is new files only, and writes bytes: nothing registers the two kinds with the
  asset pipeline or adds the payload records to a manifest for the caller. `LevelInstance` is
  not `Reflect`, like the rest of the module.
- Layer overrides (WPART-10) do not reach into instances: an entity a layer shares with an
  instance by guid is treated as the cell's, and the instance's own entities are never
  respawned by a layer switch.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): MLVL and MLIN version 1 (16- and 24-byte headers with zero padding, 72-byte records, override paths of at most 4 non-zero local guids, sorted guids and overrides, exact ends): met, reviews/done-sweep/batch13-ruling-b.md B6.
- Person check (delegated, Decision Maker, 2026-11-21): a sub-level is one cooked payload streamed with its host cell, for v1; a sub-level with cells of its own is not scheduled: confirmed, reviews/done-sweep/batch13-ruling-b.md B6.
- No game registers placers yet; the P4 game's transform component needs one.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-b.md` B6 (held on the expansion's allocation), its fix 281319c (each level parsed once per call, overrides shared and capped) approved in `reviews/b13-fixes-pr547-review.md`, with both person checks met (delegated) and WPART-24 widened to the instance path; record `reviews/done-sweep/WPART-11.md`; merged in #547 (main 0a6615c9, parents 9a64816a and f83b4990, the Decision Maker's clearance at f83b4990 on 9a64816a), with the PR's logs `ci-logs/b13-ci-66948c60.log` (full gate, "ci ok", no skips), `ci-logs/b13-dbg-66948c60.log`, `ci-logs/b13-oldcode-66948c60.log`, `ci-logs/b13-mutations-66948c60.log` and `ci-logs/b13-targeted-f83b4990.log` at the merged head. Every dependency is `done`.

### WPART-12 Spatial index and queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-01 | done |

**Goal.** A `SpatialIndex` holds the world bounds of active entities in a loose quadtree on the
cell grid and takes one insert, move or removal at a time. `SpatialQuery` answers the coarse
questions over it: the cell at a point, the cells a box or a ray touches, and the entities in a
sphere, a box or a view volume or nearest a point, in an order that never depends on how the
index was filled.

**Read first.** Module spec: What to build item 15, the API sketch (Spatial queries), the budget
row "Spatial query: sphere 50 m in dense city", Evolution path v1 and v2, the `rstar` row of
"Open-source starting points", and the Risks note on a shared spatial crate. WPART-01 above
(`GridDesc::assign` and loose bounds). `crates/world/euc_world/src/grid.rs`; `Entity` in
`euc_ecs/src/lib.rs`; `DAabb`, `WorldPos` and `Rng` in `euc_math/src/lib.rs`; a budget bench
(`crates/world/euc_tilemap/tests/bench_path_cost.rs`) and `euc_verify_harness::bench`.

**Change.**
- `crates/world/euc_world/src/spatial.rs` (new): the index, the trait and their small types.
- `crates/world/euc_world/src/lib.rs`: the `mod` line and re-exports.
- `crates/world/euc_world/tests/spatial.rs` (new): the property tests.
- `crates/world/euc_world/tests/bench_sphere_query.rs` (new): the budget bench.
- `crates/world/euc_world/Cargo.toml`: dev-dependency `euc_verify_harness`.
- `world-partition.settings.ron`: `world.index_subdivisions`.

No third-party crate: the index is in-house, not a wrapper over `rstar` (decided when this WP
was expanded).

**API.**

```rust
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct QueryMask(pub u32);
impl QueryMask {
    pub const ALL: QueryMask;  // u32::MAX
    pub const NONE: QueryMask; // 0
    pub const fn bit(n: u32) -> QueryMask;
    pub const fn matches(self, filter: QueryMask) -> bool; // they share a bit
    pub const fn union(self, rhs: QueryMask) -> QueryMask;
}

/// Inner side: normal · p + d >= 0.
pub struct WorldPlane { pub normal: DVec3, pub d: f64 }
impl WorldPlane {
    pub fn from_point_normal(point: WorldPos, normal: DVec3) -> WorldPlane;
    pub fn signed_distance(self, p: WorldPos) -> f64;
}
pub struct WorldFrustum { pub planes: [WorldPlane; 6] }
impl WorldFrustum {
    pub fn perspective(eye: WorldPos, forward: DVec3, up: DVec3, fov_y_rad: f64, aspect: f64,
        near_m: f64, far_m: f64) -> WorldFrustum;
    /// False only when the box is wholly outside one plane.
    pub fn intersects(&self, bounds: DAabb) -> bool;
}

pub fn distance_squared_to_bounds(p: WorldPos, bounds: DAabb) -> f64;

pub struct CellRayHit { pub cell: CellId, pub enter_m: f64, pub exit_m: f64 }

/// Every query clears `out`. Entity lists are sorted by `Entity::to_bits`.
pub trait SpatialQuery: Send + Sync {
    fn cell_at(&self, pos: WorldPos, level: u8) -> CellId;
    fn cells_overlapping(&self, bounds: DAabb, out: &mut Vec<CellId>);
    fn entities_in_sphere(&self, centre: WorldPos, radius_m: f32, filter: QueryMask,
        out: &mut Vec<Entity>);
    fn entities_in_box(&self, bounds: DAabb, filter: QueryMask, out: &mut Vec<Entity>);
    fn entities_in_frustum(&self, frustum: &WorldFrustum, filter: QueryMask,
        out: &mut Vec<Entity>);
    fn nearest(&self, pos: WorldPos, filter: QueryMask, max_dist_m: f32) -> Option<Entity>;
    fn cells_along_ray(&self, origin: WorldPos, dir: DVec3, max_dist_m: f64, level: u8,
        out: &mut Vec<CellRayHit>);
}

pub struct SpatialEntry { pub entity: Entity, pub bounds: DAabb, pub mask: QueryMask }
pub struct SpatialIndexStats { pub entities: u32, pub nodes: u32, pub outliers: u32, pub grows: u64 }

pub struct SpatialIndex { /* private */ }
impl SpatialIndex {
    pub const DEFAULT_SUBDIVISIONS: u8 = 2;
    pub fn new(grid: GridDesc) -> Result<SpatialIndex, WorldError>;
    pub fn with_subdivisions(grid: GridDesc, subdivisions: u8) -> Result<SpatialIndex, WorldError>;
    pub fn grid(&self) -> &GridDesc;       // the world's grid
    pub fn index_grid(&self) -> &GridDesc; // the finer grid of the tree
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn stats(&self) -> SpatialIndexStats;
    pub fn reserve(&mut self, entities: usize, nodes: usize);
    pub fn clear(&mut self);
    pub fn contains(&self, entity: Entity) -> bool;
    pub fn get(&self, entity: Entity) -> Option<SpatialEntry>;
    /// True when the entity was not in before; otherwise its bounds and mask are replaced.
    pub fn insert(&mut self, entity: Entity, bounds: DAabb, mask: QueryMask) -> bool;
    pub fn update(&mut self, entity: Entity, bounds: DAabb) -> bool;
    pub fn set_mask(&mut self, entity: Entity, mask: QueryMask) -> bool;
    pub fn remove(&mut self, entity: Entity) -> bool;
}
impl SpatialQuery for SpatialIndex { /* ... */ }
```

**Steps.**
1. The index is a loose quadtree on a `GridDesc`: the world's grid with its leaves halved
   `subdivisions` times (as many as a `CellId` allows), because a 128 m streaming cell is too
   coarse a bucket for a query a few metres across. An entry goes to the cell
   `GridDesc::assign` gives its bounds on that grid. A node exists for every cell that holds an
   entry or has one below it, and counts the entries in and below it; a node whose count
   reaches zero is freed. Entries no cell can hold (`contained` false) go to an outlier list
   that every query scans.
2. Storage, with no hash container: nodes in one `Vec` with free lists, top-level nodes in a
   `Vec` sorted by `CellId`, and each entity's place (node and slot) in a `Vec` indexed by
   `Entity::index`, checked against its generation. A node's entries are two parallel `Vec`s,
   masks apart from bounds, so a filtered query reads four bytes per unwanted entry. Removal
   is a swap-remove. A freed node keeps its entry buffer, and a node that is about to hold
   entries takes a freed one that has a buffer first, so steady movement allocates nothing.
   `SpatialIndexStats::grows` counts buffer growth so a test can assert that.
3. Queries walk down from the top-level nodes near the query with a fixed-size stack and skip
   a node when its loose bounds fail the query's own test. The tests (`distance_squared_to_bounds`,
   box overlap, the plane test) never give a larger box a worse answer, even after rounding,
   so no entry inside a skipped node could have passed. A node's loose bounds must be the very
   value `CellId::loose_bounds` returns; the walk computes it from a per-level size table, and
   a test compares the two.
4. `entities_in_sphere`, `entities_in_box` and `entities_in_frustum` collect matching entities
   and sort them by `Entity::to_bits`. `nearest` walks nearest node first, keeps the best
   `(distance², entity bits)` and skips only nodes strictly further than it, so ties go to the
   lowest entity whatever the layout.
5. `cell_at` is `CellId::from_world` on the world's grid. `cells_overlapping` lists the cells
   of every level whose bounds touch the box, in `CellId` order. `cells_along_ray` clips the
   ray to the world's bounds and steps cell to cell on the ground plane, working out each cell
   edge from the cell's index so error does not build up.
6. `euc_math` has no frustum type: `WorldFrustum` is six `WorldPlane`s in `f64` world space,
   with a `perspective` constructor.
7. The trait carries the queries the grid and the index can answer. `interior_at`, `portals`
   and `portal_openness` arrive with WPART-15 and `cell_membership` with WPART-17. The
   manifest half of "what is near X" (unloaded cells) is WPART-02's manifest, joined to the
   index by the WP that owns `WorldPartition` (WPART-04 or WPART-06), as is the system that
   feeds the index from the ECS.
8. `bench_sphere_query` in `tests/bench_sphere_query.rs`, recorded through
   `euc_verify_harness::bench::record` in µs per query.

**Tests.** In `src/spatial.rs`: `query_mask_matches_on_a_shared_bit`,
`the_index_grid_is_the_world_grid_subdivided`, `the_walk_uses_the_bounds_entries_are_placed_by`,
`insert_get_update_and_remove_keep_one_entry_per_entity`,
`a_reused_entity_index_replaces_the_stale_entry`, `nodes_follow_the_entries`,
`sphere_query_returns_bounds_that_touch_the_sphere`, `queries_filter_by_mask`,
`box_query_counts_touching_bounds`, `entries_of_every_size_are_found_across_cell_edges`,
`entries_no_cell_can_hold_are_still_found`,
`frustum_query_returns_what_the_view_volume_touches`,
`nearest_picks_the_closest_bounds_within_range`, `nearest_breaks_ties_by_the_lowest_entity`,
`cell_at_and_cells_overlapping_answer_in_the_world_grid`,
`a_ray_lists_the_cells_it_crosses_in_order` and `moves_in_a_warm_index_grow_no_buffer`. In
`tests/spatial.rs`: `every_query_matches_a_brute_force_scan_as_entities_move_and_go` (20,000
seeded entities, six rounds of moves, mask changes, removals and re-inserts under a new
generation, about 9,000 queries of the four kinds, each compared with a scan of every entry),
`queries_match_the_scan_on_other_grids_and_subdivisions` (four more grids),
`results_do_not_depend_on_the_order_of_changes` (five indexes filled in different orders and by
a detour give identical results) and `a_ray_lists_exactly_the_cells_it_crosses` (4,000 seeded
rays against a test of every cell). In `tests/bench_sphere_query.rs`: `the_bench_city_is_dense`
and the ignored `bench_sphere_query`.

**Settings.** New: `world.index_subdivisions` (0 to 6, default 2), not live: nothing reads a
game's value until a WP builds the index from a `PartitionConfig`.
`SpatialIndex::DEFAULT_SUBDIVISIONS` carries the default.

**Done when.** `cargo test -p euc_world`,
`cargo test --release -p euc_world --test bench_sphere_query -- --ignored --nocapture` and
`cargo run -p xtask -- ci` pass.

**Review.** No `HashMap` or `HashSet`, and no result that depends on insertion order. The
property test fails if a walk tests a cell's own bounds in place of its loose bounds. A query
cannot panic on any `f64` or overflow its stack on a 16-level grid. The bench city and its
filter are a fair reading of "dense city".

**Built (review).** As above. Choices made here, for a
person to confirm:
- **In-house, not `rstar`.** The outline allowed wrapping `rstar` for v1. This is the pooled,
  incremental loose quadtree the module spec's v2 asks for, so no third-party crate is added
  and WPART-16 keeps only its HLOD and GPU work. The module spec's v1 row and its `rstar` row
  still name `rstar`; they are left for a person to update.
- **The tree is finer than the streaming grid.** Leaves are 32 m under 128 m cells by default
  (`world.index_subdivisions` = 2). Measured on the bench city under callgrind, 1 to 4
  subdivisions cost about 52, 34, 33 and 43 thousand instructions per query; 2 and 3 are
  level, and 2 mispredicts half as many branches.
- **Types the sketch names but nothing had defined.** `QueryMask` is 32 game-defined bits and a
  filter matches an entry that shares one. `Frustum` became `WorldFrustum`, six planes in `f64`
  world space, because `euc_math` has no frustum. The plane test is the usual conservative
  one, so a box just outside a corner of the volume can be returned.
- **The trait.** `entities_in_box` and `cells_along_ray` are added. `interior_at`, `portals`,
  `portal_openness` and `cell_membership` are left off until WPART-15 and WPART-17 can answer
  them, not given empty bodies. Every query clears `out`. `cells_overlapping` lists every
  level; it narrows to the manifest's cells when the manifest is joined.
- **Order.** Entity lists are sorted by `Entity::to_bits` (generation, then index): `Entity`
  has no `Ord`.
- **No per-update allocation** holds once buffers fit the working set: buffers only grow, and
  a test asserts that a warm index grows none over 16,000 moves and 400 re-inserts. The crate
  forbids `unsafe`, so the test reads the index's own growth counter, not the allocator.
- **Left for the WP that joins them (WPART-04 or WPART-06):** the manifest for unloaded cells,
  the ECS system that feeds the index, `WorldPartition::spatial()`, and reading
  `world.index_subdivisions`.
- **The bench.** A 2,048 m square with 600 entities per streaming cell (153,600: 70% props,
  20% people, 8% vehicles, 2% buildings), inserted cell by cell as activation would, and 1,000
  seeded 50 m queries for people and vehicles, about 80 results each. On the cloud container
  this was built in (a shared 2.3 GHz Xeon, not the reference machine) the median was 6.0 to
  6.9 µs per query over four runs: over the 4 µs target and under the 10 µs hard limit. The
  same query with no filter returns about 290 entities and took about 11 µs there, much of
  it the sort. The baseline file is unchanged.

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): run bench_sphere_query on the reference machine and record its baseline in verify/baselines/reference/euc_world.json (a protected path). If it misses the 4 µs target there, the next steps are a tighter node test (content bounds) and smaller entries.
- Person check (delegated, Decision Maker, 2026-11-20): the budget row is the filtered query (people and vehicles, about 80 of about 290 results): met, reviews/done-sweep/batch9-ruling-a.md A10.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-a.md` A10 and A13 (full read), with its release bench logged (`ci-logs/done-sweep/extra-b9.log`:17 to :30), the reference baseline carried to VER-20 and the module spec's budget, `rstar` and v1 rows corrected; record `reviews/done-sweep/WPART-12.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### WPART-13 Persistence hooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-06, REFL-05, GAME-43 | done |

**Goal.** A cell that unloads and loads again shows what the player changed: destroyed props
stay gone, changed components keep their values, entities given to a cell come back with it.
Each cell's changes are a `CellDelta` of reflection patches against the cooked cell, captured
as the cell deactivates, applied as it activates, and held as plain data (`CellDeltas`) that a
save system writes and reads back. Destroyed authored entities live in their cell's delta; a
save's older global tombstone list is taken in and placed cell by cell.

**Read first.** Module spec: What to build item 17, "Cell state machine" (Deactivating captures
the cell's dirty state), "Data formats" (persistence patch log), the Known trap about `f32`
positions relative to the local origin, invariants 3, 4 and 7. Gameplay-framework spec:
"Save/load in a streamed world"; GAME-43 in its build spec and `euc_gameplay/src/save.rs`
(`Tombstones`, `destroy`, `CellDelta { cell, data }`). `euc_world/src/activate.rs`,
`activate/layers.rs` (`place_entity`, the override order), `activate/instances.rs`;
`euc_reflect/src/patch.rs` (`Patch::diff`, `apply`) and `migrate.rs` (`encode_versioned`,
`decode_versioned`, `MigrationSet`); `euc_ecs` (`get_value`, `set_value`, `reflected_names`,
`guid_entity`, `assign_guid`, `is_alive`).

**Change.** `euc_world`: new `src/activate/persist.rs` (the delta, its encoding, the store, the
hooks' state, the public calls on `Activation` and `WorldPartition`) and
`tests/persistence.rs`; hook calls, each marked `WPART-13`, in `src/activate.rs`,
`src/activate/layers.rs` and `src/activate/instances.rs`; `WorldError::BadDelta` in
`src/types.rs`; `WorldPartition::activation` becomes `pub(crate)` in `src/partition.rs`; the
exports in `src/lib.rs`. `euc_gameplay` is not changed: its half is GAME-45.

**Where each half lives.** `euc_world` is L3 and the save system (`euc_gameplay`) is L4, so
this crate cannot call it. `euc_world` owns the delta: the data type, its versioned encoding,
capture and apply, and the intake for tombstones that have no cell yet. The save system owns
the file: it calls `capture_deltas`, writes each cell's bytes into `SaveGame.cells`
(`CellDelta { cell: CellId::to_bits(), data: CellDelta::encode() }`), and hands them back with
`load_deltas`. That wiring is GAME-45, an outline in the gameplay-framework build spec, because
the saves run inside the world as a system while the partition lives beside it, and joining
the two changes `euc_gameplay`'s save API, which other open work shares.

**API.**

```rust
pub const CELL_DELTA_VERSION: u16 = 1;
pub const CELL_DELTA_TYPE_PATH: &str = "euc_world::CellDelta";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellDelta {
    pub removed: BTreeSet<EntityGuid>,
    pub changed: BTreeMap<EntityGuid, BTreeMap<String, Patch>>,   // by component path
    pub added: BTreeMap<EntityGuid, BTreeMap<String, Value>>,     // by component path
}
impl Reflect for CellDelta { /* a struct at CELL_DELTA_VERSION under CELL_DELTA_TYPE_PATH */ }
impl CellDelta {
    pub fn is_empty(&self) -> bool;
    pub fn problem(&self) -> Option<String>;
    pub fn encode(&self) -> Result<Vec<u8>, WorldError>;
    pub fn decode(bytes: &[u8]) -> Result<Self, WorldError>;      // never panics
    pub fn decode_with(bytes: &[u8], migrations: &MigrationSet) -> Result<Self, WorldError>;
}
pub fn cell_delta_migrations() -> MigrationSet;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellDeltas { pub unplaced: BTreeSet<EntityGuid>, /* cells */ }
impl CellDeltas {
    pub fn new() -> Self;
    pub fn get(&self, cell: CellId) -> Option<&CellDelta>;
    pub fn set(&mut self, cell: CellId, delta: CellDelta);        // an empty delta clears
    pub fn take(&mut self, cell: CellId) -> Option<CellDelta>;
    pub fn iter(&self) -> impl Iterator<Item = (CellId, &CellDelta)> + '_;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
}

pub struct PersistCounters { pub removed_skipped: u64, pub tombstones_placed: u64,
    pub patches_applied: u64, pub patches_dropped: u64, pub added_spawned: u64,
    pub entities_captured: u64, pub removals_recorded: u64 }

impl Activation {
    pub fn enable_persistence(&mut self) -> Result<(), WorldError>;
    pub fn persistence_enabled(&self) -> bool;
    pub fn always_persist(&mut self, type_path: &str);
    pub fn never_persist(&mut self, type_path: &str);
    pub fn load_deltas(&mut self, deltas: CellDeltas) -> Result<(), WorldError>;
    pub fn capture_deltas(&self, world: &World) -> CellDeltas;
    pub fn stored_deltas(&self) -> &CellDeltas;
    pub fn persist_counters(&self) -> PersistCounters;
    pub fn release_entity(&mut self, world: &World, entity: Entity) -> Option<CellId>;
    pub fn adopt_entity(&mut self, world: &World, cell: CellId, entity: Entity)
        -> Result<(), WorldError>;
}
// WorldPartition forwards enable_persistence, always_persist, never_persist, load_deltas,
// capture_deltas, release_entity and adopt_entity.
pub enum WorldError { /* … */ BadDelta(String) }
```

**Steps.**
1. The delta. `removed`: authored entities that are not spawned again. `changed`: per authored
   entity and component path, the `Patch` from what activation wrote to what the component
   holds. `added`: entities the cell adopted, with their reflected components in full. Maps
   and sets, so the same content is the same value whatever order it was built in.
2. The encoding: `encode_versioned` of the delta's value form (guids as their 16 hex digits,
   lists ascending by guid and path, a patch as `Patch::to_value`) under
   `CELL_DELTA_TYPE_PATH` at `CELL_DELTA_VERSION`. `decode` runs `cell_delta_migrations()`
   (empty at version 1), refuses a newer version, anything out of order or malformed, a value
   that holds more than a delta, and bytes at this version that are not the one encoding of
   their content. It never panics.
3. Capture is a diff, not a log. With persistence on, every entity a cell spawns is followed:
   what activation wrote for each component is read back and kept as bytes (the baseline).
   When the entity is about to be despawned for unload, each baseline component is read again
   and, where the bytes differ, `Patch::diff(baseline, now)` goes in the delta; an entity that
   is no longer alive goes in `removed`. So capture is sliced by the activation budget with
   the despawn, an untouched cell leaves an empty delta, and a value put back as cooked
   leaves nothing. The cell's delta returns to the store when its deactivation completes.
4. Apply, as the cell activates: an entity in `removed` is skipped from every source (base
   payload, data layer, level instance); a changed one is spawned as authored, its baseline
   taken, then patched; added ones are spawned last, within the budget, before the cell is
   `Active`. A patch or added component that no longer fits (field or component gone) is
   dropped and counted; the cell never fails for its delta.
5. Data layers. When a layer's override arrives on or leaves a live entity, or the entity is
   spawned again for a new owner, the player's changes are read back first and put on top of
   the new values, the baseline becomes what the layer wrote, and what is kept to put back is
   the authored value, not the player's. So an override is never saved as a change, and a
   change survives the switch. A layer's entities are captured as the layer leaves an active
   cell. Delta entries for entities not spawned this time (their layer is off) are kept.
6. Which components. An authored entity: the components activation wrote (the cook's), plus
   any path named by `always_persist`, saved whole. An adopted entity: every reflected
   component it holds. `never_persist` keeps a path out of both, and out of patching. A
   component the game removed is not recorded (the ECS has no removal by path).
7. Leaving and joining. `release_entity` takes an entity out of its cell: the cell no longer
   despawns it and lists it as removed, so the authored copy never comes back beside it.
   `adopt_entity` gives a live entity with a guid to an active cell, which saves it in
   `added`. A vehicle carried from one cell to another is a release and an adopt.
8. Tombstones without a cell. `CellDeltas::unplaced` holds destroyed authored guids whose cell
   is not known (GAME-43's global list). When a cell is about to spawn an entity with such a
   guid, the guid moves into that cell's `removed`. `capture_deltas` returns the ones still
   unplaced.
9. `capture_deltas` reads every live cell in full, without unloading, and merges the stored
   deltas: what a save writes. `load_deltas` replaces the store and is refused while cells
   are live, as is turning persistence on, because live entities have no baseline.

**Tests.** `tests/persistence.rs`. The bytes: `a_delta_reads_back_what_was_written`,
`the_delta_bytes_do_not_depend_on_the_order_it_was_built_in`, `a_malformed_delta_is_refused`,
`a_delta_from_a_newer_build_is_refused`, `a_damaged_delta_never_panics_the_reader` (every
truncation and 20,000 seeded damages), `bytes_that_hold_more_than_a_delta_are_refused`. Unload
and reload on `ScriptedIo` with a real `World`: `an_untouched_cell_leaves_no_delta`,
`a_changed_component_survives_unload_and_reload_as_a_patch_of_what_changed`,
`a_destroyed_entity_stays_gone_after_reload`,
`with_persistence_off_a_cell_comes_back_as_cooked`,
`persistence_is_set_up_before_cells_are_live`,
`a_save_taken_from_live_cells_loads_into_a_fresh_world`,
`the_same_edits_give_the_same_bytes_whatever_order_they_were_made_in`,
`capture_is_sliced_with_the_despawn`, `a_cell_unwanted_part_way_in_keeps_its_delta`,
`a_patch_that_no_longer_fits_is_dropped_and_the_cell_still_loads`,
`an_unplaced_tombstone_is_taken_by_the_cell_that_authors_it`. Leaving and joining:
`a_released_entity_outlives_its_cell_and_is_not_spawned_again`,
`an_adopted_entity_is_saved_whole_and_comes_back_with_its_cell`,
`an_entity_carried_from_one_cell_to_another_lives_in_the_second`,
`components_are_kept_out_or_kept_whole_by_rule`. Layers and instances:
`a_players_change_survives_layer_switches_and_an_override_is_not_a_change`,
`a_destroyed_entity_comes_back_from_no_layer`,
`the_entities_of_a_level_instance_keep_their_changes`. The property
(`random_edits_and_destroys_survive_any_number_of_cycles`): 24 seeds of 14 rounds over five
cells with slices of 3, 7 and 2,000 and jittery IO; random edits, destroys and puttings-back,
cells unloaded and reloaded at random and part way, the whole state saved to bytes and loaded
into a fresh world every fifth round; after every round the world matches a model, the deltas
hold exactly what differs from the cook, and the cell nobody touched has none. The whole
partition: `a_player_who_leaves_and_comes_back_finds_the_changes`.

**Settings.** None. Persistence is turned on by the code that saves, not by a setting.

**Done when.** `cargo test -p euc_world -p euc_world_cook` and `cargo run -p xtask -- ci` pass.

**Review.** `euc_world` still names no component type and does not depend on `euc_gameplay`.
Nothing is captured or applied outside `WorldPartition::update` except `capture_deltas`, which
only reads. With persistence off, activation does no extra reads and keeps no baseline. No
map with a default hasher; a delta's bytes do not depend on the order of edits.

**Built (review).** As above, for the `euc_world` half. Differences from the outline and the module spec, each
chosen here:
- **The save side is GAME-45, not built here.** `euc_gameplay` is unchanged: no schema bump
  and no migration were needed in this crate's half, because the old global tombstone list
  is taken in as it is (`CellDeltas::unplaced`) and each guid moves into its cell's delta when
  that cell next activates. A save migration cannot do that move itself: it sees only the
  save, not the manifest, so it cannot know which cell authors a guid. GAME-45 fills
  `SaveGame.cells`, feeds `unplaced` from `global.tombstones`, and decides whether the schema
  number changes.
- **A delta is three lists, not one list of `(EntityGuid, Patch)`.** The patch is per
  component, keyed by the component's path, because reflection reads and writes one
  component at a time; removed and added entities are lists of their own.
- **Capture is a diff against a baseline kept while the entity is live**, not dirty flags or
  an edit log. Nothing has to tell the partition that something changed, the result does not
  depend on the order of edits, and a change that was undone costs nothing. The price is
  memory and time while persistence is on: one binary copy of each authored component of
  each live entity, and one read-back per component at spawn and at despawn. Persistence is
  off by default, so a server that never saves pays nothing.
- **The baseline is what activation wrote, read back from the world**, not the payload bytes:
  a level instance's placer and overrides, a data layer's override and any defaulting in the
  component's own `from_value` are then part of the cook, not of the player's changes.
- **The capture happens as each entity is despawned**, in the slice, not in one pass when
  deactivation starts (the module spec's order). Entities still waiting for their slice can
  still change, and what is saved is what they held when they went.
- **Destroyed means despawned.** The partition finds an authored entity gone and records it;
  it does not need `euc_gameplay::destroy` or `Persistent`. An entity that should leave its
  cell without being destroyed is released.
- **Released and adopted entities are explicit calls.** The partition does not watch
  positions (it names no position component), so nothing moves between cells by itself: an
  entity that wanders stays its home cell's, and is saved there with its new position.
- **A removed component is not recorded**, and a component added in play is saved only when
  its path is named with `always_persist`: runtime components are often handles and caches.
- **Positions are whatever the components hold.** A `WorldPos` in `f64` round-trips exactly
  (tested to half a micrometre at 100 km). A component that stores something relative to the
  local origin must be named with `never_persist`; nothing here can tell.
- **Stale entries are kept.** A delta entry for a guid the cell did not spawn this time is
  kept, because its data layer may be off. An entry for content a re-cook removed therefore
  stays until the save is discarded; the changed components of an entity that is spawned are
  recomputed each time, so those clean themselves.
- **`load_deltas` needs an unloaded world.** Loading a save into a running world is: unload
  every cell, `load_deltas`, stream in again. GAME-45 owns that sequence.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): the delta format (encode_versioned under euc_world::CellDelta at version 1, empty migrations, one encoding, newer versions refused): met, reviews/done-sweep/batch13-ruling-b.md B4. From here on a layout change needs a version bump and a step in `cell_delta_migrations`.
- Person check (delegated, Decision Maker, 2026-11-21): the component rules (always_persist, never_persist, adopted entities whole) and release_entity / adopt_entity: met; a removed component is not recorded until ECS-28 (World::remove_value by path) lands, reviews/done-sweep/batch13-ruling-b.md B4.
- ECS-28 (`World::remove_value` by component path) lifts "a component the game removed is not recorded".
- GAME-45: the save side. Until it is built, nothing writes a delta to a file.
- The memory and time of the baseline are not measured; they belong with the activation
  budget bench (WPART-14).
- The delta is not compressed and holds reflection values with field names; zstd through
  `euc_compress` belongs to the save file (GAME-45).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-b.md` B4, with both person checks met (delegated) and ECS-28 filed; record `reviews/done-sweep/WPART-13.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### WPART-14 Budgets, metrics and debug views

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-09 | done |

**Goal.** A game turns the partition on with one plugin and its settings file, and can see
what streaming is doing: how many cells are in each state, how many bytes are in flight,
whether cells arrived by the tick they were needed, where content popped in, and where there
was a hole. The numbers are metrics and budget monitors, and the cell grid and the look-ahead
are data a debug view can draw.

This WP was "Budgets, debug views and agent surface". The agent surface (`world_*` tools with
contract tests) is WPART-21: it needs a `tools` feature and a registration in
`euc_engine_mcp`, and is reviewed as an interface of its own.

**Read first.** Module spec: What to build items 18 to 20, "Budgets", "Observability", task
slicing step 14, the settings file. `euc_world/src/partition.rs`, `planner.rs`
(`PlannerConfig`), `stream.rs` (`StreamConfig`, `CellTransition`), `hlod_runtime.rs`
(`HlodConfig`), `origin.rs` (`OriginPolicy`). `euc_diagnostics` (`MetricDesc`, `Metrics`,
`BudgetMonitor`, `DebugDraw`), `euc_kernel` (`Plugin`, `FramePhase`), and `euc_weather`'s
`plugin.rs` as the pattern for a plugin over shared state.

**Change.** `euc_world`: `src/settings.rs`, `src/stats.rs`, `src/plugin.rs`, `src/debug.rs`
(all new), `src/partition.rs`, `src/planner.rs` (`due_tick`, default radii), `src/types.rs`
(`WorldError::BadSetting`), `Cargo.toml` (`euc_diagnostics`, `euc_memory`, `euc_kernel`),
`tests/runtime.rs` (new). `world-partition.settings.ron`: ten keys live.

**API.**

```rust
pub struct PartitionSettings {
    pub role: PartitionRole,
    pub planner: PlannerConfig,
    pub stream: StreamConfig,
    pub hlod: HlodConfig,
    pub origin: OriginConfig,
}
impl PartitionSettings {
    pub fn defaults(role: PartitionRole) -> Self;
    pub fn from_settings(values: &Resolved, role: PartitionRole, tick_hz: u32)
        -> Result<Self, WorldError>;
}

pub struct StreamingStats { /* cells per state, bytes in flight, pop-ins, holes, deadlines, ... */ }
impl StreamingStats {
    pub fn cells_in(&self, state: CellState) -> u32;
    pub fn deadline_hit_ratio(&self) -> f64;
    pub fn publish(&self, previous: &StreamingStats, metrics: &Metrics);
    pub fn budget_monitors(&self, planner: &PlannerConfig) -> [BudgetMonitor; 2];
}
pub const WORLD_METRICS: [MetricDesc; 12];
pub const TIMELINE_CAPACITY: usize = 4_096;

impl<B: AsRef<[u8]>> WorldPartition<B> {
    pub fn with_settings(manifest: WorldManifest<B>, settings: &PartitionSettings)
        -> Result<Self, WorldError>;
    pub fn stats(&self) -> StreamingStats;
    pub fn timeline(&self) -> impl ExactSizeIterator<Item = CellTransition> + '_;
    pub fn pop_ins(&self) -> impl ExactSizeIterator<Item = CellId> + '_;
    pub fn local_origin(&self) -> WorldPos;
    pub fn origin(&self) -> &OriginPolicy;
    pub fn last_origin_shift(&self) -> Option<OriginShift>;
    pub fn debug_cells(&self, out: &mut Vec<DebugCell>);
    pub fn debug_lookahead(&self, sources: &[PlannerSource], out: &mut Vec<DebugLookahead>);
}
pub fn draw_debug_cells(cells: &[DebugCell], origin: WorldPos, draw: &mut DebugDraw);

pub struct WorldPartitionPlugin<B = Vec<u8>> { /* world, partition and IO behind Arc<Mutex> */ }
impl<B> WorldPartitionPlugin<B> {
    pub fn new(world: Arc<Mutex<World>>, partition: Arc<Mutex<WorldPartition<B>>>,
               io: Arc<Mutex<dyn CellIo + Send>>) -> Self;
    pub fn with_metrics(self, metrics: Arc<Metrics>) -> Self;
}
pub const WORLD_PARTITION_PLUGIN: &str = "world.partition";
pub const WORLD_STREAM_CALLBACK: &str = "world.stream";
pub const WORLD_STREAM_ORDER: i32 = -40;
```

**Steps.**
1. `PartitionSettings`: the four configs from a game's resolved settings, by role. A server
   looks ahead one second at most, keeps no proxies and never moves its origin. A value that
   is not a usable number is `WorldError::BadSetting` with the key.
2. `WorldPartition` owns the origin policy: `update` moves the origin first (the `LocalOrigin`
   resource, an `OriginShift` event), then plans, updates the proxies and streams.
3. After the streamer's update, the partition drains its transitions into a bounded timeline
   and counts: cells per state, deadlines met and missed (against the planner's due tick),
   pop-ins (a content cell in a source's load radius that is not active) and holes (a pop-in
   with no proxy on screen above it).
4. `publish` writes the stats to `euc.world.*` metrics; `budget_monitors` gives the resident
   cell and in-flight byte budgets as `BudgetMonitor`s.
5. `WorldPartitionPlugin` runs `update` once a tick, in the `Tick` phase before gameplay.
6. `debug_cells`, `debug_lookahead` and `draw_debug_cells`: the grid and the look-ahead as
   data, and the grid as lines.

**Tests.** `tests/runtime.rs`: the settings file's defaults are the code's; a game's saved
values reach every config, for a client and a server; a bad value names its key; stats over a
load and an unload; look-ahead meets its deadlines with no pop-in where a run without it pops
in; the timeline keeps the newest 4,096 transitions; metrics register and publish; the budget
monitors go over; the origin moves through the partition; the debug views; the plugin streams
a world from `App::step_ticks`.

**Settings.** Live: `world.load_radius_l0_m` to `l3_m`, `world.lookahead_s`,
`world.stream_inflight_mb`, `world.max_resident_cells`, `world.activate_slice_entities`,
`world.hlod_hysteresis`, `world.rebase_distance_m`. They are read when a partition is made;
changing one in a running game takes a new `PartitionSettings` (not wired: a later WP or the
game).

**Done when.** `cargo test -p euc_world` and `cargo run -p xtask -- ci` pass.

**Review.** The stats cost nothing proportional to the world: one pass over the streamer's
tracked cells and over the cells in the sources' load radii. The plugin takes its locks in one
order (partition, IO, world).

**Built (review).** As above. Choices made here:
- **The partition owns the origin.** WPART-07 left `OriginPolicy` for a client plugin to
  drive; one `update` that rebases, plans and streams in a fixed order is harder to get wrong
  than three calls a game must order itself.
- **A pop-in is measured from the sources, not from a camera.** A content cell inside a
  source's load radius for its level that is not active counts, once when it starts
  (`euc.world.pop_in`) and once a tick while it lasts (`pop_in_cell_ticks`). It needs no
  renderer, so a headless bot can gate on it. A hole is a pop-in with no proxy shown above it.
- **Deadlines are the planner's due ticks.** They are conservative (a source is assumed able
  to reach its top speed), so a miss is not always a visible pop-in; the two are counted apart.
  A source that starts moving makes the cells it may now reach due at once, which shows as a
  few misses.
- **The default radii for levels 2 and 3 are 1,500 m and 3,000 m**, the settings file's
  values, where the planner had 1,536 m and 3,072 m.
- **Metric names are `euc.world.*`**, the registry's rule; the module spec's `world.*` names
  are these without the prefix.
- **The plugin shares the world behind a mutex**, as the weather plugin does, until the
  kernel owns worlds (KERN-11).
- The budget monitors are tagged `MemTag::Untagged`: cells and in-flight bytes are not a
  memory tag's bytes.
- Not built: memory by tag per cell, the look-ahead cones as lines (the samples are data;
  `DebugDraw` has no circle yet), editor panels (world-editor WPs), settings applied live.

Still open:
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-21): WPART-14: the overlay in a viewport once something draws DebugDraw in the game window, and whether the pop-in rule matches what a person sees on the P4 world.
- The `fly_500` and `drive_300` bots on the P4 world. VER-06 built them on a generated world
  (`euc_verify_bots::streaming`, from these stats); a nightly gate in `verify/gates/engine.ron`
  and the P4 world are left.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-c.md` C5, with its person check carried to VER-23; record `reviews/done-sweep/WPART-14.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### WPART-21 Agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-14 | done |

**Goal.** An agent can put a streamed world in a headless session, steer it and read it:
place and drive streaming sources, pin a region, switch a data layer, and read the cells, the
stats, the timeline and the pop-ins. A drive across the world reports whether anything popped
in, with no renderer.

**Read first.** Module spec: "Agent surface", What to build item 20, the API sketch's
`pin_region`. `euc_weather/src/agent_surface.rs` and its tests (the pattern for a surface over
sessions), `euc_agent_surface` (`AgentSurface`, `ToolDesc`, `session`), `euc_world`'s
`partition.rs`, `planner.rs`, `stats.rs`, `debug.rs`, `scripted.rs`, and `euc_world_cook`'s
`ManifestBuilder` and `EntityPayloadBuilder`.

**Change.** `euc_world`: `src/planner.rs` (`RegionPin`, `pin`, `unpin`, `pins`),
`src/partition.rs` (`pin_region`, `unpin`), `tests/runtime.rs`. `euc_world_cook`:
`src/agent_surface.rs` (new, feature `tools`), `Cargo.toml`, `tests/agent_surface.rs` (new).
`euc_engine_mcp`: the registration, `tests/world.rs` (new). `euc_engine_mcp_client`:
`catalogue.json`. `docs/agents.md`.

**API.**

```rust
// euc_world
pub struct RegionPin(pub u32);
impl StreamingPlanner {
    pub fn pin(&mut self, bounds: DAabb) -> RegionPin;
    pub fn unpin(&mut self, pin: RegionPin) -> bool;
    pub fn pins(&self) -> impl ExactSizeIterator<Item = (RegionPin, DAabb)> + '_;
}
impl<B: AsRef<[u8]>> WorldPartition<B> {
    pub fn pin_region(&mut self, bounds: DAabb) -> RegionPin;
    pub fn unpin(&mut self, pin: RegionPin) -> bool;
}

// euc_world_cook, feature `tools`
pub struct WorldSurface { /* a host's sessions */ }
impl WorldSurface { pub fn new(sessions: Arc<dyn SessionAccess>) -> Self; }
pub struct SessionPartition { /* a session's partition, a resource of its world */ }
pub fn install_partition(world: &mut World, partition: WorldPartition,
                         io: Box<dyn CellIo + Send>, tick_hz: u32) -> bool;
pub struct GeneratedProp { pub serial: i32 }
pub const WORLD_INVARIANTS: [&str; 7];
```

Tools, all taking `session`:

| Tool | Input | Output | Permission |
|---|---|---|---|
| `world_setup` | `cells_per_side?`, `entities_per_cell?`, `layer_entities_per_cell?`, `read_latency_ticks?`, `read_jitter_ticks?`, `seed?`, `role?`, `load_radius_m?`, `lookahead_s?`, `max_resident_cells?` | The generated world's bounds, cell and entity counts, and the settings in use | `world.write` |
| `world_grid` | — | Grid, cell count, tick, local origin, layers with states, pins | `world.read` |
| `world_cell_at` | `pos`, `level?` | `{cell, bounds, in_manifest, bytes, state}` | `world.read` |
| `world_cells` | `bounds?`, `state?`, `level?`, `limit?` | `{cells: [{cell, state, wanted, held, has_content, proxy_opacity, bytes, bounds}], total, truncated}` | `world.read` |
| `world_load_region` | `bounds` | `{pin, ready}` | `world.write` |
| `world_unpin` | `pin` | `{ok}` | `world.write` |
| `world_set_layer` | `layer`, `state` | `{layer, state}` | `world.write` |
| `world_sources` | — | `[{name, entity, pos, velocity_m_s, priority, motion, driving, predicted_path}]` | `world.read` |
| `world_drive_source` | `name`, `path`, `speed_mps?`, `motion?`, `priority?` | `{name, entity, created, pos, driving, path_m, ticks}` | `world.write` |
| `world_remove_source` | `name` | `{ok}` | `world.write` |
| `world_streaming_stats` | `pop_in_limit?` | Cells per state, bytes in flight, pop-ins and holes now, totals, budgets, the cells popping in | `world.read` |
| `world_timeline` | `last?`, `since_tick?`, `cell?` | `{transitions: [{tick, cell, from, to}], total, truncated}` | `world.read` |
| `world_run_until` | `pin?`, `max_ticks?` | `{ticks, reached, tick, during, now}` | `session.manage` |

A cell is written `level/x/y/slab`.

**Steps.**
1. Pinned regions in the planner: every cell whose loose bounds reach into a pinned box is a
   candidate each tick, ranked with the always-loaded cells, with no due tick.
2. `SessionPartition` and the `world.stream` system: each tick the driven sources take a step
   along their paths, then the partition updates.
3. `world_setup`: a generated world through the cook's writers, on a `ScriptedIo` with the
   latency asked for.
4. The read tools over `debug_cells`, `stats`, `timeline`, `pop_ins`, `debug_lookahead`.
5. The write tools, and `world_run_until`, which steps the session with the lock free.
6. Register in `euc_engine_mcp`; regenerate the client's catalogue.

**Tests.** `euc_world_cook/tests/agent_surface.rs`, on a host that is not the MCP server: no
world until setup; a placed source loads its cells and the read tools agree; a drive pops in
without look-ahead and not with it, and the same calls give the same run; a pinned region
loads with no source and goes when unpinned; a data layer switches on live cells; a client
moves its origin and a server does not; a host's own partition takes the same tools; bad
arguments name their field; every tool meets the contract and its permission.
`euc_engine_mcp/tests/world.rs`: `world_run_until` and `session_step` give the same world on
the server's own sessions. `euc_world/tests/runtime.rs`: pins.

**Settings.** None.

**Done when.** `cargo test -p euc_world -p euc_world_cook --features euc_world_cook/tools`,
`cargo test -p euc_engine_mcp` and `cargo run -p xtask -- ci` pass.

**Review.** No tool blocks on IO: the tools that wait step the session's ticks. The write
tools change only the session's world.

**Built (review).** As above. Provisional on: WPART-14 (review). Choices made here:
- **The surface is in `euc_world_cook`.** Generating a world needs the cook's writers, and
  `euc_world` cannot depend on the crate that depends on it. A host with a cooked world of
  its own calls `install_partition` and gets the same tools.
- **A generated world, not a cooked one.** Nothing yet cooks a game's world to a directory a
  session could open, so `world_setup` makes one: leaf cells only, no proxies, a scripted
  disk. Opening a project's cooked world in a session comes with the cook's command line.
- **Tools that change the world do not step it.** Stepping is `session.manage`, as in the
  weather surface: `world_load_region` and `world_drive_source` return at once and
  `world_run_until` waits. The spec's `wait_s` on `world.load_region` is that tool's `pin`.
- **A pin is an id, not a guard.** The spec's `RegionPin` unpins on drop, which needs shared
  state between the guard and the planner; an id with `unpin` is enough for the editor and
  the tools. `pin_region` takes no `Fidelity` or reason: a pin loads content.
- **Names are `world_*`**, the registry's rule, where the spec writes `world.*`;
  `world.streaming_stats` and `world.timeline` take counts and ticks, not `window_s`.
- Not built: `world.query_sphere` (the index has no ECS feed), `world.rebuild_hlod` (needs
  the cook's command line), `world.cell_membership` (WPART-17), layers by name (a manifest
  holds no names).

Still open:
- Person check (delegated, Decision Maker, 2026-11-22): the tool descriptions, read as an agent would: accepted (`reviews/done-sweep/batch23-ruling-b.md` B8).
- Person check (delegated, Decision Maker, 2026-11-22): `catalogue.json` grew by thirteen tools; the typed client is generated from it: accepted
  (`the_committed_catalogue_matches_the_server`; `reviews/done-sweep/batch23-ruling-b.md` B8).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-b.md` B8, with both Person checks made (delegated) and the commands outside ci in `ci-logs/done-sweep/extra-b23.log` (exit 0, clean); record `reviews/done-sweep/WPART-21.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### WPART-22 Cell arenas for staged cell data

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MEM-06, WPART-14, WPART-24 | done |

**Goal.** Follow-up from MEM-06, which built `euc_memory::CellArenas` and left the partition
unchanged. A cell's staged data lives in an arena of its own under `MemTag::World`, opened when
the cell starts activating and released in one call when it is undone or done deactivating, so
unloading a cell frees nothing one allocation at a time, and what a cell holds shows as memory
by cell: the module spec's "memory by tag per cell". A cell whose arena is refused (its
reservation, or the tag's budget) fails like a damaged payload and is retried, instead of
pushing the world past its budget.

This WP was the whole outline. It is split (expanded at P4 against the code after WPART-24
and WPART-26):
- **WPART-22** (this): the arenas, their lifetime, the partition's own staged data in them,
  memory by cell, and the two `mem.cell_arena_*` settings.
- **WPART-30**: handing a cell's arena to other modules' payload kinds (a `CellPayloadKind`
  change agreed with terrain and navigation) and evicting on Hard pressure, which needs a
  caller of `MemorySystem::end_frame` (MEM-13).

**Read first.** Module spec "Threading and memory", Integration points (memory), Still to do;
memory's spec, Cell arenas, and `euc_memory/src/cells.rs`. `euc_world/src/activate.rs`,
`activate/parsed.rs` (WPART-24), `activate/instances.rs`, `activate/layers.rs`,
`entities.rs`, `settings.rs`, `stats.rs`, `partition.rs`; `euc_world_cook/src/agent_surface.rs`
(`world_stats`, `world_cell`).

**Change.**
- `euc_memory` (`cells.rs`): `ArenaSlice<T>`, a `Copy` handle to a slice stored in a
  `CellArena`, kept by offset so an owner can keep it beside the arena set across calls;
  `CellArena::store_slice` and `CellArena::slice`. The arena's borrow-based API cannot be held
  across calls by a crate without `unsafe`, which `euc_world` forbids.
- `euc_world`: `Activation` owns a `CellArenas` keyed by `CellId::to_bits`. The parsed layouts
  of a cell's entity and level payloads (WPART-24) and its expanded level instances are stored
  in the cell's arena; a data layer switched on later keeps its own on the heap, since a bump
  arena cannot give back what a layer switched off again would leave. `PartitionSettings`
  gains `cell_arenas` from `mem.cell_arena_reserve_mb` and `mem.cell_arena_commit_kb`.
  `StreamingStats` gains the arenas' totals; `WorldPartition::cell_memory` gives a row per cell.
- `euc_world_cook`: `world_stats` reports the totals and `world_cells` each cell's row.

**API.**

```rust
// euc_memory
pub struct ArenaSlice<T> { /* arena serial, offset, len */ }   // Copy, Send, Sync
impl<T> ArenaSlice<T> { pub fn len(&self) -> usize; pub fn is_empty(&self) -> bool; }
impl CellArena {
    pub fn store_slice<T: Copy>(&self, values: &[T]) -> Result<ArenaSlice<T>, MemoryError>;
    pub fn slice<T: Copy>(&self, at: ArenaSlice<T>) -> Option<&[T]>;   // None: another arena's
}

// euc_world
impl Activation {
    pub fn with_cell_arenas(self, config: CellArenaConfig) -> Self;
    pub fn cell_memory(&self, out: &mut Vec<CellMemory>);
    pub fn cell_arenas(&self) -> &CellArenas;
}
pub struct PartitionSettings { /* ... */ pub cell_arenas: CellArenaConfig }
pub struct StreamingStats { /* ... */ pub cell_arenas: u32,
    pub cell_arena_used_bytes: u64, pub cell_arena_committed_bytes: u64 }
impl WorldPartition { pub fn cell_memory(&self, out: &mut Vec<CellMemory>); }
```

**Steps.**
1. `ArenaSlice`, `store_slice` and `slice` in `euc_memory`, with a serial per arena so a
   handle reads only from the arena that made it.
2. `Activation` opens a cell's arena with its `LiveCell` and releases it where the cell is
   removed; a refused open or store is `WorldError::Budget` and fails the cell.
3. `ParsedEntities` keeps its layout as arena slices for the cell's payloads and as vectors for
   a layer's; `EntityPayload` reads either. Instance runs keep their instances in the arena.
4. Settings, stats, `cell_memory`, the surface.

**Tests.** `euc_memory`: a stored slice reads back; another arena's handle reads nothing; an
empty slice; a refused store. `euc_world` (`tests/cell_memory.rs`): a cell's arena opens when
it activates, holds its staged layouts and instances, and is released when it unloads, with
the tag's charge back where it started; a failed cell releases its arena; a layer toggled on
and off many times does not grow the cell's arena; an arena too small for a cell fails it with
a budget error and nothing spawned; the settings reach the arenas; stats and rows agree.

**Settings.** `mem.cell_arena_reserve_mb` and `mem.cell_arena_commit_kb` become live (read when
a partition is made, `restart: true`). MEM-13, if it lands later, reads them for its own sets.

**Done when.** `cargo test -p euc_memory -p euc_world -p euc_world_cook` and
`cargo run -p xtask -- ci` pass.

**Review.** `euc_memory` is a protected area: `store_slice` and `slice` need a person's review
of their `unsafe`. A handle is never read through another arena; a cell's arena is released on
every path that drops its `LiveCell`; nothing a layer stages after the cell is active goes in
the arena.

**Spec.** Module spec "Threading and memory", Integration points (memory), Still to do (memory
by tag per cell); memory's spec, Cell arenas.

**Built (review).** As above. Provisional on: MEM-06 (review; this WP builds on its
`CellArenas` and adds to `cells.rs`), WPART-24 (review, in this batch). Choices made here:
- **Handles, not borrows.** `CellArena::alloc` hands out borrows of the arena, which a struct
  that also owns the arena set cannot keep, and `euc_world` forbids `unsafe`. `ArenaSlice<T>`
  is a `Copy` handle (the arena's serial, an offset and a length) that `store_slice` makes and
  `slice` reads, for `T: Copy` only. Each arena takes a process-unique serial when it is made,
  so a handle read through another arena, or through a later arena of the same cell, gives
  `None`, never another cell's bytes. These are the only new `unsafe` blocks, in `euc_memory`.
- **What is staged in the arena.** The partition's own plain data that lives while the cell
  activates: the parsed layouts of its entity payloads and cooked levels (WPART-24's type
  table and entity offsets) and its level instances once expanded (`ExpandedInstance` is
  plain data). The overrides of an expansion and per-cell bookkeeping (`LiveCell`, entity
  lists, persistence) stay on the heap: they hold `String`s, maps and patches.
- **A data layer switched on later stages on the heap.** A bump arena cannot give back what
  a layer switched off again leaves, so a layer toggled each night would grow its cell's
  arena until the cell went. Layers that come with the cell share its arena.
- **Lifetime.** The arena opens with the cell's `LiveCell`, before anything is staged, so a
  refused open fails the cell with nothing to undo, and it is released where the `LiveCell`
  is removed: the end of deactivation, which is also where a failed cell is undone. A refused
  store (past the reserve, or over the tag's budget) is `WorldError::Budget`: the cell fails,
  is undone, and is tried again as any failed cell is.
- **Memory by cell** is `WorldPartition::cell_memory` (memory's `CellMemory` rows),
  `StreamingStats::cell_arenas` and the used and committed totals, `world_stats`'
  `cell_arenas` and each `world_cells` row's `memory`. The totals are not metrics yet:
  `WORLD_METRICS` is a fixed list with its own review.
- **Settings.** `mem.cell_arena_reserve_mb` and `mem.cell_arena_commit_kb` are read by
  `PartitionSettings::from_settings` and are live; MEM-13 reads them again for its own sets
  if it needs to. At the defaults a cell reserves 64 MB of address space and commits 64 KB at
  a time: a cell of 2,000 entities stages about 8 KB.

Tests: `euc_memory` (`cells.rs`): stored slices read back, another arena's or a re-opened
cell's handle reads nothing, empty and zero-sized slices, a store past the reserve.
`euc_world`: `tests/cell_arenas.rs` (an arena opens as the cell activates, holds its layouts,
gives a row per cell and is released when the cell unloads; a failed cell releases it; a
layer toggled five times leaves the arena as it was; an arena too small fails the cell with
nothing spawned; memory's settings reach the arenas and the stats agree with the rows) and
`tests/cell_memory.rs` (the world tag is charged every committed byte while six cells live
and given all of it back). The instance tests now run their expansions out of the arena.

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): met, the architect sign-off below, reviews/done-sweep/batch31-ruling.md Q2. `euc_memory` is a protected area: review `ArenaSlice`, `CellArena::store_slice`, `CellArena::slice` and `CellArenas::used_bytes` (`cells.rs`), and the two `unsafe` blocks in `slice`.
- Person check (delegated, Decision Maker, 2026-11-29): met, MEM-06 is done, reviews/done-sweep/batch31-ruling.md Q3. MEM-06 (review): carried; this WP is provisional on it.
- WPART-30: payload kinds staging in the arena, and eviction on Hard pressure.

Architect sign-off (delegated, Decision Maker, 2026-11-29, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `engine/crates/core/euc_memory` `src/cells.rs` (`ArenaSlice`, `store_slice`, `slice`, `used_bytes`) and `src/lib.rs` (7cb0b00a, #602), approved, reviews/done-sweep/retro-WPART-22.md

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 13; record `reviews/done-sweep/WPART-22.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### WPART-30 Payload kinds stage in the cell's arena; evict on pressure

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-22, MEM-13 | done |

**Goal.** Split from WPART-22. Two things the cell arenas were made for and WPART-22 left out.
First, other modules' payload kinds (terrain, navigation, population, statics) can stage a
cell's decoded data in the cell's own arena, so it is charged to `MemTag::World` as memory by
cell and goes in the one release at unload; a kind that does not use the arena keeps working
unchanged. Second, the partition reacts to memory pressure as memory's spec, Budgets and
pressure, asks of streaming: at Hard it gives up the cells it holds that no source needs now
(those kept only by the keep margin) and halts prefetch; at Critical it also lets go of the
cells held only for their proxy. Never a pinned cell or a cell a source is in range of. The same
inputs, pressure included, give the same loads and evictions.

**Read first.** Module spec "Threading and memory", Integration points (memory), Still to do;
memory's spec, Cell arenas and Budgets and pressure (the Hard and Critical columns);
`euc_memory/src/budget.rs` (`PressureLevel`, `PressureScope`, `scope_pressure`, `end_frame`)
and `cells.rs`; RHI-23's `euc_rhi/src/staging_memory.rs` (a consumer that reads its scopes
once a frame). `euc_world/src/activate.rs`, `activate/layers.rs`, `planner.rs`,
`partition.rs`, `stats.rs`; the payload kinds in `euc_terrain/src/payload.rs` and
`euc_nav_world/src/kind.rs`.

**Change.**
- `euc_world` (`activate.rs`): `CellStaging<'a>`, the view a payload kind is handed of where
  to stage a cell's data: the cell's arena while the cell itself is staging, none for a data
  layer switched on after the cell is active (a bump arena cannot give back what a layer
  switched off again would leave, the rule WPART-22 set). `CellPayloadKind` gains two
  provided methods, `on_loaded_staged` and `on_activate_staged`, whose defaults call
  `on_loaded` and `on_activate`; `Activation` calls these. A refused store is
  `WorldError::Budget` and fails the cell, as WPART-22's are. No implementer changes.
- `euc_world` (`planner.rs`): `StreamingPlanner::set_pressure(PressureLevel)`. At Hard and
  above the next plans keep a cell only within its load radius (the keep margin is 0 for the
  source where it is now), and a look-ahead sample wants no cell that is not wanted already
  (prefetch halts; what was already asked for stays, since a source is on its way to it).
  Cells within a source's load radius and pinned regions are wanted exactly as before.
  `PlanStats` gains `shed` (wanted cells released only because of pressure) and
  `prefetch_held` (look-ahead wants held back).
- `euc_world` (`partition.rs`): `PressureInput` says where the partition's level comes from:
  `Memory` (the default) reads `MemorySystem::scope_pressure` for the global scope and the cell
  arenas' tag once at the start of each `update`, the worse of the two; `Fixed(level)` takes a
  level the host gives, for a replay, a test or a host with its own policy. At Critical the
  HLOD hold (`may_deactivate`) lets a released cell go at once. `StreamingStats` gains the level
  read and three counters.
- `euc_world_cook`: `world_stats` reports the level and the counters.

**API.**

```rust
// euc_world
pub struct CellStaging<'a> { /* cell, Option<&'a CellArena> */ }
impl<'a> CellStaging<'a> {
    pub fn cell(&self) -> CellId;
    pub fn arena(&self) -> Option<&'a CellArena>;      // None: a layer switched on later
    pub fn store<T: Copy>(&self, values: &[T]) -> Result<Option<ArenaSlice<T>>, WorldError>;
    pub fn read<T: Copy>(&self, at: ArenaSlice<T>) -> Option<&'a [T]>;
}
pub trait CellPayloadKind {
    // ...as before, plus:
    fn on_loaded_staged(&mut self, cell: CellId, layer: Option<DataLayerId>, bytes: &[u8],
        staging: &CellStaging<'_>, world: &mut World) -> Result<(), WorldError>;  // provided
    fn on_activate_staged(&mut self, cell: CellId, staging: &CellStaging<'_>,
        world: &mut World);                                                       // provided
}
impl StreamingPlanner { pub fn set_pressure(&mut self, level: PressureLevel);
    pub fn pressure(&self) -> PressureLevel; }
pub struct PlanStats { /* ... */ pub shed: u32, pub prefetch_held: u32 }
pub enum PressureInput { Memory, Fixed(PressureLevel) }
impl WorldPartition { pub fn set_pressure_input(&mut self, input: PressureInput);
    pub fn pressure_input(&self) -> PressureInput; }
pub struct StreamingStats { /* ... */ pub pressure: PressureLevel,
    pub cells_shed_on_pressure: u64, pub prefetch_held_on_pressure: u64,
    pub holds_dropped_on_pressure: u64 }
```

**Steps.**
1. `CellStaging` and the two provided methods; `Activation::stage`, `activate` and the layer
   path call them with the cell's arena, or none for a later layer.
2. `set_pressure` in the planner: the keep radius and the look-ahead rule, and the counts.
3. `PressureInput` in the partition: read once before the plan, handed to the planner, and
   the Critical rule in the hold. Stats and the surface.

**Tests.** `euc_world` (`tests/staging.rs`): a kind that stores its decoded data through
`CellStaging` has it in the cell's arena, reads it back when the cell activates, and the arena's
row grows by it; a later layer's staging has no arena; a kind with only the old methods is
called as before; a store refused by the arena fails the cell and spawns nothing.
`tests/pressure.rs`: at Hard the cells kept only by the margin are released and no others;
pinned cells and cells within a load radius stay at every level; look-ahead requests halt at
Hard and resume at Ok; at Critical a cell held for its proxy goes and at Hard it does not; the
same sources and the same levels give the same timeline twice; with `Memory`, a `MemTag::World`
budget the cells pass sheds the margin and the tag's charge falls (its own test binary, since
budgets are process-wide).

**Settings.** None: the levels are memory's (`mem.pressure_*_pct` and the tags' budgets).

**Done when.** `cargo test -p euc_world -p euc_world_cook --features euc_world_cook/tools`
and `cargo run -p xtask -- ci` pass.

**Review.** Nothing pinned, under a source or within its load radius is ever released for
pressure; the level is read once per `update`, at its start, so a tick sees one level;
`Fixed` makes the partition's decisions independent of the process's memory; kinds that do
not stage keep their behaviour exactly.

**Spec.** Module spec "Threading and memory", Integration points (memory); memory's spec, Cell
arenas and Budgets and pressure.

**Built (review).** As above. Provisional on: WPART-22 (review; this WP stages in its arenas)
and MEM-13 (review; its scoped pressure and the game client's `end_frame`), and through them
MEM-06 (review). Choices made here:
- **Two provided methods, not a changed signature.** `on_loaded_staged` and
  `on_activate_staged` default to `on_loaded` and `on_activate`, so terrain, navigation,
  population and statics compile and behave exactly as before, and nothing had to be agreed
  with them before this landed. A kind opts in by overriding them. No kind in the engine does
  yet: each decodes into owned structures that it moves into a world resource on activate, so
  the arena would only hold its data between load and activate. Moving a kind's data into the
  arena for the cell's life is that module's change.
- **`CellStaging` is a view, not the arena.** It names the cell and lends the arena while the
  callback runs; a kind keeps `ArenaSlice` handles, which read nothing once the cell's arena is
  released (after the kind's `on_unloaded`). A layer switched on later gets no arena, the rule
  WPART-22 set; layers that come with the cell share its arena.
- **Pressure is read, not subscribed to.** `update` reads one level at its start, through
  `PressureInput`, rather than keeping what an `on_frame_pressure` callback last said: one tick
  sees one level whatever thread ends the memory frame, and a server or tool that never ends a
  frame still sees a tag's level (levels settle on every reservation and release). This is how
  RHI-23's staging telemetry reads its scopes. `Fixed` takes memory out of the decision for a
  replay, a lockstep simulation or a test, so the same sources and levels give the same loads
  and evictions (`the_same_sources_and_levels_give_the_same_loads_and_evictions`).
- **Which scopes.** The worse of `PressureScope::Global` and the cell arenas' tag
  (`MemTag::World` by default), as RHI-23 takes the global scope and its own tag.
- **What goes at each level, from memory's Budgets and pressure table.** Soft changes nothing
  (caches trim). Hard: the keep margin is given up, so cells no source is in range of go, and
  prefetch halts: a look-ahead sample asks for no new cell, while one it asked for before stays
  wanted, since a source is on its way and releasing it would waste the read and pop in.
  Critical: also the HLOD hold, so a cell kept only until its proxy is on screen goes at once;
  that can show a hole for the proxy's fade, which at Critical is the lesser harm. Cells within
  a source's load radius, pinned regions and always-loaded levels are wanted at every level.
  The outline put the proxy hold at Hard; it is at Critical here, since dropping it can show a
  hole (module invariant 2).
- **All the margin at once, not `over_by_bytes` of it.** Shedding by bytes would make the set
  depend on the exact byte count of every arena; all of the margin is simple, the same on every
  machine, and the margin is not brought back after the level falls, because nothing is in range
  of it. A source pacing on a boundary under Hard can load and unload a cell repeatedly; that is
  the cost of having no margin.
- **Budget rows.** No row moves and none is added: the planner's added work is a set lookup per
  look-ahead cell at Hard, and the pressure read is two locked reads a tick (the Planner tick
  row). The Resident memory row (`MemTag::World`) is what this answers: with a World budget the
  cells reach, the tag reads Hard, the margin is shed and the tag's charge falls below the
  budget in the same tick it is read (`tests/pressure_memory.rs`).
- **Not metrics.** The level and counters are in `StreamingStats` and `world_stats`, not
  `WORLD_METRICS`, a fixed list with its own review.

Tests: `euc_world` `tests/staging.rs` (a kind stages its data in the cell's arena, reads it back
when the cell activates and loses it with the arena; a later layer stages on the heap and never
grows the arena, one that comes with the cell stages in it; a kind with only the old methods is
called as before; a store the arena refuses fails the cell, which never activates);
`tests/pressure.rs` (Hard sheds exactly the margin cells and keeps every pinned and in-range
cell; Soft changes nothing; Critical keeps pinned and in-range cells too; the margin is not
brought back at Ok; a source pacing on a boundary at Hard never loses a cell in range;
prefetch halts at Hard, resumes at Ok, and keeps what it already asked for; Critical lets a
held cell go and Hard does not; two drives with the same sources and levels give the same
timeline and stats); `tests/pressure_memory.rs` (with `Memory`, a World budget the cells reach
sheds the margin, the charge and the level fall, and `Fixed` is not moved by memory).

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): met, reviews/done-sweep/batch32-ruling.md P6: both are done, and MEM-06's `cells.rs` review came through WPART-22's. WPART-22 (done) and MEM-13 (done): carried; this WP is provisional on them, and on MEM-06's protected `cells.rs` review through WPART-22.
- Person check (delegated, Decision Maker, 2026-11-29): ruled: fade holds may drop at Critical; loading-proxy holds may not; filed as WPART-33 (batch32-ruling.md F3). The Critical rule lets a cell go before its proxy is on screen, which can show a hole for the fade; confirm that order against module invariant 2.
- Terrain's and navigation's kinds staging their decoded data in the arena: their modules' change, not built here.
- A setting to turn the pressure response off or move it to other levels: none added; the levels follow memory's `mem.pressure_*` settings and the tags' budgets.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 5; filing: WPART-33, loading-proxy holds kept at Critical (F3); record `reviews/done-sweep/WPART-30.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### WPART-15 Interiors and portals

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | WPART-11, WPART-13, WPART-14 | done |

**Ruling.** Expanded by delegated ruling (Decision Maker, 2026-12-18):
`reviews/wpart15-ruling.md`, D1 to D10. An interior is keyed to one exterior host cell (the cell
`GridDesc::assign` gives its bounds) and is not a `CellId`; the manifest goes to version 2 with
interior and portal tables; the planner searches a `PortalGraph` per source; interiors activate
as a diff on the active host; the generated city with at least 50 doors and the `interior_hop`
gate are WPART-39.

**Goal.** Interior cells keyed by an exterior host cell and portal set, cooked in the world
manifest, streamed through the portal graph by the D5 rule, activated as a diff on the active
host, with door state from gameplay.

**Read first.** `reviews/wpart15-ruling.md`; module spec What to build 13, "Interiors and portals",
Task slicing 12, Evolution v2, Human review; `stream/layers.rs` (the model for interior slots);
`activate/persist.rs`; `instance.rs`.

**Change.** `euc_world`: `manifest.rs` (v2), `portal.rs` (new: records, `PortalGraph`, search),
`stream/interiors.rs` (new), `stream.rs`, `planner.rs`, `activate.rs` (+ `activate/interiors.rs`),
`partition.rs`, `stats.rs`, `settings.rs`, `lib.rs`; `euc_world_cook`: `manifest.rs`.

**API.** As the ruling gives it: `PortalKind`, `PORTAL_STARTS_OPEN`, `PORTAL_STARTS_SEALED`,
`InteriorRecord`, `PortalRecord`, `WorldManifest::{interiors, find_interior, interior_payloads,
interior_dependencies, portals, find_portal}`, `PortalLink`, `PortalGraph::{interior_at, portals,
portal_openness, portal_of_door, host}`, `InteriorConfig`, `InteriorWant`, `InteriorChange`,
`CellStreamer::{set_interior_wanted, interior_state, drain_interior_changes, interior_counters}`,
`CellActivator::{activate_interior, deactivate_interior}` (defaulted),
`CellPayloadKind::{supports_interiors, on_interior_activate, on_interior_deactivate,
on_interior_unloaded}` (defaulted), `WorldPartition::{portal_graph, set_portal_openness,
set_portal_sealed, interior_state}`, the `StreamingStats` interior fields, and
`ManifestBuilder::{add_interior, add_portal, add_interior_payload, add_interior_dependency}`.

**Built.** Gate: WPART-39's `interior_hop`. WPART-15 is marked done only with WPART-39 at review
or done (ruling D9). Provisional on: none (WPART-11, WPART-13 and WPART-14 are done).

- *Manifest v2.* `MANIFEST_VERSION` is 2 with a new `MANIFEST_SCHEMA_HASH`. The header is 72 bytes
  (it gains `interior_count` and `portal_count`, u32 each, and keeps 4 zero bytes at the end). Two
  tables follow the dependencies: interiors (80 B: id, payload and dependency counts, host,
  `f64` bounds, payload and dependency starts, stored bytes; ascending by id) and portals (72 B:
  id, from, to with `u32::MAX` for the exterior, kind, flags, door guid or 0, `f64` centre,
  `f32` normal and half extents; ascending by id). Interior payloads and dependencies sit after
  every cell's, grouped by interior in id order. The reader checks every field once (zero
  padding, exact length, ranges, base content only, the host is the cell `GridDesc::assign`
  gives the bounds and is in the cell table, the portal's ends exist and differ, unit normal and
  positive extents) and never panics. A version 1 file is refused by its version, before its
  shorter header is measured, with "cook the world again".
- *Cook.* `ManifestBuilder` takes `InteriorDesc { id, bounds }` and `PortalDesc` (an alias of
  `PortalRecord`) in any order, computes each host and lists it in the cell table, and refuses in
  `finish`: a duplicate interior or portal id with different values, a portal whose interior is
  missing or that joins an interior to itself, a portal centre more than 0.5 m outside an
  interior it joins, a non-unit or non-finite normal or extent, an interior with no portal or not
  reachable from the exterior, an interior payload in a data layer, bounds that are not finite or
  that no cell holds, and the reserved id `u32::MAX`. -0.0 is written as +0.0. Interior content
  never feeds HLOD: the HLOD cook reads the world file's objects, not the manifest.
- *`PortalGraph`.* Built once from the manifest, in sorted vectors, with exterior portals indexed
  by the leaf cell under their centre and interiors by host cell. `interior_at` looks at the hosts
  whose loose bounds hold the point and picks the smallest interior, then the lowest id. Door
  state (openness 0 to 1, sealed) is held for every portal; `set_portal_openness` refuses an
  unknown portal or a NaN and clamps; an opening always reads 1. The search is Dijkstra over
  portals from the source's interior or the exterior, with straight 3D legs inside one space, by
  `f64::total_cmp` then `PortalId`, never crossing a sealed portal and settling nothing past the
  keep radius; it uses `BTreeMap`, `BTreeSet` and `BinaryHeap`, no hash container.
- *Planning (D5).* `StreamingPlanner::plan_interiors` runs before `plan` each tick: an interior
  reached within `world.interior_stream_radius_m` is wanted `Loaded`, within
  `world.interior_activate_radius_m`, along open portals within the stream radius, or with a
  source inside, `Active`; wants are kept to 1.25 times the radius. A loaded want is due when the
  source at its speed (at least 1 m/s) reaches the activate radius; an active one when first
  wanted. A pinned region's interiors are wanted active, and `is_region_ready` waits for them.
  New wants wait while the bytes in flight are at budget, except an occupied or pinned interior.
  The host of every wanted interior is wanted by `plan` past both budgets, as the cell under a
  source is.
- *Streaming.* `CellStreamer` keeps a slot per interior (`stream/interiors.rs`) through the cell
  states; it reads and activates only while the host is `Active` and wanted, steps after the cells
  on the same `ActivationBudget`, counts its reads in `in_flight_bytes`, retries a failed read
  with the cell machine's backoff and fails the interior, never the host, out of retries or when
  the activator refuses. A host whose interiors are not all `Unloaded` does not start to
  deactivate. Interior deadlines count in `deadlines_met` and `deadlines_missed`.
- *Activation.* `Activation::activate_interior` spawns an interior's entities and level instances
  into a list of its own on the host's `LiveCell` (heap staging, no arena), with the base
  content's rule for a guid that is already live; `deactivate_interior` reads each entity back
  into the host's persistence and despawns it, newest first. Interior entities are in
  `owned_entities`, `live_entities`, `release_entity` and `adopt_entity`'s checks. A kind whose
  `supports_interiors` is false fails the interior with a `PayloadDecode` that names the kind.
- *Stats.* `StreamingStats` gains `interiors: [u32; 7]`, `interior_pop_ins_now`,
  `interior_pop_in_ticks`, `interior_pop_in_events` and `interior_hole_ticks` (D6), and `publish`
  writes `euc.world.interior_pop_in` and `euc.world.interior_hole` (`WORLD_METRICS` has 14).
- *Settings.* `world.interior_stream_radius_m` is live, and `world.interior_activate_radius_m` is
  new (Int 2 to 100, default 15) and live, with a rule that it is no more than the stream radius;
  `from_settings` refuses one above it.

Deviations from the ruling, each the smallest that works: `CellPayloadKind` also gains
`on_interior_loaded` (defaulted to an error), since the ruling's hooks had no step that hands a
kind its bytes; `PartitionSettings` gains `interiors` and `WorldPartition` gains `with_interiors`,
`interior_config`, `interior_plan_stats` and `interior_pop_ins`; the planner's API adds
`plan_interiors`, `InteriorPlanStats`, `wanted_interiors`, `interior_due_tick`, `interiors_seen`
and `interiors_occupied`; an interior is "open" when any path to it within the keep radius is
open, not only the shortest.

**Tests.** `euc_world_cook` (`tests/interiors.rs`): `interiors_and_portals_round_trip`,
`one_encoding_for_any_order`, `the_builder_refuses_bad_interiors` (every D3 case),
`the_reader_refuses_damaged_interior_tables`. `euc_world` unit: `version_1_is_refused_by_version`,
`interior_at_picks_the_smallest_then_lowest_id`, `door_guids_map_to_portals`,
`set_portal_openness_clamps_and_refuses_unknown`, `the_search_never_crosses_a_sealed_portal`;
`tests/fuzz.rs` has a seed with interiors and portals and walks them and the graph.
`tests/interiors.rs`: every test the ruling names, and `interior_radii_come_from_settings`. The
manifest golden `GRID_TEST_HASH` and the fuzz seed `fuzz/seeds/world_manifest/empty` are the v2
bytes.

Still open:
- Its gate, `interior_hop` over a generated city with 88 doors, is WPART-39 (review).
- Person check, met (delegated, `reviews/done-sweep/sweep11-ruling.md` and
  `reviews/p5/rendering-batch-signoffs.md` 4): the MWMF v2 interior and
  portal tables (module "Human review required"). The format needs no second read
  unless its bytes change.
- Carried to VER-20: the `euc.world.activate` span through the full `interior_hop` on the
  reference machine (WPART-39).
- Not built here, filed: portal frusta and HLOD inside (WPART-40, review); interiors from the world file,
  drawn by `WorldStatics`, and the `world_portals` and `world_set_portal` tools (WPART-41,
  review).
  `SpatialQuery` does not carry `interior_at`, `portals` or `portal_openness` until the partition
  implements it (D7); audio's AUD-34 reads `PortalGraph`.

**Done when.** `cargo test -p euc_world -p euc_world_cook`; `cargo run -p xtask --
check-settings`; `cargo run -p xtask -- ci`.

**Review.** No `HashMap`/`HashSet` in the search or slots. Data-layer tests unchanged. The version
bump caught by the schema hash. A failing test for each D3 refusal. Person check (delegated to
review): the MWMF v2 interior and portal tables.

**Spec.** Task slicing step 12; What to build item 13; Evolution path v2; "Interiors and portals".

**Done.** Marked done by delegated review (Decision Maker, 2026-12-24): `reviews/done-sweep/sweep11-ruling.md` approved the MWMF v2 format, whose reader and writer have not changed since, and held the package only until WPART-39 was at review or done (`reviews/wpart15-ruling.md` D9). WPART-39 is at review. The activate span on the reference machine is WPART-39's, for VER-20. Base: main `142ea5fe1`, which passed the full `xtask ci` as `0acf5ab3b` (same tree, `08375a092`; layer 1.3.275 on, no message from it). Every dependency is `done`.

### WPART-16 Scene-aware HLOD: baked material atlases

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | WPART-09, WPART-20, WPART-28, LGT-20, GEOM-05 | done |

**Ruling.** Expanded from the outline "In-house spatial index and scene-aware HLOD" by
`reviews/wpart16-ruling.md` (Decision Maker, delegated, 2026-12-18). D1 splits it: this WP is
the atlas cook, its formats and the runtime's read; drawing is WPART-42, the night mask
WPART-43, GPU desirability the outline WPART-44. Index tuning leaves it and is not filed
(VER-20 files a WP if the reference bench misses). The text below is the ruling's.

**Goal.** D2 to D5: a proxy with a mesh can carry a CPU-baked atlas, cached and streamed with it.

**Read first:** the ruling; module spec "HLOD", Evolution v2, invariant 6; WPART-08, 19, 20, 27
Built; `euc_lighting_bake/src/uv.rs`; `euc_geometry_build/src/impostor.rs` (`Texture`,
`decode_texel`); `euc_asset_pipeline` `cook_texture_with`, `decode_material`, `texture_preview`.

**Change.** `euc_geometry_build`: `charts.rs` (new, moved), `sample.rs` (lifted).
`euc_lighting_bake`: `uv.rs` calls it. `euc_world`: `hlod.rs`, `hlod_runtime.rs`, `lib.rs`,
`tests/hlod.rs`, `tests/fuzz.rs`. `euc_world_cook`: `hlod.rs`, `hlod_atlas.rs` (new),
`hlod_cache.rs`, `world_command.rs`, `lib.rs`, tests. The settings file.
`euc_world_render/tests/common` only gains the new fields.

**API** (binding names):
```rust
// euc_world. MHLD v3 header +24 B: atlas id, emissive_scale f32, atlas_px u16, 2 zero bytes. MHAT: magic,
// version u16, side u16, flags u16 (bit 0 emissive), 2 zero, four u32 lengths, the MTEX blobs; exact length.
pub const HLOD_DESC_VERSION: u16 = 3; pub const HLOD_ATLAS_KIND: u64; // payload_kind_hash("hlod_atlas")
pub const HLOD_ATLAS_MAGIC: [u8; 4] = *b"MHAT"; pub const HLOD_ATLAS_VERSION: u16 = 1;
pub struct HlodDesc { /* v2, and: */ pub atlas: AssetId, pub atlas_px: u16, pub emissive_scale: f32 }
pub struct HlodAtlas<'a> { pub px: u16, pub albedo: &'a [u8], pub normal: &'a [u8], pub orm: &'a [u8],
    pub emissive: Option<&'a [u8]> } // each an MTEX, not decoded here; parse never panics
impl<'a> HlodAtlas<'a> { pub fn parse(b: &'a [u8]) -> Result<Self, WorldError>; pub fn encode(&self) -> Vec<u8>; }
impl HlodRuntime { pub fn atlas_bytes(&self, cell: CellId) -> Option<&[u8]>; }
// euc_world_cook
pub trait HlodMaterials: Sync { fn cooked_material(&self, id: AssetId) -> Result<HlodMaterialBytes, String>; }
pub struct HlodMaterialBytes { pub material: Vec<u8>, pub textures: Vec<(AssetId, Vec<u8>)> } // content_hash()
impl HlodMaterials for BTreeMap<AssetId, HlodMaterialBytes> {} pub struct NoHlodMaterials;
// HlodSource + material_hashes: Vec<ContentHash>; HlodSettings + atlas_px: u16 (0: none);
// HlodProxy + atlas_id, atlas: Vec<u8>; HlodProxyStats + charts, texels_baked, texels_unmatched;
// HlodCooker + materials: &dyn HlodMaterials; build_hlod(.., meshes, materials, settings);
// cook_world_hlod(.., out, settings: &HlodSettings); HlodError + StaleMaterial { guid, material }, Atlas { cell, reason }
pub const HLOD_ATLAS_PADDING_PX: u32 = 4; pub const HLOD_STEP_VERSION: u32 = 3;
pub fn hlod_atlas_id(world: AssetId, cell: CellId) -> AssetId; // derive(world, "hlod/<cell>/atlas")
```

**Steps.** 1. Move the layout core with its unit tests; `generate_lightmap_uvs` keeps API and
bytes. 2. Atlas proxies merge positions and normals in one group (D3), then `simplify_mesh`.
3. Charts: `texels_per_m` 1024, `max_resolution` = `atlas_px`, padding 4 (the full side at the
largest scale); split vertices at seams. 4. Bake set: the unsimplified merged triangles with
their samplers (an object's material, `material_hashes` checked as `mesh_hash` is; a child's
decoded atlas) in a uniform grid of sorted vectors. 5. Per texel centre in a proxy triangle: P
and N; the nearest hit along ±N within `max(2·error_m, two texels, 0.05 m)`, else the nearest
point within it, else unmatched (counted). Sample at the texel's footprint mip. 6. Dilate by the
padding; the rest the atlas mean. 7. Cook, pack `MHAT`, list `hlod_atlas`; an atlas proxy lists
no materials as dependencies, still its impostors. 8. The recipe adds material hashes,
`atlas_px`, `TEXTURE_PROCESSOR_VERSION`. 9. Runtime: a proxy is resident only when its atlas
parses and matches `desc.atlas` and `atlas_px`, else given up like a bad descriptor.
10. `cook_world_hlod` reads cooked materials and textures from the cook.

**Tests.** `euc_world`: `a_v3_descriptor_with_an_atlas_reads_back`,
`version_2_descriptors_are_refused`, `an_atlas_descriptor_with_materials_or_no_mesh_is_refused`,
`an_atlas_container_reads_back_and_refuses_damage` (20,000 seeded cases), fuzz target
`world_hlod_atlas`; `tests/hlod.rs`: `atlas_payloads_are_never_part_of_a_cells_own_load`,
`a_proxy_with_an_atlas_is_resident_only_once_its_atlas_is_in`,
`a_proxy_whose_atlas_disagrees_with_its_descriptor_is_given_up`.
`euc_world_cook/tests/hlod_atlas.rs`:
`an_atlas_proxy_is_one_submesh_with_its_charts_inside_the_square` (no texel claimed twice);
**the gate** `the_atlas_matches_the_materials_it_was_baked_from` (generated houses, constant
walls, a 4 m checker roof: level 1 ≥ 98% of wall texels within 6/255 and ≥ 90% of checker texels
a texel clear of an edge within 12/255; level 2 ≥ 95% of wall texels within 10/255);
`a_level_2_atlas_is_baked_from_its_childrens_atlases` (no child material read);
`the_normal_atlas_keeps_the_shape_the_simplifier_took_away` (a 5,000-triangle sphere cut to
~200: mean angle to the radial normal ≤ 3°, at most half the face normals');
`materials_share_edges_once_the_atlas_is_on`; `orm_is_baked_and_emission_only_where_a_source_emits`;
`atlas_px_zero_builds_todays_proxies`; `atlases_do_not_depend_on_source_order_or_worker_count`;
`a_material_whose_bytes_changed_is_refused`; `bad_atlas_settings_are_refused`;
`an_atlas_at_512_is_about_a_megabyte` (≤ 1.1 MB; emissive ≤ 0.36 MB more).
`tests/hlod_cache.rs`: the one-building gate with atlases on,
`a_changed_texture_rebuilds_the_proxies_above_every_object_that_uses_it`,
`every_atlas_step_double_cooks_to_the_same_bytes`. `tests/world_command.rs`:
`world_hlod_writes_atlases_from_the_cooks_materials`. Every lighting-bake and impostor test
unchanged.

**Settings and docs.** D10: `world.hlod_atlas_px` (Int 0 to 4096, default 0, restart, phase 5,
not live); the cook refuses all but 0 or a power of two from 64. Implementation status (a Review
paragraph; WPART-08's "no baked material atlas" points here), "Where the code stands",
`progress.md` row 11; the `xatlas` row is a person's.

**Done when.** `cargo test -p euc_geometry_build -p euc_lighting_bake -p euc_world -p euc_world_cook`;
`cargo run -p xtask -- check-settings`, `check-deps`, `check-server`; `cargo run -p xtask -- ci`.

**Review.** No GPU, `HashMap` or new third-party crate; `euc_world` gains no dependency;
lightmap and impostor bytes unchanged; a parent reads no child material; the gate fails with a
mean-colour bake.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (HLOD, Evolution path v2,
invariant 6).

**Built.** `euc_geometry_build::charts` (new) is LGT-20's chart layout, moved from
`euc_lighting_bake/src/uv.rs`: `layout_charts(positions, indices, &ChartSettings)` gives a
`ChartLayout` (side, chart count, remap, indices, UVs), with the skyline packer, `pack`,
`round4` and `overlap` public; the skyline and hull unit tests moved with it.
`generate_lightmap_uvs` keeps its API and checks and calls it: the pinned lightmap and UV hashes
(`the_lightmap_bytes_are_pinned`) and every lighting-bake test pass unchanged, and a by-hand pin
of nine meshes and settings (grid, a 300-triangle soup, a heightfield; three densities) gave the
same bytes before and after the move. `euc_geometry_build::sample` (new) is the impostor
baker's sampler made public (`Texture` with its box-filtered mips, `level_for`, bilinear
`sample`, `srgb_table`, `srgb_encode`, `unorm8`, `decode_texel`); `impostor.rs` imports it and
every impostor test passes unchanged. `euc_lighting_bake` and `euc_world_cook` now depend on
`euc_geometry_build` (a lower layer, no new third-party crate).

`euc_world`: `HlodDesc` is `MHLD` version 3 (96-byte header: atlas id at 72, emissive scale at
88, atlas side at 92, two zero bytes); version 2 is refused. With an atlas the proxy has a mesh,
no material and a side that is a power of two from 64 to 4096; without one, side and scale are
0. `HlodAtlas` reads and writes `MHAT` version 1 in place (28-byte header; each texture must be
non-empty and start with `MTEX`; never panics). `HLOD_ATLAS_KIND` (`hlod_atlas`) is an HLOD kind
(`is_hlod_kind`), so a cell's own load never reads it, and `HlodRuntime` reads it with the
proxy's other payloads: a proxy is resident only when the atlas payload is the one its
descriptor names and parses at its side; otherwise, or with an atlas beside a descriptor that
names none, it is given up like a bad descriptor. `HlodRuntime::atlas_bytes` hands it on.

`euc_world_cook`: with `HlodSettings::atlas_px` above 0, `build_proxy` merges every material of
a proxy into one group (an object's submeshes share its vertices, and source UVs are dropped
so vertices that differ by them weld), simplifies it, and `hlod_atlas.rs` bakes: charts at
1,024 texels a metre and padding 4 into the full side; the proxy mesh split at seams, one
submesh, `uv0` the atlas's, no material. The bake set is every merged triangle before
simplification with its sampler (an object's cooked material, decoded with `decode_material`
and its textures' top levels, hash-checked against `HlodSource::material_hashes` before it is
decoded; a child proxy's decoded atlas), in a uniform grid of ascending triangle lists. Each
texel centre inside a proxy triangle (first claim wins) takes the nearest hit along its normal
either way within `max(2·error, two texels, 0.05 m)`, else the nearest point within it, else it
is counted unmatched; it samples albedo (base colour × texture), orm (occlusion, roughness,
metallic; alpha 0), emission (factor × texture) and the source's interpolated normal (or the
child's normal atlas) at the mip of its footprint. Four passes of dilation, then the mean of
the baked texels. `cook_texture` (block, full mips, default BC7 quality) cooks albedo and
emissive as BC7 sRGB and normal and orm as BC7 linear; the emissive texture is written only
where something emits, over `emissive_scale`, the largest emission. The manifest lists the atlas
as the cell's `hlod_atlas` payload and no material. `HLOD_STEP_VERSION` is 3: the packed proxy
carries the atlas and the three new counters, the recipe the atlas side, the texture cook's
version and, with atlases on, each object's material hashes. `cook_world_hlod` takes the
settings (the `eucalyptus-cook-world` binary passes the defaults: no atlas) and reads each
object's cooked material and its textures from its own cook; a material inside a scene is named
`path#material/Name`. `world.hlod_atlas_px` is in the settings file (default 0, not live).

Measured in the debug test build on the 4-core container (not the reference machine, VER-20's):
`an_atlas_at_512_is_about_a_megabyte`'s two cooks of a level 1 proxy with a 512 atlas take a few
seconds each; a 512 atlas of one house is 1.05 to 1.1 MB, and an emissive texture adds ≤ 0.36 MB.

Tests: every test the ruling names, as named. Beyond them: `euc_geometry_build` `charts` unit
tests (a cube is six charts that never overlap; bad meshes and settings refused);
`euc_world_cook` `hlod_cache` unit test
`a_packed_atlas_proxy_unpacks_to_itself_and_its_atlas_must_be_its_own`; and
`an_edit_to_one_building_rebuilds_only_the_proxies_above_it_with_atlases_on` is the
one-building gate with atlases on. The atlas tests run on a three- or four-level grid of 128 m
leaves to keep a debug run short.

Still open:
- Person check (delegated to review): MHLD v3 and MHAT v1.
- Nothing drew an atlas at this WP, so `world.hlod_atlas_px` shipped 0. Atlases are drawn (WPART-42,
  review), and the setting is 512 since WPART-45 (review). The night mask is WPART-43.
- Charts under a texel baked nothing and no error said so: fixed in WPART-45 (review).
- Cook time on the reference machine and resident bytes on real content: VER-20 and VER-23
  (D7).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/done-sweep/sweep11-ruling.md`. MHLD v3 and MHAT v1 approved. Cook time carried to VER-20, resident bytes to VER-23. Base: main `b7a0eda19`, gated as `73a1cd775` (same tree, `7a5468ad`). Every dependency is `done`.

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

### WPART-23 Test the due-tick to deadline and priority mapping

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | WPART-03 | done |

**Goal.** Off the P3b → P4 gate. Filed by the WPART-03 done ruling (`reviews/done-sweep/batch11-ruling-b.md` B1).
`due_ticks_become_deadlines_once_the_time_is_set` (`bridge.rs`) asserts only that the request ends
`Ready`, so a mapping that always gives `(Near, None)` passes it. Factor the mapping into a pure
function and assert the deadline and priority for set and unset times. The test's `settle` loop is
unbounded with `yield_now`: give it an iteration bound in the same change.

**Tests.** The mapping's deadline and priority for a set and an unset time; a mutation to
`(Near, None)` fails.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (streaming).

**Built.** As above. Provisional on: none (WPART-03 is done). The mapping is
`due_priority(due_tick, time) -> (IoPriority, Deadline)` in `bridge.rs`, private, and
`IoBridge::request` calls it. `due_ticks_map_to_a_deadline_and_priority` asserts every branch:
no time set gives `(Near, None)` for any due tick; late and due-now give `(Critical, Asap)`; due
later gives `(Visible, By(now + tick_len × ticks_left))`; no due tick gives `(Near, None)`; a
deadline past what an `Instant` can hold gives `(Near, None)` without overflowing. The
`(Near, None)` mutation fails the critical and visible asserts. The tests' `settle` loop gives
up and panics after 50,000,000 polls, a bound no healthy read in the simulated device comes
near, instead of spinning forever. The old end-to-end test stays.

Still open:
- none.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-b.md` B1; record `reviews/done-sweep/WPART-23.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; `due_ticks_map_to_a_deadline_and_priority` at L15765). Every dependency is `done`.

### WPART-24 Parse each entity payload once per activation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | WPART-06 | done |

**Goal.** Off the P3b → P4 gate. Filed by the WPART-06 done ruling (`reviews/done-sweep/batch12-ruling-b.md` B1). `activate` calls
`parse_entities` again on every tick while a cell is Activating and then skips to `live.next.1`,
so a cell of N entities at budget B parses about N/B times (O(N²/B) in total). Keep the parsed
payload in the activation state. WPART-10's `activate_layer` does the same for a layer's
entity payload on every tick it resumes (`activate/layers.rs`:474); keep that parsed payload
too (`reviews/done-sweep/batch13-ruling-b.md` B5). WPART-11's `step_runs` parses an instance's
level payload again for each instance on every tick it resumes (`activate/instances.rs`:112);
keep that parsed too (`reviews/b13-fixes-pr547-review.md` G7). The activation bench stays
WPART-14's.

**Tests.** A test that counts parses across a multi-tick activation (no timing): one per cell.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (activation).

**Built (review).** As above. Provisional on: none (WPART-06, WPART-10 and WPART-11 are
done). Choices made here:
- **A layout kept beside the bytes.** `EntityPayload` is now its bytes plus an
  `EntityLayout` (where each type path and entity record starts), owned after `parse` or
  borrowed from a kept one through `EntityPayload::with_layout` (crate-private). The streamer
  owns the payload bytes and lends them to each tick's call, so the activation state cannot
  hold a borrowed `EntityPayload` across ticks; it holds the layout, and each tick rebuilds the
  view in O(1). A type path is checked as UTF-8 again when a component is read (the cost of
  the path, not the payload) so the crate stays free of `unsafe`.
- **Parsed when staged, all at once.** `activate/parsed.rs` parses every entity payload and
  every cooked level among a cell's (or a switched-on layer's) payloads once, before anything
  is spawned, as the old check did, and keeps the result in `LiveCell` (or `LiveLayer`) until
  the cell (or layer) is active. Each level instance run copies the layouts of the levels it
  places when it is planned, so `step_runs` reads a level's entities with no parse.
- **Counted.** `ActivationCounters::payloads_parsed` counts entity and level payloads parsed by
  the pipeline: one each per activation. The instance expansion's own reading of levels when a
  list is planned is the expansion's (WPART-11) and is not counted.
- **Public API:** `EntityPayload::types` returns an iterator of `&str` instead of a slice,
  since the paths are no longer held as a `Vec<&str>`.

Tests: `each_entity_payload_is_parsed_once_however_many_ticks_it_spawns_over` (380 entities at
10 a tick, two parses, a third when a cell comes back), `a_layers_entity_payload_is_parsed_once_per_switch_on`
and `each_level_is_parsed_once_however_many_instances_and_ticks` (ten instances of a nested
level at 3 entities a tick, one parse per level payload).

Still open:
- none. The activation bench stays WPART-14's.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, on a code read of #591 (no B or S); record `reviews/done-sweep/WPART-24.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### WPART-25 HLOD cook: an empty level range that cannot panic

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | WPART-08 | done |

**Goal.** Off the P3b → P4 gate. Filed by the WPART-08 done ruling (`reviews/done-sweep/batch12-ruling-b.md` B4). `level_range`
(`euc_world_cook/src/hlod.rs`) falls back to `CellId::from_bits(1)..=CellId::from_bits(0)` as "an
empty range", but `BTreeMap::range` panics when start > end. It is unreachable today, since the
loop runs over `1..=grid.top_level()`. Return early, or use an empty `Option`, and fix the comment.

**Tests.** The fallback is exercised directly and gives no proxies, with no panic.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (HLOD).

**Built.** As above. Provisional on: none (WPART-08 is done). `level_range` is gone:
`at_level(map, level)` gives the entries of a cell-keyed map at one level, and a level no
`CellId` can have gives none, since `CellId::new` refuses it and no range is made. The unit
test calls it past the last level and at `u8::MAX` (nothing, no panic) and at real levels
(their cells only).

Still open:
- none.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-b.md` B2; record `reviews/done-sweep/WPART-25.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; the HLOD level test at L16140). Every dependency is `done`.

### WPART-26 Key or version MCEL values by component layout

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WPART-06 | done |

**Goal.** Off the P3b → P4 gate. Filed by the sweep's check that `reviews/done-sweep/batch12-ruling-b.md` B1 asked for. MCEL values
are `euc_reflect::to_binary` with no type version (REFL-05's `encode_versioned` is not used), and
no cook key covers entity payloads: `EntityPayloadBuilder` writes them directly, and the only
`CookStep` in `euc_world_cook` is the HLOD proxy step. So a cooked world is not re-cooked when a
component's reflected layout changes. The binary form is self-describing (type tags and field
names), so a renamed or retyped field is refused at activation (`from_value` errors, the cell
fails and undoes), not misread; a field added with `#[reflect(default)]` loads silently. Either
key the cell cook by the reflected layouts of the components it writes (so a layout change
re-cooks), or write each value with `encode_versioned` and migrate on load.

**Tests.** A cooked cell whose component gains a required field is re-cooked (key) or migrated
(version), never refused at activation in a cooked build.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (entity payloads).

**Built.** Keyed, with the layouts also recorded in the payload. Provisional on: none
(WPART-06 is done). Choices made here, for a person to confirm:
- **Key, not version.** A cooked payload is derived data: the cook can always make it again
  from the source, so the cache key is where a layout change belongs, as it is for every other
  cooked asset. Versioning each value (`encode_versioned`) would repeat a type table in every
  component of every entity, would need a migration for every layout change of every
  component a world uses, and, by REFL-05's own note, does not yet reach types inside a
  container or an enum variant. Migration stays where the source is kept: an authoring format
  that stores values versioned migrates them before the cook is handed them.
- **`component_layout_hash`** (`euc_world`): FNV-1a 64 over a component's path, kind and
  version and each field's name, written type and `optional` flag, through every nested type
  the derive recorded, and an enum's variants. It is integer-only, so it is the same on every
  platform; a unit test pins its value for a fixed type. A field added with
  `#[reflect(default)]` changes it too: a cooked cell takes the authored value, not the default.
  Not covered (REFL-14): the element type of a container beyond its written name.
- **`CellEntityCooker`** (`euc_world_cook`): one cell's entity payload as a cook step,
  `euc.world.cell_entities` version 1, keyed by the cell's entities as the
  `EntityPayloadBuilder` holds them and by `(path, layout hash)` for every component they use.
  The step checks each value against its component's current layout as it cooks (a struct
  must hold every required field, recursively through recorded field types), so a source that
  no longer fits fails the cook naming the entity and the field, never a cell at activation.
  `EntityPayloadBuilder::finish_with_layouts` and `LevelBuilder::finish_with_layouts` record
  the hashes; `finish` records none, for worlds generated and streamed in one process (the
  agent surface, the streaming gates).
- **Format change: `MCEL` version 2.** Each entry of the type table is followed by the
  component's layout hash (`u64`; 0 for not recorded). Activation compares every recorded hash
  with the running build's, from `World::reflected_info`, once per type (cached), before it
  spawns anything, and refuses a mismatched payload with `component ... was cooked for another
  layout of it ...: cook the world again`. A version 1 payload is refused as any other version
  is; nothing in this repository stores one. Cooked levels (`MLVL`) carry the new payload
  inside them and keep their own version.

Tests: `tests/cell_cook.rs` in `euc_world_cook`: a cell cooked and then answered from the
cache; the component gains a required field and the same source is not served from the cache
but cooked again and refused at cook time naming `owner`; the migrated source cooks afresh and
activates with the new field; the old build still reads its own cook; a payload cooked for the
old layout is refused in the new build before anything spawns; required and defaulted fields
both change the hash; an unregistered component cannot be cooked with layouts. The pinned hash
is a unit test in `entities.rs`.

Still open:
- Decided (delegated, Decision Maker, 2026-12-08), batch44-ruling-b.md B4.
- Not built: a caller. Nothing in the engine cooks a project's cells yet (the generators write payloads in process); the world cook that does hands its cells to `CellEntityCooker`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-b.md` B4; record `reviews/done-sweep/WPART-26.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; `tests/cell_cook.rs` at L16172; MCEL v2 approved). Every dependency is `done`.

### WPART-27 HLOD proxy render feature

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-09, GEOM-16 | done |

**Goal.** Off the P3b → P4 gate. Filed by the WPART-09 done ruling (`reviews/done-sweep/batch13-ruling-b.md` B7). A client render
feature that draws `HlodRuntime::shown()`: the proxy mesh through geometry and the descriptor's
impostors through GEOM-16, with the tick opacity interpolated. Add the module spec's golden
screenshots.

**Where it lives.** A new client crate, `euc_world_render` (L3), the way `euc_terrain_render`
is terrain's: `euc_world` is shared (a dedicated server links it) and must name no render type,
and geometry must not learn about cells (GEOM-16 adds no edge to world partition). The crate
depends on `euc_world`, `euc_geometry` and `euc_renderer` (three peer edges in `layers.ron`)
and on lower layers only (`euc_asset_pipeline` to decode the proxy mesh, `euc_asset_db`,
`euc_math`, `euc_rhi`, `euc_reflect`). Nothing in `euc_world` changes: `WorldPartition::hlod`,
`HlodRuntime::shown`, `desc`, `mesh_bytes` and `GridDesc` are all it reads.

**Read first.** Module spec: HLOD, Testing (the golden row), task slicing step 10. WPART-09
above (its Built paragraph: the fade counts ticks, a render feature interpolates). Geometry's
GEOM-16 (`euc_geometry/src/impostor.rs`: the G-buffer pass, the screen-door fade, the groups).
`euc_world/src/hlod.rs` (`HlodDesc`, `hlod_origin`), `hlod_runtime.rs`. `euc_world_cook/src/hlod.rs`
(the proxy mesh: a cooked `MSH2` mesh in metres from the cell's HLOD origin, unrotated, one
submesh per material in `HlodDesc::materials`). `euc_kernel::Time::alpha` (the render
interpolation factor). `euc_terrain_render` (a world module's render crate).

**Change.**
- `crates/world/euc_world_render/` (new): `Cargo.toml` (`side = "client"`), `src/lib.rs`,
  `src/proxies.rs` (the CPU side: `HlodProxies`, `HlodAssets`), `src/feature.rs`
  (`HlodFeature` and its WGSL), `tests/hlod.rs`, `tests/goldens/*.png`.
- `engine/Cargo.toml` (member, workspace dependency), `layers.ron` (layer 3, the three peer
  edges); a budgets baseline if a budget row names the crate (none does yet).
- `world-partition.settings.ron`: `world.hlod_draw` (new, live).
- Module spec Crate(s) and Implementation status; geometry spec Used by; `progress.md`.

**API.**

```rust
/// What the HLOD feature needs from a game's assets.
pub trait HlodAssets {
    /// The constant parameters a proxy submesh of `material` is drawn with. The proxy has no
    /// baked material atlas yet (v2), so a material is its base colour, roughness and metallic.
    fn material(&self, material: AssetId) -> MaterialParams { MaterialParams::default() }
    /// The registered impostor of `asset`, or `None` while it is not loaded.
    fn impostor(&mut self, asset: AssetId) -> Option<ImpostorId> { None }
}
#[derive(Clone)] pub struct HlodProxies; // shared table, like `Impostors`
impl HlodProxies {
    pub fn new(impostors: Impostors) -> Self;
    /// Once a tick, after `WorldPartition::update`.
    pub fn sync(&self, runtime: &HlodRuntime, grid: &GridDesc, assets: &mut dyn HlodAssets);
    /// Once a frame, before render: the factor between the last two ticks (`Time::alpha`).
    pub fn set_alpha(&self, alpha: f32);
    /// The opacity `cell`'s proxy is drawn at this frame: 0 when not drawn.
    pub fn drawn_opacity(&self, cell: CellId) -> f32;
    pub fn proxy_count(&self) -> usize;
    pub fn counters(&self) -> HlodDrawCounters;
}
pub struct HlodFeature; // RenderFeature "world.hlod"
impl HlodFeature { pub fn new(proxies: HlodProxies) -> Self; pub fn counters(&self) -> HlodFeatureCounters; }
pub const HLOD_DRAW: &str = "world.hlod_draw";
pub fn interpolate_opacity(previous: f32, current: f32, alpha: f32) -> f32;
```

**Steps.**
1. `sync`: for each `HlodDraw` in `shown()`, a proxy that is new decodes its mesh bytes once
   (`decode_cooked_mesh`) into positions, normals, indices and submeshes, each submesh with
   its material's parameters, and sets its impostor group (keyed by the cell's bits) with
   `ImpostorPlacement::from_parts` from the cell's `hlod_origin`. Impostors the assets do not
   have yet are left out and asked for again each tick until all are placed. The opacity of
   the last tick becomes the previous one; the runtime's is the current one. A proxy that left
   `shown()` keeps one more tick at current 0 (its fade ends at 0 between ticks) and is then
   dropped with its group. A mesh that does not decode is counted and drawn as its impostors
   alone.
2. `set_alpha`: every proxy's drawn opacity is `previous + (current − previous) × alpha`,
   and each impostor group is set to it.
3. The feature: new meshes are uploaded once (positions and normals in one vertex buffer,
   32-bit indices), dropped ones freed. Per main view, each proxy's bounds (the descriptor's,
   from the HLOD origin) is culled against the frustum on the CPU, and each submesh of the
   rest is one indexed draw at `VisibilityBuffer`, after the G-buffer's opaque draws, writing
   the standard model as GEOM-16's impostors do: base colour, the world normal, roughness,
   metallic, motion of a static surface, id 0. A drawn opacity below 1 drops pixels with the
   same screen-door threshold as impostors, so a proxy and its impostors fade together.
4. `world.hlod_draw` off draws no proxy mesh and sets every proxy's impostor group to 0.

**Tests** (`tests/hlod.rs`; a real `HlodRuntime` over proxies cooked by `euc_world_cook` from
generated boxes; GPU tests return early without an adapter).
- Numbers on every machine: the drawn opacity at alpha 0, ¼, ½ and ¾ of each tick of a fade
  in and a fade out is the interpolation of the runtime's opacities; a faded-out proxy is
  dropped one tick after it leaves `shown()`, with its impostor group; which proxies draw
  (`drawn` per view equals the shown proxies in the frustum, one behind the camera is culled);
  a proxy's impostors are placed when the assets have them, later if they arrive late; a mesh
  that does not decode is counted and its impostors still drawn.
- On the GPU: a proxy against the same boxes drawn as GPU scene instances, coverage IoU and the
  mean colour difference where both draw (lit like a mesh); a proxy at opacity ½ covers about
  half its pixels, 0 none, 1 all; `world.hlod_draw` off draws nothing.
- Goldens (software driver only, FLIP mean ≤ 0.01, the module spec's bound): a generated city
  streamed to rest around a source, the active leaf cells drawn as scene instances and the
  rest as proxies, from eight fixed cameras; bless with `EUC_WORLD_BLESS=1`.

**Settings.** `world.hlod_draw` (new, live). The radii, fade length and size ratio are WPART-09's.

**Done when.** `cargo test -p euc_world_render`; `cargo run -p xtask -- ci`.

**Review.** That `euc_world` gained no render type and geometry no world type; that a proxy and
its impostors fade with one opacity; that the G-buffer a proxy writes is the standard model's.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (HLOD).

**Built (review).** As above, in the new client crate `euc_world_render` (`src/proxies.rs`,
`src/feature.rs`, `tests/hlod.rs`, eight PNGs in `tests/goldens/`). Measured on lavapipe: a level 1
proxy against the eight houses it stands for, drawn as GPU scene instances with the same two
materials, covers the same pixels (IoU 1.000 over 597) and differs by 0.23 of 255 on average where
both draw; at opacity 0.5 a proxy and its impostors cover 324 of 655 pixels.
- Provisional on: WPART-09 (done), GEOM-16 (review: the `Impostors` API this feature places
  through).
- **Where it lives.** A crate of its own, as `euc_terrain_render` is terrain's: `euc_world` is
  shared (a dedicated server links it) and stays free of render types, and geometry must not learn
  about cells. The crate has three peer edges (`euc_world`, `euc_geometry`, `euc_renderer`) and
  nothing depends on it; `check-server` passes. `euc_world` is unchanged: `shown`, `desc`,
  `mesh_bytes` and the grid were already public.
- **The proxy mesh is drawn by the feature's own G-buffer pass**, not as GPU scene instances. The
  scene has no per-instance screen-door fade, and adding one changes the G-buffer shaders every
  mesh draws with; a pass of its own fades with the impostors' exact threshold, so a proxy and its
  impostors dissolve as one. The cost is no GPU culling and no shadows for proxy meshes: CPU
  culling per view is cheap at the counts HLOD shows (one proxy per region, tens to hundreds),
  and a proxy is far from every camera that draws it.
- **Materials are constants.** The cook writes no material atlas yet (v2), so `HlodAssets::material`
  gives each submesh the base colour, roughness, metallic, occlusion and emission of its material;
  a game answers from its material assets. The default is the renderer's default material.
- **The opacity between ticks.** `sync` keeps each proxy's opacity at the last two ticks and
  `set_alpha` (the kernel's `Time::alpha`) draws the linear mix. A proxy that leaves `shown()`
  keeps one more tick at 0, so the last step of its fade-out is interpolated too, and is then
  dropped with its impostor group. A proxy that comes in starts from 0.
- **Impostors** are placed with `ImpostorPlacement::from_parts` from the cell's HLOD origin, one
  group per proxy keyed by the cell's bits. An impostor whose asset is not loaded is left out and
  asked for again each tick until all are in; the group is set again only when more arrive.
- **A mesh that does not decode** is counted (`mesh_failures`) and the proxy draws as its
  impostors alone; the runtime's hold is not affected, which is the runtime's rule (it holds
  content for a resident proxy, whatever the renderer makes of it).
- **The goldens** are a generated 2 km city (16 × 16 leaf cells, four houses and a tree with an
  impostor in each) streamed to rest around a source at its centre, with level 1 proxies kept to
  600 m and level 2 everywhere: the live cells drawn as scene instances and the rest as proxies,
  from eight cameras, 128 × 96, FLIP mean ≤ 0.01 on a software driver only. The module spec's row
  names `city_block_dense` at 20 cameras; no such scene exists in the engine (it would be a game's
  content), so the goldens are generated and fewer. Blessed with `EUC_WORLD_BLESS=1`.
- New setting `world.hlod_draw` (live), in the HLOD section beside the HLOD keys.

Still open:
- Shadows from proxy meshes. A proxy's impostors cast shadows through geometry since GEOM-22. (WPART-31, review: both cast in lighting's maps.)
- Textured proxies: the cook's baked material atlas (v2), and the night emissive mask. (WPART-42, review: atlases are drawn; the mask is WPART-43.)
- Proxies as GPU scene instances, culled on the GPU, once the scene has a per-instance dither fade.
- The 20-camera goldens on the P4 game's own dense city, which belong to the game.
- Person check (delegated, Decision Maker, 2026-11-29): carried to VER-23, reviews/done-sweep/batch31-ruling.md P1. WPART-09 (carried): look at proxies fading in a viewport now that this feature draws them.
- Person check (delegated, Decision Maker, 2026-11-29): the goldens approved into `goldens` (delegated qa-lead approval), reviews/done-sweep/batch31-ruling.md P6; the real-GPU run carried to VER-23, reviews/done-sweep/batch31-ruling.md P1. Approve the eight golden PNGs in `crates/rendering/euc_world_render/tests/goldens/`, and run `tests/hlod.rs` on real GPU hardware (the goldens hold for lavapipe only).
- Person check (delegated, Decision Maker, 2026-11-29): met, the architect sign-off below, reviews/done-sweep/batch31-ruling.md Q2. The new crate's row and three peer edges in `engine/layers.ron` (protected). No budget row names the crate yet, so `budgets-sync --write` adds no baseline for it.

Architect sign-off (delegated, Decision Maker, 2026-11-29, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `engine/layers.ron` row `"euc_world_render": 3` and `("euc_world_render", "euc_world")`, `("euc_world_render", "euc_geometry")`, `("euc_world_render", "euc_renderer")` (d00136be, #599), approved, reviews/done-sweep/retro-b31-prs.md

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 7; the eight goldens approved into `goldens` (P6); carry: the WPART-09 viewport look and `hlod.rs` on real GPU to VER-23 (P1); record `reviews/done-sweep/WPART-27.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### WPART-28 Cook a world's HLOD from `eucalyptus-cook` through the Cooker's runner

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WPART-19 | done |

**Goal.** Off the P3b → P4 gate. Filed by the WPART-19 done ruling (`reviews/done-sweep/batch14-ruling-b.md` B4). No command cooks a
world's HLOD yet: add the command that hands `Cooker::step_runner` to `HlodCooker`, report why each
proxy was rebuilt, and test `unpack` on damaged and crafted bytes.

**Tests.** A fixture world cooked twice from the command, all hits the second time; rebuild
reasons reported; damaged and crafted bytes refused by `unpack` without a panic.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (HLOD).

**Built.** As above. Provisional on: none (WPART-19 is done). Choices made here:
- **A command beside the pipeline's binary.** `euc_world_cook` depends on `euc_asset_pipeline`,
  so `eucalyptus-cook` cannot link the world cook. The new binary `eucalyptus-cook-world` (in
  `euc_world_cook`) has the `hlod` command, and `eucalyptus-cook` runs any command it does not
  have as `eucalyptus-cook-<command>` from beside itself, so `eucalyptus-cook world hlod ...`
  works from the one front door. That is a change to the pipeline's binary (a few lines, no
  library change); other modules above the pipeline can add cook commands the same way.
- **The world comes from a RON file** that lists what `HlodSource` holds, with content paths for
  meshes, materials and impostors, until a world cook writes the sources itself. The command
  opens the project's `Cooker`, cooks the content (cached) to get the meshes the build ships,
  hands `Cooker::step_runner` to `HlodCooker`, and with `--out` writes each proxy's mesh and
  descriptor named by asset id. The HLOD settings are the defaults: the `world.hlod_*` keys
  are not live yet.
- **Why a proxy was rebuilt.** `HlodCook::steps` records each step's recipe hash, its
  children's packed hashes and its output hash. The command keeps them in
  `.eucalyptus/hlod/<world>.rec` (`HlodCookRecord`, a checked binary file) and
  `rebuild_reasons` compares: `new`, `its objects or settings changed`, `child proxies
  changed: <cells>`, or `same inputs, not in the cache` (evicted, cleared, or a new step
  version or host).
- **`unpack`** is tested on a packed proxy's every prefix up to its mesh, 20,000 random
  damages, a descriptor length past the end and at `u32::MAX`, another cell's or another
  world's proxy, a mesh beside a descriptor that has none, and a header alone. It cannot tell
  a cut mesh from a short one (the mesh is the rest of the bytes); the cache's entry hash is
  what catches that.

Tests: `tests/world_command.rs` runs the binary on a generated project (two generated OBJ
boxes, eight objects): the first cook rebuilds everything as `new`, the second is all hits and
rebuilds nothing, a moved object rebuilds its proxy for its objects and those above for their
child, and a cleared cache rebuilds with the same inputs; bad world files fail with a reason.
`hlod_cache.rs` unit tests cover `unpack`, the record and `rebuild_reasons`.

Still open:
- Carried to VER-20 (batch44-ruling-b.md B5).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-b.md` B5; record `reviews/done-sweep/WPART-28.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; `tests/world_command.rs` at L16264; rebuild time carried to VER-20). Every dependency is `done`.

### WPART-29 Look-ahead spread through `det::sin`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | WPART-05 | done |

**Goal.** Off the P3b → P4 gate. Filed by the WPART-05 done ruling (`reviews/done-sweep/batch14-ruling-c.md` C10, C11). `euc_world` is
a shared crate, and the server runs the look-ahead planner, whose wanted set and due ticks decide
which gameplay cells a server requests and activates; `planner.rs`:224 takes the platform
`f64::sin` of `(turn_rate × t).min(π/2)` for an `Air` source's spread. The spread becomes
`det::sin(x as f32)` (it is stored as `f32` anyway).

**Tests.** With strict mode on, an `Air` source's spreads equal the `det::sin` formula to the bit.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (look-ahead).

**Built.** As above. Provisional on: none (WPART-05 is done). The spread is
`along × det::sin(min(turn_rate × t, π/2) as f32) × 0.5`, with the angle narrowed to `f32`
first as the WP says; the rest of the look-ahead is basic operations, which are already the
same on every platform. `tests/lookahead_strict.rs` runs in its own binary because strict mode
is process-wide: with it on, every sample of an `Air` source turning fast enough to reach the
quarter-turn cap has the spread of the formula over `det::soft::sin`, to the bit.

Still open:
- none.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-b.md` B3; record `reviews/done-sweep/WPART-29.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; `tests/lookahead_strict.rs` at L15987). Every dependency is `done`.

### WPART-31 Far HLOD cells cast shadows in lighting's maps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-27, LGT-19 | done |

**Goal.** A far HLOD cell casts a shadow in play. Its proxy mesh and its proxy impostors draw
into lighting's own shadow maps (the sun's cascades, and the spot and point maps, all culled on
the CPU), at the proxy's drawn opacity, so the shadow fades in and out with the proxy and a
released cell's shadow does not pop.

**Evidence.**
- LGT-19's Still open: "Impostor placement groups (HLOD proxies' impostors,
  `Impostors::set_group`) still cast only in the renderer's shadow views, not in lighting's maps,
  so a far HLOD cell drawn as impostors casts no shadow in play."
- WPART-27's Still open: "Shadows from proxy meshes." GEOM-22's: "Proxy meshes of world
  partition's HLOD feature (`euc_world_render`) cast no shadow yet."
- In the code: `HlodFeature::build` returns at once for `ViewKind::Shadow`, and lighting's
  `ShadowJob::record` draws GPU scene casters and the impostors of switched GPU scene instances
  only. Nothing samples the renderer's shadow views in a lit frame (LGT-19's evidence), so today
  a region drawn as its proxy has no shadow at all, and when a cell is released into its proxy
  its buildings' shadows vanish in one tick.

**The choice: a caster hook on lighting's CPU path, defined in geometry.** Lighting cannot know
about cells (it is a peer of world partition's render crate, not above it), and world partition's
render crate should not reach into lighting's passes. Geometry is already where "what a shadow
map culled on the CPU draws" lives (`CasterSwitch`, `ImpostorCasterKit`, LGT-19), and both
lighting and `euc_world_render` depend on it, so the hook adds no layer edge:
- `euc_geometry::MapCasters`: a feature's casters in the shadow maps of one view. Lighting calls
  each registered one once a view and frame with the maps' frustum planes, appends what it writes
  to one storage buffer of its own, and has it record its draws inside each map's depth pass after
  lighting's own casters, with the map's view uniforms at group 0 and the GPU scene at group 1.
- Geometry implements it for impostor placement groups (`Impostors::group_casters`), drawn with
  the impostor feature's CPU-fetch depth pipeline from the kit lighting already uses, at each
  group's opacity. `LightingFeature::with_impostors` registers it, so every group that casts in
  the renderer's shadow views casts in lighting's maps too.
- `euc_world_render` implements it for proxy meshes (`HlodFeature::casters`), with a depth-only
  variant of its own pass: the renderer's shadow raster bias, and the same screen door as its
  G-buffer pass and the impostors below opacity 1.
- One more geometry hook: `ImpostorRange::shadows` is honoured for a group with no distance
  limit too (it was read only for ranged groups), so the HLOD feature can switch its impostors'
  shadows off with `world.hlod_shadows`. Nothing in the engine sets an unlimited range without
  shadows, so no group changes.

**Read first.** WPART-27 and its Built paragraph (`euc_world_render/src/feature.rs`,
`proxies.rs`); LGT-19 (`euc_lighting/src/feature.rs`: `ShadowJob`, the shadow part of
`build_view`; `shadow.rs`); GEOM-16, GEOM-22, GEOM-23 (the CPU path's `cpu_draws` and
`IMPOSTOR_FETCH_CPU_WGSL`), GEOM-25 and GEOM-26 in the geometry build spec; WPART-09's fade and
hold.

**Change.**
- `euc_geometry`: `src/map_casters.rs` (new: `MapCasters`, `MapCasterDraws`, `CasterMaps`,
  `MapCasterPass`); `src/impostor.rs` (`Impostors::group_casters`, the kit's CPU-fetch pipeline,
  `ImpostorRange::shadows` for unlimited ranges).
- `euc_lighting/src/feature.rs`: `LightingFeature::with_casters`, the hook in `build_view` and
  `ShadowJob`, `LightingStats::shadow_feature_casters`; `with_impostors` registers the groups.
- `euc_world_render`: `src/feature.rs` (`HlodFeature::casters`, the depth-only pipelines,
  `world.hlod_shadows`), `src/proxies.rs` (the impostors' shadow switch),
  `tests/hlod_shadows.rs` (new), `tests/common/mod.rs` (the generated city and stream, moved
  out of `tests/hlod.rs` to share); `euc_lighting` as a dev-dependency.
- `world-partition.settings.ron`: `world.hlod_shadows` (new, live).
- Module specs (world partition, lighting, geometry), `progress.md`.

**API.**

```rust
// euc_geometry
pub struct CasterMaps<'a> { pub frame: u64, pub origin: WorldPos, pub eye: Vec3,
    pub perspective: bool, pub planes: &'a [[[f32; 4]; 6]] }
pub struct MapCasterPass<'a> { pub encoder: &'a mut CommandEncoder, pub map: usize,
    pub view: &'a BindGroupDesc, pub scene: BindGroup, pub data: Buffer }
pub trait MapCasterDraws: Send + Sync {
    fn casters(&self) -> u32;
    fn record(&self, pass: &mut MapCasterPass<'_>);
}
pub trait MapCasters: Send + Sync {
    fn cast(&self, maps: &CasterMaps<'_>, data: &mut Vec<u8>) -> Option<Arc<dyn MapCasterDraws>>;
}
impl Impostors { pub fn group_casters(&self) -> Arc<dyn MapCasters>; }

// euc_lighting
impl LightingFeature { pub fn with_casters(self, casters: Arc<dyn MapCasters>) -> Self; }
pub struct LightingStats { /* + */ pub shadow_feature_casters: u32 }

// euc_world_render
impl HlodFeature { pub fn casters(&self) -> Arc<dyn MapCasters>; }
pub const HLOD_SHADOWS: &str = "world.hlod_shadows";
```

**Steps.**
1. The hook in geometry. Lighting, per view with shadow maps, calls each hook's `cast` with the
   maps' frustum planes (from the scene origin), the camera and the frame; each appends its data
   (padded to its own stride) to one byte vector, which lighting uploads into one storage buffer
   per view. Each returned `MapCasterDraws` records its draws for map `k` inside map `k`'s depth
   pass, after the GPU scene's casters and the switched impostors.
2. Impostor groups. For each group drawn at all (opacity above 0) that casts (`range.shadows`),
   each placement's bounding sphere is culled against each map, and the kept ones are written as
   the CPU path's placement records (centre from the scene origin, radius, rotation, scale,
   opacity), in one run per map and impostor, drawn with the kit's CPU-fetch depth pipeline. No
   kit (`geo.imposters` or `geo.imposter_shadows` off, or no impostor feature) casts nothing,
   as in the renderer's shadow views.
3. Proxy meshes. For each proxy with an uploaded mesh and a drawn opacity above 0, its bounds
   (as the G-buffer pass culls them) are culled against each map; each submesh of a kept proxy is
   one indexed draw with the record of its place and opacity. A proxy at opacity 1 draws with a
   depth-only pipeline with no fragment stage and the renderer's shadow raster bias; below 1 with
   a fragment stage that drops the texels the impostors' screen door drops.
4. `world.hlod_shadows` (default on) off casts no proxy mesh and sets every proxy impostor
   group's range to no shadows; `world.hlod_draw` off casts nothing either, as nothing is drawn.
5. Found while building: a proxy whose tick opacity has reached 1 is drawn whole at once. The
   runtime releases the cells it stands in for at that tick, so interpolating its last step of
   fade left a one-tick gap of an eighth of its pixels and texels with no content under it.

**Tests** (`euc_world_render/tests/hlod_shadows.rs`, lavapipe; numbers, no goldens; GPU tests
return early without an adapter; the generated city and cooked proxies of `tests/hlod.rs`).
- `a_proxy_casts_the_shadow_of_the_content_it_stands_for`: a level 1 proxy of four houses in one
  sun cascade against the same houses as GPU scene instances: coverage IoU of the shadow texels.
- `proxy_impostors_cast_in_the_cascades`: a level 2 proxy's tree impostors alone (the meshes'
  setting off): texels covered with the impostors, none without the impostor feature's kit.
- `the_shadow_fades_with_the_proxy_and_a_release_does_not_pop`: a source moving away so a cell
  is released into its proxy; at every tick and at alpha 0 and ½, the cascade texels covered by
  the content and the proxy together never drop below the content's alone by more than a few
  texels, and at drawn opacity ½ the proxy's shadow covers about half its texels.
- `with_hlod_shadows_off_the_maps_are_unchanged`: the cascades and a spot map bit for bit equal
  without the HLOD feature's hook and with `world.hlod_shadows` off; the counts of
  `shadow_feature_casters` per map as a CPU twin of the frustum test.
- Unit (`euc_geometry`): group casters' runs per map, skipping faded-out and shadowless groups.
- `tests/hlod.rs`: the drawn opacity rule changes (step 5).

**Settings.** `world.hlod_shadows` (new, live). `geo.imposter_shadows` governs the impostors as
before.

**Done when.** `cargo test -p euc_world_render -p euc_geometry -p euc_lighting`;
`cargo run -p xtask -- check-deps`, `check-server`; `cargo run -p xtask -- ci`.

**Review.** No new layer edge; lighting names no world type and geometry no cell. The maps are
bit for bit unchanged with no hook and no group. A proxy's mesh and impostors fade one opacity in
the maps as on screen.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (HLOD);
[lighting-gi.md](../../modules/rendering/lighting-gi.md) (Integration points).

**Built (review).** As the Steps above. Measured on lavapipe, one 1,024-texel sun cascade over a
generated 2 × 2 leaf city (16 houses) seen from 300 m:
- A level 1 proxy's shadow against its 16 houses cast as GPU scene instances: IoU 1.000 over
  5,338 texels (the cook keeps every triangle of boxes this small).
- A level 2 proxy's four tree impostors cast 587 texels beyond the mesh's 5,338; the counts
  are 5 casters (the mesh and four placements), 1 with `geo.imposter_shadows` off, 0 with
  `world.hlod_shadows` off.
- A proxy fading in alone covers 2,676 of 5,338 texels at drawn opacity ½.
- Four content cells live around a source, which then leaves: the cells are released into the
  proxy, held while it fades in, then go. Sampled at alpha 0 and ½ of each of 42 ticks, the
  cascade never covers fewer texels than the content alone (5,338). Before step 5 the tick the
  proxy reached 1 drew it at 0.875 with no content: 4,679.
- With `world.hlod_shadows` off, the cascade and a spot map are the same bit for bit as with no
  hook and no `with_impostors`; on, the proxy casts in both.

Provisional on: WPART-27 (done), LGT-19 (done), and through them GEOM-16 to GEOM-26.
Choices made here, for a person to confirm:
- **A hook in geometry, not a layer edge.** Lighting must not know cells and world partition's
  render crate should not reach into lighting's passes; geometry already holds what a CPU-culled
  map draws (LGT-19's switch and kit), and both depend on it. `layers.ron` is unchanged. The hook
  is general: terrain's surface, which also casts only in the renderer's shadow views today, can
  cast into lighting's maps the same way.
- **Lighting owns the buffer.** Each hook appends to one byte vector per view (padding to its own
  stride), so hooks need no buffers or retire lists of their own, and lighting uploads once.
- **Every placement group casts, not only HLOD's.** `with_impostors` registers geometry's group
  casters, so whatever casts in the renderer's shadow views casts in lighting's maps. Only HLOD
  sets groups in the engine today. Groups are culled on the CPU per map whether or not the
  impostor feature pools them on the GPU (GEOM-23); at foliage volume that is LGT-19's open
  CPU-walk cost.
- **Two depth pipelines for proxy meshes**: whole proxies with no fragment stage (early depth
  kept), fading ones with the screen door, as the renderer's `shadow` and `shadow_fade`.
- **`ImpostorRange::shadows` for unlimited ranges.** It was read only for ranged groups, so a
  group could not be kept out of shadows without a distance limit (which also hides it from
  orthographic main views). No engine code set an unlimited range without shadows.
- **The drawn opacity rule** (step 5) changes WPART-27's interpolation for the last step of a
  fade in, on screen as well as in the maps; its test checks the new rule.

Still open:
- Proxy meshes still draw nothing in the renderer's own shadow views (`ViewKind::Shadow`), which
  no lit pixel samples (LGT-19); their impostors do.
- Lighting walks every placement of every group per view on the CPU; per-map GPU culling of
  pooled groups comes with virtual shadow maps (LGT-06).
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check:
- (Delegated, Decision Maker, 2026-11-29: carried to VER-23, reviews/done-sweep/batch32-ruling.md P1.) Watch a far city cell being released into its proxy in a viewport with sun shadows on real
  GPU hardware, with TAA and shadow filtering (the screen door is in shadow texels).
- (Delegated, Decision Maker, 2026-11-29: carried to VER-23, reviews/done-sweep/batch32-ruling.md P1.) A run of `tests/hlod_shadows.rs` on real GPU hardware; no golden is added.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 6; carry: the viewport look and `hlod_shadows.rs` on real GPU to VER-23 (P1); record `reviews/done-sweep/WPART-31.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### WPART-32 The HLOD runtime's walk below every proxy cell

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WPART-09 | done |

**Goal.** Filed by VER-28 from its profile of the full-length streaming cases. World partition's
update costs 2.4 to 3.4 ms a tick on a 4-core container (`gate.streaming_full`'s log), and about
2.3 ms of that is fixed per tick: it hardly changes with cells activated or examined. callgrind
over `teleports_are_ready_within_the_fade` (release) puts 88% of `WorldPartition::update` in
`HlodRuntime::update` and 39% in `live_below`, which for each proxy cell walks every descendant
at every level below it (`WorldManifest::descendants`, `find`, `CellId::morton_key`) every tick;
the planner is 6.5%. Keep what `live_below` and `count_below` answer up to date as cells change
state, or bound the walk, so a tick's HLOD cost follows the cells that changed and not the
proxies in view, as module rule 6 asks of the planner.

**Tests.** The streaming cases' timelines (`timeline_hash`) and reports are unchanged; a test
counts the manifest lookups of a tick with no state change and finds none below the proxies;
`gate.streaming_full`'s log shows the update's mean per tick before and after.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (HLOD).

**Built.** `HlodRuntime` keeps what it used to walk for, and changes it only where cells
change:

1. **Live counts kept, not walked.** The runtime follows the streamer's active cells
   (`CellStreamer::active_cells`, crate-private), each with whether it has content (read from
   the manifest once, when it becomes active) and whether it is still wanted. When a content
   cell becomes live (active and wanted) or stops being, it is counted in or out of every column
   above it (`live_below`, keyed by the column's cell in slab 0, as
   `WorldManifest::descendants` takes every slab). "Everything below this proxy is live" is the
   kept count equal to the proxy's content count: one map lookup instead of a walk of every
   descendant at every level.
2. **What is below a proxy counted once.** The proxy's content count, and each child's own
   content and content count, are counted from the manifest the first time the proxy is
   considered for showing, and kept while the proxy is tracked. `children_take_over` reads them
   instead of a `find` and a walk per child per tick.
3. **Only cells new to the range are looked up.** In `find_in_range`, a cell the runtime already
   tracks has a proxy, and a cell that was in range last tick without one still has none (a set
   rebuilt each tick, so it holds only cells in range). The check no longer builds the payload
   list.
4. **`find_held` reads the kept content flags** instead of a `find` per released cell per tick.

`HlodRuntime::below_lookups` counts the manifest records read for 1 and 2;
`HlodRuntime::check_live_counts` (hidden, for tests) compares the kept counts with the old walk
below every tracked proxy and its children.

Measured (release, the same 4-core container, valgrind 3.22):

| | main (b14cfb1) | this WP |
|---|---|---|
| `bench_partition_update`, instructions a tick (callgrind, 368 ticks) | 14,897,691 | 5,924,640 |
| drive_300, update mean / p99 a tick | 1.748 / 3.387 ms | 0.841 / 1.108 ms |
| fly_500 | 2.366 / 4.016 ms | 1.454 / 2.043 ms |
| teleport_random | 1.674 / 3.721 ms | 0.870 / 2.363 ms |
| circuit | 2.131 / 4.256 ms | 1.068 / 2.992 ms |

The times are `gate.streaming_full`'s log, one run each, so they move a few percent between
runs. Under callgrind `HlodRuntime::update` falls from 88% of the update to about 74% of a
count 60% smaller; what is left of it is its passes over the proxies in range and the cells in
each level's radius (map lookups, no manifest reads), and most of the remaining `find` calls are
the planner's.

Bit-identical: the four full-length cases give the same `timeline_hash` as main
(6668617126824155933, 9437649181623761704, 8507571902093104437, 11919864629326669005), and a new
`StreamReport::proxies_hash`, the proxies drawn on every tick with their opacity bits, is the
same on main and here (16786666646882899065, 14140879116764592607, 11316884297359621474,
7857620325044187874; main measured with this WP's change to the bots crate alone). Every HLOD test
in `euc_world` now calls `check_live_counts` on every tick, and
`a_tick_with_no_state_change_reads_nothing_below_the_proxies` finds no manifest read in 20
ticks with nothing changing, nor once a moved source's new cells have settled. The
`euc_world_render` HLOD tests pass unchanged.

The bench: `euc_verify_bots`'s `bench_partition_update` (ignored; `cargo run -p xtask -- instr
--bench euc_verify_bots:streaming:bench_partition_update`) runs the short teleport case and counts
only the route's partition updates, through `run_case_metered`, which runs each counted tick's
update through a `StreamMeter`. It holds `bench::exclusive()`. It is not added to `instr`'s
`COVERED` list, which is a ruling's, and no budget row is added.

Provisional on: VER-28 (done) and VER-16 (done); WPART-09 and VER-06 are done.
Choices made here, for a person to confirm:
- **Diff the active cells each tick, not hooks in the state machine.** The runtime compares the
  streamer's active cells with last tick's, one pass over the active cells (which `find_held`
  already made), rather than having every state transition and `set_wanted` report to it.
  It stays correct whatever path changes a cell, and needs no change to the state machine.
- **Counts per column, slabs together**, matching what the walk counted (`descendants` takes
  every slab under a cell's footprint), not per slab-aware ancestor.
- **The kept data assumes one manifest**, as the content count WPART-09 kept already did: the
  runtime is built per world.
- **A per-tick hash of drawn proxies in `StreamReport`** (`proxies_hash`), so that any later
  change to HLOD selection can be checked against the streaming cases the same way.

Still open:
- The remaining per-tick HLOD cost is proportional to the proxies in range and the cells within
  each level's radius (`select`'s sort and ancestor checks, `near` rebuilt each tick, fades
  stepped for every proxy). Keeping `near` and the selection incremental too would make an
  idle tick nearly free; not needed for the target here.
- `WorldManifest::find` computes a Morton key for every probe of its binary search; it is now
  mostly the planner's cost (VER-28 put the planner at 6.5%, now about 17% of a smaller count).
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check:
- The before and after columns of the next `gate.streaming_full` run on the nightly host.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-b.md` B11; record `reviews/done-sweep/WPART-32.md`. Carried to VER-20: the before and after columns of the next `gate.streaming_full` run on the nightly host.

### WPART-33 At Critical, keep the holds whose proxy is not resident

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | WPART-30 | done |

**Goal.** Filed by the WPART-30 done ruling (`reviews/done-sweep/batch32-ruling.md` F3; `reviews/done-sweep/retro-b32-prs.md` WPART-30
W1), a correctness gap. WPART-30's Critical rule drops every HLOD hold, including `find_held`'s
hold for a proxy still loading (`hlod_runtime.rs`:839, `nearest_loading == Some(true)`), so a
visible cell can unload with no resident representative, against module invariant 2. Drop only
fade holds at Critical; keep loading-proxy holds (memory's table: Critical drops non-visible
cells).

**Tests.** At Critical, a visible cell whose proxy is loading stays loaded until the proxy is
resident; a fade hold is still dropped; `holds_dropped_on_pressure` is updated to the two cases.

**Built.**
- `HlodRuntime::find_held` records, beside `held`, the cells held because the nearest proxy that could stand in for them is still loading (`held_loading`, read through `holds_for_load`).
- `WorldPartition::update_with_sources`: at Critical a hold is dropped only when it is not `holds_for_load`, so only fade holds go; `holds_dropped_on_pressure` counts those.
- Tests (`euc_world/tests/pressure.rs`): `critical_lets_a_cell_held_for_its_proxy_go_and_hard_does_not` is split into the two cases. `hard_keeps_a_cell_held_for_its_proxy` keeps its Hard half. `critical_keeps_a_cell_whose_proxy_is_loading_and_drops_a_fade_hold`: at Critical with the proxy stalled, the leaves stay active for 40 ticks with no hold dropped; once the proxy's reads come back, no leaf leaves Active before the proxy is resident, then every leaf unloads and at least 4 fade holds are counted dropped. It fails on main before the change (the leaves unload while the proxy loads).
- Docs: the module spec's eviction-on-pressure paragraph and a WPART-33 entry in Implementation status; `progress.md`.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (invariant 2), WPART-30.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row WPART-33; retro read in the ruling (#847 has no review on record); record `reviews/done-sweep/WPART-33.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### WPART-34 Cell arenas read the web cap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | WPART-22, MEM-20 | done |

**Goal.** Filed by the MEM-19 done ruling (`reviews/done-sweep/batch38-ruling-a.md`). On wasm32 a
cell arena reserves at most 16 MB (`WEB_CELL_ARENA_RESERVE`), and a cell takes all of it at its
first allocation. MEM-20 made the cap a setting, `mem.web_cell_arena_reserve_mb` (default 16,
not `live`), but `cell_arena_reserve` still applies the constant. World partition's cell arenas
(WPART-22) read it beside `mem.cell_arena_reserve_mb` in a web build and mark it `live`.

**Tests.** Under `--cfg euc_web_memory` (or wasm32), a world's cell arena reserves the setting's
value, and a cell that needs more fails its allocation with `OutOfMemory`; `check-settings`.

**Done when.** `cargo test -p euc_world`, the `euc_memory` web-backend run of
`xtask miri`, and `cargo run -p xtask -- ci`.

- Carried to VER-20 (batch56-ruling B3): the person check from MEM-19, whether 16 MB suits the
  P4w 3D slice's cells, measured on a page with VER-33's slice.

**Built.**
- `CellArenaConfig` gains `web_reserve_bytes`, which defaults to `WEB_CELL_ARENA_RESERVE` (16 MB).
- `euc_memory::cell_arena_reserve(&config)` caps `reserve_bytes` at that value when `WEB_CELL_ARENAS` is set, that is on wasm32 or with `--cfg euc_web_memory`. The constant is no longer applied directly.
- `PartitionSettings::from_settings` reads `mem.web_cell_arena_reserve_mb` (1 to 1024 MB), which is now `live`. `euc_world` re-exports `WEB_CELL_ARENA_RESERVE_SETTING`.
- Test `a_web_cell_arena_reserves_the_web_cap` (`euc_world` `tests/cell_arenas.rs`), which checks both builds:
  - Under `--cfg euc_web_memory`, a cell arena reserves the cap, and a cell that needs more fails its allocation.
  - Natively, the arena reserves the full amount.
- `memorys_settings_reach_the_partitions_arenas` covers the setting.
- The person check carried from MEM-19 (whether 16 MB suits the slice's cells) is carried to VER-20.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/batch56-ruling.md` B3: MARK WITH CARRY (VER-20, the 16 MB check against the slice's cells) and FILING (WPART-38, the web backend's run of `cell_arenas` gated); the protected `euc_memory` change approved as architect in `reviews/p4w-pr991-review.md`; built in #991 (`abbbbfe24`), merged tree = #991's head (`e1953222`), on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check", with Miri's `euc_web_memory` run) and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, with the wasm tests, "ci ok"), both holding #991 and accepted for batch 56 by `reviews/done-sweep/batch55-ruling.md` ("The same log releases batch 56's holds"). Every dependency is `done`.

### WPART-35 The world cook writes `static_meshes` payloads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-31, WPART-28 | done |

**Goal.** Filed by the REND-31 done ruling (`reviews/done-sweep/batch41-ruling-b.md` R2, F2).
REND-31 defined the `static_meshes` payload (`MSTM` version 1) and its client path, and LGT-22
bakes from it, but nothing writes it: tests cook payloads by hand. After this WP the world cook
(`eucalyptus-cook world`, WPART-28) writes each cell's and data layer's `static_meshes` payload
from the static mesh objects the world lists, the same objects `HlodSource` reads, each in the
cell whose loose bounds hold its pivot, and adds it to the manifest. On the client,
`StaticMeshesKind::on_loaded` refuses a payload whose header cell is not the cell it is loaded
for (today it keeps the loading cell and ignores the header), so a cook or packaging mistake
fails the cell instead of drawing meshes in another cell's frame.

**Read first.** REND-31's and WPART-28's Built paragraphs; `euc_world/src/static_mesh.rs`;
`euc_world_cook` (the world file, `HlodCooker`); `euc_world_render/src/statics.rs`
(`on_loaded`); module spec: payload kinds, HLOD.

**Tests.** The world command on a generated project writes one payload per cell and layer with
meshes, byte-identical on a second cook; every mesh's pivot lies in its cell's loose bounds;
`euc_world_render` `tests/statics.rs` streams the cooked world; a payload with another cell's
header fails its cell with `PayloadDecode`.

**Done when.** `cargo test -p euc_world -p euc_world_cook -p euc_world_render`;
`cargo run -p xtask -- ci`.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (payload kinds).

**Built.** `euc_world_cook::statics` (new): `StaticMeshObject`, `build_static_meshes`,
`StaticMeshBuild` (`payloads`, `payload`, `add_to_manifest`), `StaticMeshPayload`,
`StaticMeshError` and `static_meshes_asset_id` (sub-assets of the world:
`static_meshes/<cell>` and `static_meshes/<cell>/layer/<id>`). One payload per cell and layer
with meshes, meshes by guid, payloads in manifest order, so the bytes do not depend on input
order. An object whose pivot is outside its cell's loose bounds, a cell outside the grid, a guid
listed twice, or a mesh no payload may hold is an error naming the object, never moved to
another cell. The manifest lists each payload in its layer, and base payloads' meshes and
materials as the cell's dependencies (a layer's are not, as the cell would hold them while the
layer is off). The world command (`eucalyptus-cook world hlod`) reads two new optional fields:
the world's `layers` (`id`, `kind`, `priority`, `replicated`) and each object's `layer` and
`flags` (the renderer's instance flags, 0 when left out); an object names a declared layer or
the command fails. Every object is a static mesh drawn with its first material; only base
objects feed the HLOD, since a proxy would draw a layer's objects while the layer is off. With
`--out` the command writes each payload as `<asset>.static_meshes` and the world manifest
(proxies and static meshes) as `<world>.manifest`, and its summary line ends with the payload
and mesh counts. On the client, `StaticMeshesKind::on_loaded` refuses a payload whose header
names another cell with `PayloadDecode` ("its header names cell …, not this cell").

Tests: `euc_world_cook` `statics` unit tests (one payload per cell and layer whatever the
order; the loose-bounds edge at 191 m and 193 m; a duplicate guid; a zero scale named by its
guid); `tests/world_command.rs` `the_world_command_writes_static_mesh_payloads` (ten payloads for
eight base cells and a layer in two, every pivot in its cell's loose bounds, each listed in the
manifest at its size, byte-identical output on a second cook) and
`a_static_mesh_outside_its_cell_or_layer_fails_the_command`; `euc_world_render`
`tests/statics.rs` now cooks every rig's world through `build_static_meshes` and
`add_to_manifest`, and `a_payload_with_another_cells_header_fails_its_cell` (run on lavapipe).

Still open:
- The world still comes from the RON world file; a world cook that reads levels writes the same
  objects through `build_static_meshes` when it exists.
- A static mesh draws with one material, the object's first: `MSTM` v1 holds one per mesh.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-e-ruling.md` row 8: MARK; built in #959 (`8a11a91f0`); retro read in the ruling; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### WPART-36 Data-layer overrides add and remove components; saves record removed components

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ECS-28 | done |

**Goal.** Filed by the ECS-28 done ruling (`reviews/done-sweep/batch42-ruling-b.md` ECS-28; the
ruling named WPART-34, taken by then, so this is the next free id). ECS-28 built
`World::remove_value` for WPART-10 and WPART-13, which are done, and nothing uses it yet. After
this WP:
- a data layer's override can add a component the owner lacks and take it away again when the
  layer unloads, through `World::set_value` and `World::remove_value`, lifting WPART-10's Still
  open limit;
- a component the game removed from a persisted entity is recorded in the save and removed
  again on load, lifting WPART-13's.

**Done when.** `cargo test -p euc_world` with a test for each, and `cargo run -p xtask -- ci`.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (data layers, saves).

**Built.**
- **Overrides add and remove.** The owner of a shared entity keeps an `absent` list: paths it
  is known not to have. An override with such a component adds it, and `Overridden::apply`
  removes it with `World::remove_value` when no source has it any more. When a source arrives
  below the owner, the old owner becomes an override with every reflected component the
  entity held that no source above had added (its guid excepted; a component gameplay gave
  the entity counts as the owner's), and the new owner lacks whatever the sources above have
  and it does not, so the result is what a fresh load with those layers gives; a layer owner
  that leaves hands over the same way. `ActivationCounters::override_components_skipped` is
  now `override_components_added`.
- **Saves record removed components.** `CellDelta::removed_components` (guid to component
  paths) holds components activation wrote that the game took away. Capture finds them as a
  baseline path with no component; spawning removes them again after the patches, and a layer
  writing the path back removes it again too. A component a layer added and took away again
  leaves the baseline (`rewritten`), so it is not recorded; a removal of one while the layer
  was on is kept for when the layer comes back. `problem()` refuses a removal on an entity
  that is removed or added, on a path it also patches, an empty list or path, and guid 0.
  `CELL_DELTA_VERSION` is 2, with `cell_delta_migrations`' first step (1 to 2, an empty
  list); the REFL-14 golden, a version 1 delta, still reads back. New counters:
  `component_removals_recorded`, `component_removals_applied`.

Tests: `tests/layers.rs` `an_override_adds_a_component_the_entity_lacks_and_takes_it_away`
(replaces `an_override_does_not_add_a_component_the_entity_lacks`, whose rule this WP lifts),
`a_new_owner_below_gets_the_old_owners_extra_components_on_top`, and the soak
`random_layer_switches_end_where_a_fresh_load_does` now has unlabelled base and WINTER
entities, so its 60 seeds add and take away labels (467 adds) and still end where a fresh load
does; `tests/persistence.rs` `removed_components_read_back_and_bad_ones_are_refused`,
`a_removed_component_stays_removed_after_reload_and_in_a_save` and
`a_component_a_layer_added_and_took_away_is_not_a_removal`; the delta fuzz seed holds a
removal.

Review (`reviews/p4-batch957-965-architect.md` §3, the Decision Maker as architect,
delegated, 2026-12-09): the migration is sound, and forward refusal is the engine's policy for
versioned saves. C2, its test, is met: `tests/goldens/cell_delta_v1.hex` holds `sample_delta`
as main wrote it at version 1 (main 64c7ba2b), and
`a_version_1_delta_reads_through_the_migration` decodes it to the same delta with no removed
components and re-encodes it at version 2;
`a_version_1_delta_that_already_removes_components_is_refused` patches a version 2 delta's
header to 1 and the step refuses it; euc_gameplay's
`a_version_1_save_loads_and_the_next_save_writes_version_2` loads the REFL-14 golden save,
whose deltas are version 1, through `load_partition_cells` and saves version 2 with the same
deltas. A delta from a newer build was still `SaveError::Corrupt` to a game until WPART-37 (done) made it `SaveError::TooNew`.

Still open:
- Person check, met: the delta layout change (version 2, `removed_components`, the 1-to-2 step).
  A save a build with this change writes holds version 2 deltas, which an older build refuses
  as from a newer build. Approved in the review above.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-e-ruling.md` row 9: MARK; built in #959 (`8a11a91f0`); reviewed in `reviews/p4-batch957-965-architect.md` §3 (C2 met); on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### WPART-37 A save from a newer build is not a corrupt save

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WPART-36 | done |

**Goal.** Filed by `reviews/p4-batch957-965-architect.md` (F4, WPART-36's review). A cell
delta from a newer build (a version past `CELL_DELTA_VERSION`) surfaces as
`SaveError::Corrupt`, which a game shows as a corrupt save and may offer to delete. Add a
distinct error, for example `SaveError::TooNew { found, supported }`, carried from the delta
decode through `load_partition_cells`, so a game can say the save was made by a newer version.
It matters most after a live rollback, now that the format has started to move.

**Tests.** A save holding a delta at `CELL_DELTA_VERSION + 1` loads as `TooNew` naming both
versions, and a damaged save is still `Corrupt`.

**Built.** `WorldError::DeltaTooNew { found, supported }`: `CellDelta::decode` maps reflection's
`FutureVersion` to it instead of `BadDelta`. `load_partition_cells` carries it as
`SaveError::TooNew { cell, found, supported }` ("saved cell … is from a newer version"); every
other decode failure is still `SaveError::Corrupt`. Tests: `a_delta_from_a_newer_build_is_refused`
(now `DeltaTooNew` naming both versions) and the fuzz in `a_damaged_delta_never_panics_the_reader`,
which accepts `DeltaTooNew` where a changed byte lands on the version (`euc_world`), and
`a_cell_delta_from_a_newer_build_is_too_new_not_corrupt` beside `a_damaged_cell_delta_is_refused`,
still `Corrupt` (`euc_gameplay`).

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (persistence).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep5-ruling.md` row 6: MARK; built in #1066 (`178b609e0`); no review on record: retro read in the ruling; `a_delta_from_a_newer_build_is_refused`, `a_damaged_delta_never_panics_the_reader`, `a_cell_delta_from_a_newer_build_is_too_new_not_corrupt` and `a_damaged_cell_delta_is_refused` pass; on main `178b609e0`'s full ci (`ci-logs/dm/main-178b609e-full-ci.log`: `xtask ci` with `EUC_REQUIRE_GPU=1` on llvmpipe and the Khronos validation layer on, killed by the container's 2-hour limit during the determinism step and resumed once by `xtask ci --resume` at the same HEAD and tree with clean porcelain; every one of the 58 steps passed, the browser steps in Chrome, Miri skipped as not installed, which `xtask miri` allows when no `MIRI_PATHS` file changed; "ci ok", exit 0); main has since moved only by #1062 and #1068, which the ruling's base section covers, and the marking's gate ran the docs readers. Every dependency is `done`.

### WPART-38 Cell arenas tested under the web backend in a gate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | WPART-34 | done |

**Goal.** Filed by `reviews/batch56-ruling.md` B3 (WPART-34). Only `euc_memory`'s whole-block
tests run under `--cfg euc_web_memory` in a gate (`xtask miri`), and MEM-19's web cell test in
node (`xtask wasm-test`). `euc_world`'s `tests/cell_arenas.rs`, where
`a_web_cell_arena_reserves_the_web_cap` checks the web cap, runs under that cfg only by hand,
and there `a_cells_arena_opens_as_it_activates_and_is_released_when_it_unloads` fails: it
asserts a reserve of `64 << 20` (L196), which a browser build caps.

**Scope.** Test code and the gate: the older test asserts `cell_arena_reserve(&config)` in place
of `64 << 20`, so the file passes natively and under the cfg; `RUSTFLAGS="--cfg euc_web_memory"
cargo test -p euc_world --test cell_arenas` runs in the pre-merge pipeline, as a step of
`xtask miri`'s web run or its own (`ci/pre-merge.ron` is protected: qa-lead, in a commit of its
own), with a target directory of its own so the flag does not rebuild the workspace's.

**Done when.** That command passes and runs in `cargo run -p xtask -- ci`; restoring the
hard-coded reserve fails it; `cargo test -p euc_world` passes.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (cell arenas);
[memory.md](../../modules/core/memory.md) (browser ranges).

**Built.** `a_cells_arena_opens_as_it_activates_and_is_released_when_it_unloads` asserts `euc_memory::cell_arena_reserve(&CellArenaConfig::default())` instead of `64 << 20`, so the file passes natively and under `--cfg euc_web_memory`. `cargo run -p xtask -- web-memory-test` runs `cargo test -p euc_world --test cell_arenas` with `RUSTFLAGS="--cfg euc_web_memory"` in `<target>/web-memory`, so the flag does not rebuild the workspace's target, and the pre-merge pipeline runs it as "test cell arenas web memory", in a commit of its own (`ci/pre-merge.ron` is a qa-lead path: the review records the sign-off). Checked: it passes (6 tests); with the hard-coded reserve restored it fails; `cargo test -p euc_world` passes.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep4-ruling.md` row 4: MARK; built in #1057 (`58b090058`), reviewed in `reviews/p4w-pr1057-review.md` (APPROVE WITH CONDITIONS; its conditions met: C1 by the segmented gate below, C2 by the browser net smoke there and `ci-logs/p4w/batchA-web-net-gateway-adeab88.log`, `refused_datagram_size=0`); the pre-merge step "test cell arenas web memory" passes in the base (6 tests, "web-memory-test ok"), and `cargo test -p euc_world` in its test step; the restored hard-coded reserve fails it (`ci-logs/p4w/batchA-gate-b999c0f34.log`); qa-lead's sign-off of the `ci/pre-merge.ron` step is in the review; on the green base ci at #1057's head `adeab886b`, segmented (`reviews/done-sweep/sweep4-ruling.md`, "The base"): `ci-logs/p4w/batchA-affected-adeab88.log` (`xtask ci --affected --base origin/main` with `EUC_REQUIRE_GPU=1`; a change outside the crates, so every crate tested; every step from lockfile through the build plan check passed, the test step with the Khronos validation layer on; Miri skipped as not installed, which `xtask miri` allows when the change touches none of its paths; it stopped at the provenance check, which needs the full history, in a shallow clone), then `ci-logs/p4w/batchA-tail-adeab88.log` (provenance check through wasm tests at the same HEAD, each step's own ok line; browser smoke and browser net smoke in Chrome, 37 wasm tests) and `ci-logs/p4w/batchA-deny-adeab88.log` (cargo deny: advisories, bans, licences and sources ok); main `58b090058`'s tree differs from `adeab886b`'s only by #1058's docs, whose readers the marking's gate ran. Every dependency is `done`.

### WPART-39 The `interior_hop` gate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-15, VER-06 | review |

**Goal.** Filed by `reviews/wpart15-ruling.md` (D9). A streaming case walks a source through at
least 50 doors of a generated city and fails on any interior pop-in, interior hole, spawn spike or
leak. It is the gate for WPART-15 and the module's v2 "50 doors".

**Read first.** `reviews/wpart15-ruling.md` (D6, D9); WPART-15's `Built`; module spec "Interiors
and portals" and Testing; `euc_verify_bots/src/streaming.rs` and `tests/streaming.rs` (VER-06).

**Change.** `euc_verify_bots/src/streaming.rs`, `tests/streaming.rs`. Docs: Implementation status
here and in verification's spec, `progress.md`.

**API.** `StreamWorld` gains `interiors: u32` and `interior_entities: u32` (`#[serde(default)]`,
0 keeps today's cases byte-identical); `StreamWorld::interior_city()`: 2 km of the current city
(`half_cells: 8`), 64 buildings with a street door, every second one a back room behind an inner
door (96 interiors), each room one instance of one cooked level of 600 entities, one in four
street doors starting open and one in eight an Opening. `StreamRoute::InteriorHop { doors: u32,
speed_mps: f64, open_within_m: f64 }`: walk the street, open each closed door at `open_within_m`
(2 m), enter, cross to the back room if any, leave, close the door 2 m past it. `StreamCase`
gains `interior_radii_m: Option<(f32, f32)>`. `StreamReport` gains `doors_passed`,
`interior_pop_in_events`, `interior_pop_in_ticks`, `interior_hole_ticks`, `interiors_leaked`;
`StreamLimits` gains `max_interior_pop_ins_per_10_min`, `max_interior_hole_ticks` (D6 values).
`pub fn interior_hop() -> StreamCase` (64 doors at 5 m/s), added to `cases()`.

Also, if `manifest.rs` is touched: the MWMF v2 reader accepts -0.0, where the format promises one
encoding; refuse it (`reviews/done-sweep/sweep11-ruling.md`, WPART-15).

**Steps.**
1. The street: buildings from `interiors`, in one place for the manifest and the walk.
2. The walk: doors opened before the tick's update, so the tick a door opens is counted.
3. The report, the limits and the drain; interior state changes in the timeline hash.
4. The case and its tests.

**Tests.** `interior_hop_meets_the_target` (16 doors, debug); the ignored
`the_full_length_cases_meet_the_target` adds `interior_hop()` and asserts `doors_passed >= 50`, so
`gate.streaming_full` runs it nightly with no protected file changed;
`the_gates_fail_when_streaming_is_made_worse` adds a slow disk with radii cut to (3, 2) m,
failing on interior pop-ins by name; the round-trip and run-twice tests cover the new case.

**Settings.** None: the case runs on the engine's defaults (40 m and 15 m).

**Done when.** `cargo test -p euc_verify_bots`; `cargo run -p xtask -- ci`.

**Review.** Limits are D6's spec rows, not a run's numbers. Person check, carried to VER-20 at
done: the `euc.world.activate` span ≤ 1.0 ms (hard) through the full `interior_hop` on the
reference machine.

**Built (review).** As the text. Provisional on: WPART-15 (done); VER-06 is done. Choices made here:

- *The street.* It runs along the middle of the row of cells north of the origin, centred on it:
  buildings 32 m apart on both sides, 8 to a cell, front rooms 20 × 12 m and back rooms
  20 × 8 m, so no room crosses a cell's edge. The 96 rooms are 64 street doorways (16 doors that
  start open, 40 that start closed, 8 openings) and 32 inner doors, all closed. An `interiors`
  the city's street cannot hold is an error.
- *What counts.* `InteriorHop::doors` is street doorways visited, so 64 is every building.
  `doors_passed` counts only doors, not openings, each once on the way in: 56 street doors and 32
  inner ones, 88, so the assertion of 50 does not lean on openings or on walking back out.
- *Doors.* The door ahead opens within `open_within_m` of its centre, before the tick's update.
  A door closes once the walker is 2 m past it on the way out, one that started open too; it
  stays open while the walker is inside.
- *Hash.* `timeline_hash` also covers interior state changes, so the run-twice test sees them. A
  world without interiors has none: its reports are the same to the bit (the eight reports the
  VER-06 tests print were compared before and after), and its case is written to RON without the
  new fields.
- *Drain.* The world drains until no cell and no interior is left; what stays is
  `interiors_leaked`, a broken limit of its own.
- *Radii.* `interior_radii_m` is (stream, activate), refused when activate is above stream. The
  made-worse case's (3, 2) m is below the settings' minimums on purpose.

**Measured.** The full-length test once, in release on a 4-core cloud container (Xeon @
2.10 GHz), 97 s in all: every case meets the target. `interior_hop`: 38,977 ticks (10.8 minutes),
88 doors, no interior or cell pop-in, no hole, at most 1,202 entities spawned in a tick against
the slice of 2,000, nothing leaked, the partition's update 0.44 ms a tick (p99 0.67 ms, not
judged).

Still open:
- Person check, carried to VER-20 at done: the `euc.world.activate` span ≤ 1.0 ms (hard) through
  the full `interior_hop` on the reference machine.
- Noticed, outside this WP (WPART-15's planner): every interior counts as a missed deadline (0
  met, 248 missed in the full run). An active want is due on the tick it is first wanted, and a
  staged interior takes a tick to start activating, so it cannot be met. No limit reads interior
  deadlines, and no interior was late to be seen. Filed as WPART-47.
- `xtask ci` was not run for this WP.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) ("Interiors and portals",
Testing); `reviews/wpart15-ruling.md`.

### WPART-40 Portal frusta

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-15, WPART-09 | review |

**Goal.** Filed by `reviews/wpart15-ruling.md`. A source's view through open portals makes live
what it sees, and while a source is inside, the exterior cells its portals do not show drop to
their HLOD proxies, keeping invariant 2. They are back before the source is out.

**Read first.** `reviews/wpart15-ruling.md` (D5, D6, Follow-ups); module spec "Interiors and
portals"; WPART-15's and WPART-48's `Built`; `euc_world`'s `portal.rs`, `planner.rs`,
`hlod_runtime.rs` (`select`, `holds`) and `partition.rs` (`observe`).

**Change.** `euc_world`: `src/view.rs` (new: the geometry), `src/indoors.rs` (new: what an indoor
source needs), `src/portal.rs`, `src/planner.rs`, `src/partition.rs`, `src/hlod_runtime.rs`,
`src/settings.rs`, `src/spatial.rs`, `src/lib.rs`, `tests/portal_views.rs` (new),
`tests/interiors.rs`; `euc_verify_bots/src/streaming.rs` (the new field's default). Docs: the
setting, Implementation status, `progress.md`.

**API.** `InteriorConfig::view_margin_m: f64` (4) and `PORTAL_VIEW_MARGIN_SETTING`;
`PlanStats::out_of_sight: u32`; `StreamingPlanner::is_out_of_sight(CellId) -> bool`.
`StreamingPlanner::plan` keeps its signature and leaves no cell out; the partition's own plan
tells the planner which proxies are resident.

**Steps.**
1. *Sight.* From a source, follow every line of portals: each portal's rectangle, clipped by what
   the ones before it show, gives the volume behind it. The view may start anywhere within the
   margin of the source, and errs outwards. At most 8 portals in a line and 128 looked at; past
   that everything counts as seen.
2. *Interiors.* One between the activate and stream radii goes live when a source sees into it
   through open portals, not for an open path alone. Within the activate radius plus the view
   margin an open path is enough, so a room round a corner is live before the source is near.
   Once live it stays while the path is open, as before.
3. *Exterior.* For an indoor source: within the stream radius of a way out by path, or within what
   the source is predicted to go in its look-ahead, everything is wanted, as outside. Past that, to the keep margin, nothing new is asked for. Further in, a cell
   is wanted when it is in sight through unsealed portals, open or closed; one in sight from twice
   the margin is kept; the rest goes to its proxy.
4. *Proxies.* A cell goes only with everything below its nearest resident proxy, and never what is
   under the source or beside a wanted interior's host. The HLOD runtime holds it until the proxy
   has faded in, as it does any released cell.
5. *Counts.* A cell left to its proxy is no pop-in and has no deadline. One asked for on the way
   out is needed when the source could be out or could see it, and is a pop-in from then.

**Tests.** `src/view.rs`: a door, a second door out of line, a hatch, and 20,000 random lines
through one and two portals that must never be left out. `src/portal.rs`:
`a_look_goes_through_open_doors_in_line_as_far_as_its_limit`,
`a_look_out_goes_through_closed_doors_and_never_a_sealed_one`,
`a_look_with_too_many_doors_takes_everything_as_seen`. `tests/interiors.rs`:
`an_open_path_out_of_sight_stays_staged_until_it_is_seen`,
`an_open_room_round_a_corner_is_live_before_the_source_is_near`. `tests/portal_views.rs`, a 180 m
hall in a 2 km city, checking invariant 2 on every tick:
`deep_inside_what_the_gate_does_not_show_drops_to_its_proxies`,
`walking_out_finds_the_exterior_back_in_time` (and a slow disk does not),
`a_fast_way_out_finds_the_exterior_back_in_time` (300 km/h at the gate, a 0.6 s disk),
`a_fast_source_drops_nothing_unless_there_is_no_way_out`,
`a_sealed_gate_shows_nothing_and_a_closed_one_what_it_would`,
`nothing_drops_without_a_proxy_to_stand_for_it`,
`a_source_outside_keeps_what_one_inside_would_drop`, `pacing_inside_moves_no_cell_in_or_out`,
`the_same_visit_gives_the_same_timeline`.

**Settings.** `world.portal_view_margin_m` (Int 0 to 20, default 4, m, Game, phase 5, live).

**Done when.** `cargo test -p euc_world -p euc_world_cook -p euc_verify_bots`;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** No hash container in the look. WPART-15's tests unchanged. A world without interiors
or without proxies plans as before.

**Built (review).** As the text. Provisional on: WPART-48 (review); WPART-15 is done; WPART-09 is done.
Choices made here:

- *Only deep inside.* Nothing drops within 40 m of a way out by path, nor within what the source
  could go in its look-ahead (`reviews/p5/batch4-ruling.md` point 4: at 300 km/h, 40 m is half a
  second), so a shop's visitor keeps the
  whole street and only large interiors free memory. Dropping it sooner would bring 384 m of cells
  back in the time a player takes to reach the door.
- *Closed doors show the exterior.* A door may open on any tick, so what is behind it is kept.
  Interiors behind a closed door still wait for it, as WPART-15 rules.
- *No direction.* A source has a place and no view direction, so it sees through every portal at
  once.
- *Servers keep everything.* A server has no proxies, so nothing drops there: it simulates what is
  outside a player's walls.
- *Whole proxy regions.* A proxy is drawn over its whole region, so dropping one cell of four would
  draw it over the live three. This keeps more than the frustum alone would.
- *Windows.* A window shows the exterior in full only if the world lists it as a portal (an
  opening); otherwise it shows proxies from deep inside.

**Measured.** The full-length streaming test, release, 4-core cloud container: every case meets the
target. `interior_hop`: 88 doors, no pop-in, 348 of 348 deadlines, 0.38 ms a tick (0.42 before; its
rooms are at most 20 m deep, so nothing drops there). In the test hall 150 m in, over a third of
the content cells in range are left to proxies.

Still open:
- No streaming case in `euc_verify_bots` walks a deep interior; the hall is in `euc_world`'s tests.
- The planner's budget row was not measured on the reference machine with an indoor source.
- `xtask ci` was not run for this WP.

**Spec.** "Interiors and portals"; `reviews/wpart15-ruling.md`.

### WPART-41 Interiors cooked from the world file and drawn

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-15, WPART-35 | review |

**Goal.** A world file can describe rooms and the doors into them; the cook writes them; a client
streams and draws their meshes; an agent can list and move the doors.

**Read first.** Module spec: "Interiors and portals", Agent surface, Human review required.
`reviews/wpart15-ruling.md` D1 to D6. `reviews/p5/wpart41-ruling.md`.
`euc_world_cook/src/{world_command,statics,manifest,agent_surface}.rs`,
`euc_world/src/activate/interiors.rs`, `euc_world_render/src/statics.rs`.

**Change.** Cook: `world_command.rs`, `statics.rs`. Draw: `euc_world_render/src/statics.rs`. Tools:
`agent_surface.rs`, the regenerated `euc_engine_mcp_client/catalogue.json`, `verify/surface_contract.ron`.
Docs: module spec (Implementation status, Agent surface), `docs/agents.md`'s tool table, `progress.md`,
and wherever the world file format is described.

**API.**

```rust
// euc_world_cook
pub struct InteriorStaticMesh { pub interior: InteriorId, pub mesh: StaticMeshObject }
/// Host cells come from `GridDesc::assign`. `StaticMeshObject::cell` must be that host.
pub fn build_interior_static_meshes(
    grid: &GridDesc, world: AssetId, interiors: &[InteriorDesc], objects: &[InteriorStaticMesh],
) -> Result<InteriorStaticBuild, StaticMeshError>;
impl InteriorStaticBuild { pub fn add_to_manifest(&self, builder: &mut ManifestBuilder); }
pub fn interior_static_meshes_asset_id(world: AssetId, interior: InteriorId) -> AssetId;

// euc_world_render
impl WorldStatics {
    pub fn interior_static_cell(&self, interior: InteriorId) -> Option<StaticCellId>;
    pub fn interior_instances(&self, interior: InteriorId) -> Vec<InstanceId>;
}
```

Match the signatures beside them where these differ in detail (argument types, error variants).

Tools: `world_portals { interior?, limit? }` returns, for each portal in id order, `id`, `from`, `to`,
`kind`, `door`, `centre`, `openness`, `sealed`, `host` and `interior_state`, with the total when cut.
`world_set_portal { portal, openness?, sealed? }` needs one of the two, refuses an openness outside
0 to 1 and an openness for an `Opening`, answers `not_found` for an unknown portal, and returns the
portal's row.

**Steps.**
1. Parse and refuse (D1 to D3), with tests on small files.
2. Build the payloads and add interiors and portals to the manifest (D4, D5, D9).
3. Interior sets in `WorldStatics` (D6).
4. The end-to-end test: cook, stream, draw.
5. Tools and `rooms` (D10); regenerate the catalogue; review the surface contract's diff by hand.
6. Docs, then the gate.

**Tests.** Bounds come from the format, not from a run.
- Cook: two cooks of one file are byte-identical; reordering `interiors`, `portals` and `objects`
  changes no byte; a file with no interiors gives the manifest it gave before (compare with one built
  through `ManifestBuilder` directly); one case for each refusal in D3, and one `finish` refusal passed on.
- HLOD: the same exterior with and without rooms has equal proxies, keys and record.
- Placement: each streamed instance is within `CellFrame::max_error_m` of its bit depth, plus 1e-9 m,
  of the file's `f64` position. The test asks the frame for the bound and types no number.
- Life: no interior instance exists before the interior is `Active`; closing the door and leaving takes
  exactly the interior's instances; the host's `InstanceId`s are the same before and after; a host that
  leaves takes both; a layer switched on the host does not touch the interior's set.
- Drawing (lavapipe): a room's meshes as an interior, and the same meshes as base content of the same
  host, give bit-identical HDR frames. Control: with the interior not active the frame differs.
- A payload with another cell's header fails the interior and leaves its host `Active`.
- End to end: a cooked file with two rooms and an interior-to-interior portal streams from disk bytes;
  opening the door makes the far room `Active`; `interior_pop_ins_now` ends at 0.
- Tools: list, filter and limit; set and read back; each refusal; `rooms: 0` leaves `world_setup`'s
  reply unchanged; `rooms: 4` then `world_run_until` settles.

**Settings.** None. The radii are WPART-15's `world.interior_*`.

**Goldens.** None added or re-blessed. If an existing golden moves, this WP has a bug.

**Done when.** `cargo test -p euc_world_cook -p euc_world_render -p euc_world`, the `euc_engine_mcp`
and surface contract tests, and `xtask ci` pass; status `review`.

**Review.**
- Provisional on: WPART-15 (`review`). Its open Person check on the version 2 manifest's interior and
  portal tables applies here too, and this WP is not `done` before it.
- Person check: the world source file's new `interiors`, `portals` and `interior` fields, and `cell`
  becoming optional (module spec, "Human review required": source file format changes).
- Real-GPU run: carried to VER-23.

**Built.** The ruling is `reviews/p5/wpart41-ruling.md`.
- *World file* (`world_command.rs`). `interiors`, `portals` and each object's `interior`, as D1 gives
  them; `cell` is optional and still written without `Some`. What the file alone shows is refused
  before anything is cooked: a guid listed twice, `cell` and `interior` both or neither, an
  `impostor` inside, an unknown interior. A pivot outside its interior and a `layer` inside are
  refused by `build_interior_static_meshes`, by the object's guid. `ManifestBuilder::finish`'s
  refusals are passed on, without `--out` too when the world has interiors or portals, and now
  before the cook record or any file is written.
- *Payloads* (`statics.rs`). `InteriorStaticMesh`, `build_interior_static_meshes`,
  `InteriorStaticBuild`, `InteriorStaticPayload` and `interior_static_meshes_asset_id`.
  `StaticMeshError` gains `UnknownInterior`, `PivotOutsideInterior`, `NotTheHost` and
  `LayerInInterior`. An interior's objects skip the HLOD sources and their materials. With
  interiors the report has the line D9 gives. `euc_world_cook` now depends on `euc_ecs` without the
  `tools` feature, for a portal's `EntityGuid`; it already did through `euc_world`.
- *Drawing* (`euc_world_render/src/statics.rs`). Cells' and interiors' sets are two maps of one
  type, so staging, spawning and removal are one code; `StaticMeshesKind` implements the four
  interior hooks, and `interior_static_cell` and `interior_instances` read an interior's set.
- *Tools*. `world_portals` and `world_set_portal`; `world_setup`'s `rooms`, one in the middle of each of
  the cells nearest the origin, at most one a cell; `world_run_until` waits for
  `interior_pop_ins_now` to be 0. That counts interiors a source sees through open portals or
  stands in, so a run does not wait for a room behind a closed door. `door` is the guid as text,
  since a JSON number cannot hold 64 bits.
- Provisional on: WPART-15 (`review`: the version 2 manifest's interior and portal tables,
  `PortalGraph` and the interior hooks, which this writes and implements).

Tests: `euc_world_cook` `statics` unit test
`an_interiors_meshes_are_one_payload_in_its_hosts_frame`; `tests/world_command.rs`
`a_world_files_interiors_and_portals_are_cooked`,
`a_world_with_rooms_cooks_to_the_same_bytes_in_any_order`, `a_world_without_rooms_keeps_its_manifest`
(against a `ManifestBuilder` handed the proxies and static meshes directly),
`rooms_leave_the_hlod_as_it_is` and `a_bad_room_fails_the_command_with_its_name` (each D3 refusal and
`finish`'s "has no portal"); `tests/agent_surface.rs` `portals_are_listed_opened_and_sealed`,
`an_opening_takes_no_openness` and `a_generated_worlds_rooms_stream_and_settle`.
`euc_world_render` `tests/interiors.rs` (lavapipe):
`a_rooms_meshes_come_and_go_with_it_and_leave_its_host_alone` (life and placement, 100 km from the
world origin), `a_room_draws_what_the_same_meshes_outside_draw` (HDR frames bit for bit, sunlit; the
control differs), `a_room_with_another_cells_payload_fails_and_its_host_does_not` and
`a_world_files_rooms_stream_from_disk_and_the_inner_door_shows_the_far_one` (the command's files,
read back from disk).

Ran for this WP (debug, lavapipe): the tests of `euc_world_cook` (with `tools` too), `euc_world_render`
and `euc_world`; `euc_engine_mcp`'s `world`, `io` and `contract` tests, `euc_engine_mcp_client`'s, and
`euc_verify`'s `surface_contract` and `doc_freshness`; clippy on the changed crates; and the plan,
settings, dependency, code pin, budget and server checks. No golden moved. The full `xtask ci` has not
run on it.

Still open:
- Person check: (Delegated, Decision Maker, 2026-12-23: met,
  reviews/p5/rendering-batch-signoffs.md 4.) The MWMF v2 interior and portal tables,
  WPART-15's, which apply here too.
- Person check: (Delegated, Decision Maker, 2026-12-23: met,
  reviews/p5/rendering-batch-signoffs.md 4.) The world source file's `interiors`, `portals` and `interior`, and `cell` becoming
  optional (module spec, "Human review required").
- Carried to VER-23: the real-GPU run.
- Baked lighting inside interiors: built by WPART-46 (review).

### WPART-42 Textured HLOD proxies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-16, WPART-31 | review |

**Goal.** Filed by `reviews/wpart16-ruling.md` D1. `euc_world_render` draws atlas proxies
textured; WPART-45 makes atlases the default.

**Change.** `proxies.rs`: `ProxyMesh` gains `uv0`; `sync` reads `atlas_bytes`,
`HlodAtlas::parse`, `CookedTexture::decode`, checks side and formats; one that fails is counted
and drawn untextured. `feature.rs`: `upload_cooked_texture`, a bind group a proxy, trilinear
clamp; WGSL multiplies the record's constants by the samples, normal from the atlas; a proxy
without one binds 1×1 white; shadows unchanged. `HlodDrawCounters::{atlases, atlas_failures}`,
`HlodFeatureCounters::atlas_bytes`; `world.hlod_atlas_px` stays 0
(`reviews/p5/wpart42-ruling.md` D1).

**Tests.** CPU decode and counters; lavapipe `a_textured_proxy_writes_its_atlas_into_the_gbuffer`
(FLIP mean ≤ 0.01 against the atlas sampled on the CPU), WPART-27's IoU test with atlases (1.000,
mean ≤ 2/255), the eight goldens re-blessed.

**Done when.** `cargo test -p euc_world_render`; `xtask ci`.

**Built.** `proxies.rs`: `ProxyMesh::uv0` (empty when the cooked mesh has no UV for every
vertex). `sync` decodes a new proxy's atlas beside its mesh: `atlas_bytes`, `HlodAtlas::parse`,
then each texture with `CookedTexture::decode`, which must be the descriptor's side, square, with
every mip, and BC7 sRGB (albedo, emissive) or BC7 linear (normal, orm). `HlodDrawCounters::atlases`
counts the good ones; one that fails is counted in `atlas_failures` and its proxy keeps its mesh,
drawn with the default material (an atlas descriptor names none). `feature.rs`: the vertex gains
the UV (32 bytes); the textures go up through `upload_cooked_texture`, with one bind group a proxy
in group 3 and one trilinear, clamped sampler; a 1×1 white texture stands for the emissive an atlas
lacks and, in one shared group, for every texture of a proxy without an atlas. The WGSL multiplies
the record's constants by the samples: for an atlas proxy they are ones and the emissive scale, and
a flag in the record takes the normal from the atlas. An atlas that fails to upload is counted in
`upload_failures` and drawn untextured. The shadow pipelines keep their three groups and depths.
`HlodFeatureCounters::atlas_bytes` (`hlod.atlas_bytes`) is what the atlases on the GPU take now;
`destroy` frees them.
- Provisional on: WPART-16 (review: `MHLD` v3, `MHAT` v1 and `HlodRuntime::atlas_bytes`, which this
  reads).
- **Only the first three levels are drawn** (`HLOD_ATLAS_LEVELS`, 512 to 128 texels), D3 of
  the ruling. The cook pads charts by 4 texels, so from the fourth level neighbouring charts
  filter into one another, normals included. The WP's bound of 2/255 against the scene instances
  shows it: 1.02, 1.01 and 1.02 with one, two and three levels, 2.75 with four, 4.11 with five and
  5.49 with every level. The cost is a proxy minified past its third level, which can alias; the
  goldens are 128 × 96 and show no trouble, a moving camera has not been looked at.
- Decoded textures stay in the proxy table with the mesh while the proxy is in it, so a feature
  made again can upload them: about 1 MB a drawn proxy at 512 on the CPU, beside the runtime's
  bytes and the GPU's.

Tests (`tests/hlod.rs`, lavapipe): `a_textured_proxy_writes_its_atlas_into_the_gbuffer` rasterises
the proxy on the CPU and samples its 512 atlas (checkered walls, glowing part-metal roofs, and a
normal texture of tilted tiles put in for the baked one, since a flat face's is the mesh's own): FLIP
mean 0.0016 over the albedo with 1,820 pixels covered, normals 0.10° off, roughness, metallic and
emission within 0.0002 on average; it also checks `atlas_bytes` and that it returns to 0. It fails with the
albedo, the normal or the metallic left out of the WGSL.
`an_atlas_proxy_is_lit_like_the_meshes_it_stands_for` is WPART-27's test with a 512 atlas: IoU 1.000
over 597 pixels, mean 1.02/255 (WPART-27's own, unchanged, 0.23). `an_atlas_is_decoded_once_with_its_proxys_mesh`,
`an_atlas_that_cannot_be_used_is_counted_and_its_proxy_keeps_its_mesh` (undecodable, wrong side,
wrong format, missing mips) and `a_proxy_whose_atlas_cannot_be_used_is_drawn_untextured`.

The eight goldens are re-blessed with every proxy drawn from its atlas. They are baked at 256, not
512, to keep a debug run near two minutes (it was seconds; at 512 it took over seven). The
outlines, sun side and colours are the same in all eight by eye; what changed is scattered pixels on
houses, mostly by a few codes: at most 10 pixels an image move by more than 16/255 (47 the most), and
the largest patch is 32 pixels (`hlod_edge_outward`). FLIP against the old image, and the
pixels that moved by more than 2/255 of 12,288; the last column is the committed 256 image against
one drawn at 512:

| Golden | Mean | p99 | Max | Pixels | 256 against 512, mean |
|---|---|---|---|---|---|
| `hlod_edge_outward` | 0.0065 | 0.0723 | 0.1082 | 140 | 0.0020 |
| `hlod_far_overview` | 0.0046 | 0.0281 | 0.0860 | 63 | 0.0022 |
| `hlod_high_over` | 0.0066 | 0.0407 | 0.1814 | 129 | 0.0033 |
| `hlod_outside_south` | 0.0045 | 0.0622 | 0.1006 | 116 | 0.0018 |
| `hlod_roof_diagonal` | 0.0028 | 0.0400 | 0.0862 | 46 | 0.0011 |
| `hlod_street_east` | 0.0010 | 0.0178 | 0.1932 | 5 | 0.0004 |
| `hlod_street_north` | 0.0013 | 0.0386 | 0.0719 | 5 | 0.0004 |
| `hlod_street_south_west` | 0.0024 | 0.0523 | 0.2020 | 84 | 0.0013 |

Every mean is inside the goldens' own 0.01 bound, so the old images passed too: the city's materials
are constant, and it is the G-buffer test that shows an atlas is drawn, not the goldens.

The tests of `euc_world_render` and `euc_world_cook`, clippy on both and the plan, settings,
dependency, code pin and budget checks ran for this WP. The full `xtask ci` has not run on it.

Still open:
- Goldens looked at, delegated: `reviews/p5/wpart42-ruling.md` D4. Approved by Ollie, 2026-12-23.
- Person check: (Delegated, Decision Maker, 2026-12-23: carried to VER-23.) A moving camera over
  distant atlas proxies, for shimmer.
- Carried to VER-23: the real-GPU run and resident bytes on real content.
- The fallback for charts that do not fit, the atlases that baked empty, and the default: WPART-45
  (review).
- From WPART-16's done ruling (`reviews/done-sweep/sweep11-ruling.md`), which asked for both here: a v2
  descriptor under 96 bytes is refused as shorter than its header, not as another version, and nothing at
  runtime checks that a non-zero emissive scale has an emissive texture. Not taken in yet.

### WPART-43 HLOD night emissive masks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-42, WPART-10 | todo |

**Goal.** Filed by `reviews/wpart16-ruling.md` D1 and D8. Objects of the world's night layer (a
`TimeOfDay` layer the world file names) are never merged; their emission where they lie on the
proxy surface becomes the mask in `orm.a`, with one `night_radiance` a proxy, lit by the layer's
state ramped over the HLOD fade. Wired now: the game passes that state. Later, unchanged here:
WTHR-15 drives the layer from the clock. Interiors never feed HLOD; the mask is how lit rooms
reach the skyline unloaded.

**Change.** `HlodSource::night: bool` (never merged; lights the mask); world file
`hlod_night_layer: Option<u32>` (a `TimeOfDay` layer; its objects become night sources);
`orm.a` the mask; `HlodDesc` v4 `night_radiance: [f32; 3]` (Σ emission / Σ mask; zero without
night sources); parents carry children's masks; the next step version. `HlodProxies::set_night(on:
bool)` once a tick, ramped over `HlodConfig::fade_ticks`, interpolated in `set_alpha`; WGSL adds
`orm.a × night_radiance × level`.

**Tests.** `night_objects_light_the_mask_and_never_the_mesh`,
`a_proxy_without_night_objects_has_no_night_radiance`, `a_parent_carries_its_childrens_night_lights`,
`the_night_layer_must_be_a_time_of_day_layer`, `an_edit_to_a_night_object_rebuilds_only_its_chain`,
`the_night_level_ramps_over_the_fade`; lavapipe `night_lights_show_only_with_the_night_layer_on`.
No new setting.

**Done when.** `cargo test -p euc_world_cook -p euc_world_render`; `xtask ci`. Person check
(delegated to review): MHLD v4.

### WPART-44 GPU-assisted HLOD desirability

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | WPART-09, WPART-14 | todo |

**Scope.** Filed as an outline by `reviews/wpart16-ruling.md` D1 and D9. Occlusion-aware
priority from a readback like VT feedback (RHI-22); client only, reordering requests among what
is already wanted, never changing what is wanted, held or shown. WPART-09's CPU
size-over-distance test stays the rule for what is shown. Servers run no HLOD; streaming is
never networked (WORLD-D8). Trigger: the P5 game's numbers show occluded cells costing budget.

**Spec.** Evolution path v2 (GPU-assisted desirability).

### WPART-47 Interior deadlines that can be met

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | WPART-39 | review |

**Goal.** Filed by `reviews/p5/batch2-ruling.md` (point 4). An active want is due on the tick it is
made, but staging takes longer, so every interior counted as missed, which lowers
`deadline_hit_ratio` (hard limit 98%). An interior deadline is one that a disk in time meets and a
slow one misses.

**Read first.** `reviews/p5/batch2-ruling.md` (point 4); `reviews/wpart15-ruling.md` (D5);
WPART-39's `Built`; `euc_world`'s `planner.rs` (`plan_interiors`), `partition.rs` (`observe`) and
`stream/interiors.rs`.

**Change.** `euc_world`: `src/planner.rs`, `src/partition.rs`, `src/stats.rs`,
`tests/interiors.rs`. `euc_verify_bots`: `src/streaming.rs`, `tests/streaming.rs`. Docs:
Implementation status here and in verification's spec, `progress.md`.

**API.** `StreamingStats` and `StreamReport` gain `interior_deadlines_met` and
`interior_deadlines_missed`, the interiors' share of `deadlines_met` and `deadlines_missed`;
`StreamReport::interior_deadline_hit_ratio() -> f64`.

**Steps.**
1. The planner keeps, for each want not judged yet, the earliest tick a source was predicted to
   reach the activate radius: when the want is made, and sooner if a later plan says so, as a
   cell's due tick does. At once for a source already inside.
2. When the interior reaches `Loaded`, the want is judged against that tick, once. Lateness after
   that is a pop-in. A want let go first is not judged; one that only a pinned region made has no
   deadline.
3. IO due ticks and the order of work do not change: `interior_due_tick` is what it was.

**Tests.** `euc_world/tests/interiors.rs`:
`an_interior_deadline_is_when_the_source_reaches_the_activate_radius` (6, 200 and 310 ticks a
read), `an_interior_wanted_from_inside_the_activate_radius_is_due_at_once`,
`an_interior_seen_from_afar_is_still_due_at_the_activate_radius`,
`each_interior_want_is_judged_once`,
`a_source_that_speeds_up_brings_the_interior_deadline_forward`,
`a_pinned_interior_has_no_deadline`. `euc_verify_bots/tests/streaming.rs`:
`interior_hop_meets_the_target` and the ignored full-length test assert 99.5% of the interiors'
deadlines; `the_gates_fail_when_streaming_is_made_worse` asserts that its slow disk is under 98%.

**Settings.** None.

**Done when.** `cargo test -p euc_world -p euc_verify_bots`; `cargo run -p xtask -- ci`.

**Review.** No due tick given to the streamer or the IO changes.

**Built (review).** As the text. Provisional on: WPART-39 (review). Choices made here:

- *What a want is.* A live interior that goes back to staged is read again, so that is a want of
  its own with a new deadline. A staged one that goes live is the same want.
- *Seen through an open door.* Such an interior is wanted live from the stream radius, but its
  deadline is still when the source reaches the activate radius: that is where a pop-in starts.
- *Failures.* An interior that never stages is not judged; it is in `InteriorCounters::failed`,
  as a failed cell is in `cells_failed`.
- *Separate counts.* The interiors' share has its own two counters, because the cells of a walk
  miss for a reason of their own (Still open).

**Measured.** `interior_hop` with 16 buildings: 65 interior deadlines, all met (before: none), no
pop-in. The slow disk (3 m and 2 m radii, 40 ticks a read): 8 missed, none met.

The full-length test, in release on a 4-core cloud container (Xeon @ 2.10 GHz), meets the target
in every case. `interior_hop`: 38,977 ticks and 88 doors as before, 272 interior deadlines, all met
(before: 248 missed, none met), no interior pop-in.

Still open:
- Noticed, outside this WP: in `interior_hop` every one of the 30 cells that load on the walk misses its
  deadline (96 at full length), so the case's whole `deadline_hit_ratio` is 65 of 95 (272 of 368). The walker is a `Ground` source at
  5 m/s, which looks ahead one sample, and a cell first reached at a sample is due at the one before
  it, here the current tick. None is late to be seen. An interior's host, wanted for the interior
  alone, is due at once too. Filed as WPART-48.
- `StreamLimits` has no deadline ratio, for cells or interiors, so only the tests above judge it (WPART-48). At
  full length `drive_300`'s cells meet 95.7% of theirs (5,207 of 5,441), under the row's hard 98%.
- `xtask ci` was not run for this WP.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) ("Interiors and portals"); WPART-39.

### WPART-45 HLOD atlases on by default

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-42, WPART-50 | review |

**Goal.** Filed by `reviews/p5/wpart42-ruling.md`. `eucalyptus-cook world hlod` bakes a 512 atlas for
every proxy with a mesh, and no world the settings allow fails or bakes an empty atlas for its charts.

**Change.** `euc_world_cook`:
- `hlod_atlas.rs`, `bake`: for each side from `px`, doubling to 4,096, and each padding of 4, 2, 1, call
  `layout_charts`; take the first that fits. Only `ChartError::DoNotFit` goes on; past the last it is
  `HlodError::Atlas`, naming the cell and `world.hlod_max_triangles`. Dilate by the padding taken.
- `bake`: a triangle with area that claimed no texel bakes the texel its UV centroid is in, at its
  centroid, unless one is claimed there.
- `bake`: cook full mips, then keep the first `1 + log2(padding)`. `MHAT` v1 and `MHLD` v3 are unchanged.
- `Sampler::Atlas` keeps its child's level count, and `shade` samples no coarser level than the last.
- `BakedAtlas` returns `px` and `padding`; `desc.atlas_px` is that side. `HlodProxyStats` gains
  `atlas_padding: u32` (0 without one), packed (`PACK_HEADER` 48). `HLOD_STEP_VERSION` goes up by one.
- `hlod.rs`: `pub const HLOD_ATLAS_PX_DEFAULT: u16 = 512`; `HlodSettings::from_values(&Values)` and
  `load(project)` (`CONFIG_PATH` `config/world-partition.ron`), as `ImpostorCookSettings` has them. They
  read all five cook keys; a value outside its range keeps the default; an unset atlas key is 512; a side
  that is no power of two is passed on, so the cook refuses it. `Default` keeps `atlas_px` 0, for callers
  with no materials, and its doc says so. The binary calls `load(&project)`.
- `WorldHlodReport::lines` adds one line when any atlas has padding under 4 or a side above the asked one.

`euc_world_render/src/proxies.rs`: a texture may have 1 to all of its levels; the first
`HLOD_ATLAS_LEVELS` at most are drawn. In `unusable_atlases` "a texture with one level" becomes one with
a level more than its side has.

**Settings and docs.** The five cook keys gain `live: true`; `world.hlod_atlas_px` defaults to 512 and its
help adds that a crowded proxy gets thinner padding, then a larger side. Specs, `progress.md` row 11.

**Tests.** `euc_world_cook/tests/hlod_atlas.rs`, n × n boxes of five sizes and four colours in one level 1
cell: `crowded_charts_take_thinner_padding_then_a_larger_side` (side 256: n 11 gives padding 4, n 12
gives 2, n 22 gives 1; n 36 gives side 512, padding 2; levels 3, 2, 1, 2) and `every_chart_is_baked`
(the same four: mean albedo error ≤ 2/255 over the triangles by area, ≤ 1% of area off by more than 20/255,
normals ≤ 2° on average; half extents 1.1 to 3.1 m; n 11 fails before the change). `a_parent_samples_no_level_its_child_does_not_have`.
`tests/world_command.rs`: `the_command_bakes_atlases_at_the_projects_setting` (no file: 512; 64 in the
file: 64; 0: none; 300: refused) and `the_cook_defaults_are_the_settings_files` (`from_values` of nothing
against the settings file, read with `ModuleSettings::from_ron(include_str!(..))`).
`euc_world_render`: the IoU test again at padding 1 (IoU ≥ 0.9995, mean ≤ 2/255). WPART-16's
`atlas_px_zero_builds_todays_proxies` and every golden unchanged.

**Done when.** `cargo test -p euc_world_cook -p euc_world_render`; `xtask check-settings`; `xtask ci`.

**Built.** `euc_world_cook`: `src/hlod_atlas.rs` (`layout`, `bake`, `HLOD_ATLAS_PX_MAX`), `src/hlod.rs`
(`HlodSettings::from_values`, `load`), `src/hlod_cache.rs`, `src/world_command.rs`, the
`eucalyptus-cook-world` binary. `euc_world_render/src/proxies.rs`. Tests as above.

| Boxes | Side | Padding | Levels | Colour, of 255 | Normals |
|---|---|---|---|---|---|
| 11 × 11 | 256 | 4 | 3 | 0.00 | 0.32° |
| 12 × 12 | 256 | 2 | 2 | 0.00 | 0.32° |
| 22 × 22 | 256 | 1 | 1 | 0.03 | 0.34° |
| 36 × 36 | 512 | 2 | 2 | 0.00 | 0.32° |

- Without the bake of small triangles 11 × 11 is 3.22 of 255 off, with 5% of its area another colour and
  normals 4.9° off. The boxes run from 2.2 m to 6.2 m wide: with sizes closer together every chart holds a
  texel's centre and the test would prove nothing.
- Against its houses as scene instances (lavapipe): 1.02 of 255 on average at 512 with padding 4, 0.71 at 64
  with padding 1 and twice the houses; IoU 1.000 for both. 96 charts fit 64 texels with padding 2, so the
  test takes a denser city than WPART-42's.
- An atlas of 512 with three levels is 1.03 MB (1.38 MB where something glows), so WPART-50's teleport,
  with 1,104 proxies resident at once, would hold about 1.14 GB of them, 19% of the 6 GB row. That is
  worked out, not measured: the streaming harness's proxies are generated stand-ins.
- Reviewed by the Decision Maker (delegated), 2026-12-27: accepted, with small fixes that are in.
- Run: all tests of `euc_world_cook` and `euc_world_render` (lavapipe), `euc_terrain_cook`'s `command`,
  clippy on the first two, `xtask check-settings`, `check-plan` and `check-lockfile`. `xtask ci` was not
  run for this WP alone.

**Still open:**
- Cook time on the reference machine: VER-20 (0.7 to 1.2 s a 512 atlas in release here).
- Resident bytes on real content: VER-23.

### WPART-46 Baked lighting inside interiors

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-41, LGT-37 | review |

**Goal.** A world's light bake sees its interiors: the probes in a room are baked with the room's own walls
and furniture round them, and a room's lightmapped meshes get an atlas of their own, which streams in
and out with the room. Ruling: `reviews/p5/wpart46-ruling.md`.

**Read first.** `reviews/p5/wpart46-ruling.md`. Module spec: "Interiors and portals". Lighting's build
spec: LGT-22 and LGT-37 (API, Built). `euc_lighting_bake/src/{cell,cell_payloads,command,agent_tool}.rs`;
`euc_lighting/src/baked_cells.rs`; `euc_world_render/src/{baked_lighting,statics}.rs`;
`euc_world/src/activate/interiors.rs`; `euc_world`'s `InteriorRecord` and
`WorldManifest::{interiors, find_interior, interior_payloads}`.

**Change.**
- `euc_lighting_bake`: `src/cell.rs` (`gather`, `cell_scene`, the interior scene and bake),
  `src/cell_payloads.rs`, `src/command.rs`, `src/agent_tool.rs`, the binary's usage text, `src/lib.rs`.
- `euc_world_render`: `src/baked_lighting.rs`, `src/statics.rs`, `src/lib.rs`.
- Docs: the world spec ("Interiors and portals", Implementation status, and the two "Not built: baked
  lighting inside interiors" sentences), the lighting spec ("Baked fallback", "Data formats and
  schemas"), WPART-41's Still open, `progress.md`. `euc_lighting/src/baked_cells.rs`: comments only.

**API.**

```rust
// euc_lighting_bake::cell
pub struct InteriorScene {
    pub interior: InteriorId,
    pub host: CellId,
    pub scene: BakeScene,              // lit by the first key; origin the middle of the bounds
    pub receivers: LightmapReceivers,
    pub receiver_instances: Vec<u32>,  // indexes in the interior's `static_meshes` payload
    pub caster_instances: Vec<u32>,
    pub point_sources: Vec<(CellId, u32)>,
}
pub fn interior_scene<B: AsRef<[u8]>>(
    manifest: &WorldManifest<B>, content: &dyn BakeContent, interior: InteriorId,
    settings: &CellBakeSettings,
) -> Result<InteriorScene, BakeError>;
pub struct InteriorBake {
    pub interior: InteriorId,
    pub host: CellId,
    pub lightmaps: Vec<LightmapCook>,  // one a key; none without a lightmapped mesh
    pub receiver_instances: Vec<u32>,
    pub caster_instances: Vec<u32>,
    pub channel_lights: Vec<(CellId, u32, WorldPos)>,
}
// InteriorBake has `steps`, `cache_hits` and `mismatches`, as CellBake has.
impl CellBaker<'_> {
    pub fn bake_interior<B>(&self, manifest: &WorldManifest<B>, interior: InteriorId,
                            settings: &CellBakeSettings) -> Result<InteriorBake, BakeError>;
    pub fn bake_interiors<B>(&self, manifest: &WorldManifest<B>, settings: &CellBakeSettings)
        -> Result<Vec<InteriorBake>, BakeError>;  // every interior, by id
}

// euc_lighting_bake::cell_payloads
pub struct InteriorPayload { pub interior: InteriorId, pub record: PayloadRecord, pub bytes: Vec<u8> }
/// `baked_lighting/interior/<id>`, and `/<key>` for a key's.
pub fn interior_baked_lighting_asset(world: AssetId, interior: InteriorId) -> AssetId;
pub fn interior_baked_lighting_key_asset(world: AssetId, interior: InteriorId, key: usize) -> AssetId;
/// An index without probes and a payload a key; nothing for an interior without lightmaps.
pub fn baked_interior_payloads(world: AssetId, bake: &InteriorBake, keys: &[Vec3])
    -> Result<Vec<InteriorPayload>, BakeError>;

// euc_lighting_bake::command: LightBakeReport gains `pub interiors: Vec<InteriorBake>`.

// euc_world_render
impl WorldStatics {
    pub fn interior_instance(&self, interior: InteriorId, index: u32) -> Option<(InstanceId, u64)>;
}
pub fn interior_receiver_key(interior: InteriorId, instance: u32) -> u64; // bits 63 and 62 set
impl WorldBakedLighting {
    pub fn interior_loaded_keys(&self, interior: InteriorId) -> Option<Vec<bool>>;
    pub fn interior_reading_keys(&self, interior: InteriorId) -> Vec<usize>;
    pub fn interior_atlas(&self, interior: InteriorId) -> Option<LightmapId>;
}
// BakedLightingCounters gains `live_interiors: u32`; `live_cells` stays cells only, and `staged`,
// the key counts and `receivers` count both.
```

Match the signatures beside them where these differ in detail.

**Steps.**
1. `gather`: its `own_cell` becomes "nothing, a cell or an interior". Cells first, as now, plus a cell that
   hosts an interior meeting the reach; then the interiors that meet it, by id, `static_meshes` only.
   A `static_lighting` payload on one of them is `BakeError::BadScene`: "interior {id}: its static
   lights belong in its host cell {host}'s `static_lighting` payload".
2. `cell_scene`: the height range and the spacing rule of D3.
3. `interior_scene`, `bake_interior`, `bake_interiors`. One `LightmapBaker` step a key, as `bake_cell` runs
   it; no probes, no captures. The channel lights are the scene's first four points. Share the code with
   `bake_cell`; do not copy it.
4. Payloads. Share the index and key building with `baked_cell_payloads`.
5. The command. With no `--cell` it bakes every leaf cell, then every interior; with `--cell`, the
   interiors whose bounds overlap a listed cell's footprint on x and z. `--out` writes
   `interior-<id>.<key>.lightmap`; `--payloads` writes `.mblc` and `.mblk` files. The report has one line
   an interior with a lightmap, and its steps are in the totals. A world without interiors prints what
   it prints today. `light_bake` returns `interiors` beside `cells`, only when there are any.
6. `WorldBakedLighting`: its staged and live maps take one private key type, a cell or an interior with its
   host, cells first so that they get the read budget first. An interior finds its key records through
   `find_interior` and `interior_payloads`, asks for them as `PayloadRequest { cell: host, .. }`, places no
   page, and finds its instances with `interior_instance`. Everything else is the code cells use.
7. `BakedLightingKind`: `supports_interiors` is true, with the four interior hooks. `on_interior_loaded`
   refuses an index with probes (D6).
8. Docs, then the gate.

**Tests.** The test room is 6 m square and 4 m high in a 16 m leaf, of six 0.25 m slabs that overlap at the
edges, with a portal so that the manifest accepts it. At 2 m spacing the leaf's probes stand on odd
metres, so some are in the middle of it.

`euc_lighting_bake/tests/cell_bake.rs` (no device):
- `a_cells_scene_holds_the_rooms_in_its_reach`: the room's slabs as an interior, and the same slabs as base
  content of the host, give the cell the same set of triangles and materials, compared as sorted bits.
  A cell beyond the margin has the same scene bytes with the interior and without.
- `probes_in_a_sealed_room_see_no_sky`: sun and sky on, no lamp. The first SH coefficient of the probe in
  the middle of the room is at most 0.5% of the same probe's with the slabs left out (the lighting
  spec's "Leaking" row).
- `a_deep_room_finds_its_lamps`: a room 20 m down has the one lamp its host lists and none of its host's
  ground.
- `a_basement_gets_probes`: a room from -6 m to -2 m under a cell whose content is 0 to 3 m. The grid's
  lowest layer is at -6 m plus half its spacing, and its layers are the bounds divided by the spacing
  as `probe_grid` rounds them. Without the room the grid is what it was.
- `a_rooms_receivers_are_its_own`: the lightmapped slab inside is the interior's receiver and not the
  host's; the other slabs are its casters; the host's receivers are unchanged.
- `a_rooms_lightmap_holds_its_lamps_light`: every surface black, a 4 m lightmapped floor at 4 texels a
  metre, and over its middle a 0.1 m disc panel at 3 m and a point lamp at 2.5 m, both listed in the host's
  payload. The decoded texel nearest the panel's foot is its intensity / 3² within 6%: 5% is LGT-20's bound
  on one BC6H texel, and the light varies by under 1% across the texel. There the shadow mask's lamp channel
  is 1 and its sun channel 0. With no lights and the sun on, every decoded texel is at most 0.5% of what
  open ground gets, worked out from the key (the sun's lux times its cosine plus pi times the sky's
  radiance). (The ruling asked for the point lamp's candela / 3² in the texel; a texel leaves out a point
  light's direct light, which the resolve adds through the mask, so the panel stands for it.)
- `an_edit_in_a_room_retraces_the_room_and_its_neighbourhood`: after a crate in the room moves, every step
  of a cell beyond the margin and of a second, distant room comes from the cache; the room's and its
  host's do not.
- `a_rooms_bake_is_the_same_bytes_on_any_worker_count` (1 and 4), its payloads included;
  `a_room_without_lightmap_uvs_bakes_nothing`; `lights_on_an_interior_are_refused`, whose message names the
  interior and the host.
- Every existing test in the file passes unedited.

`tests/light_command.rs`: a folder with one room. The second run reads every step from the cache and writes
the same files; `--cell` bakes the room with its cell and not with another; the payload files are there;
the tool gives the command's bytes and lists the interior.

`euc_world_render/tests/baked_lighting.rs` (lavapipe), a world of its own with a room:
- `a_rooms_atlas_comes_and_goes_with_it`: nothing of the room is placed before it is `Active`; then its atlas
  holds exactly the keys the sun's pair names, and only those were asked for. When the room goes, its
  atlas and its receivers go, and the host's atlas id, loaded keys and page count are what they were.
- `a_room_that_leaves_mid_read_cancels_its_reads`: `read_cancelled` rises by the reads in flight, nothing of
  the room is left, and coming back loads it.
- `a_streamed_room_draws_what_a_placed_one_draws`: the same room with its atlas and receivers placed by hand
  through `LightingHandle` gives a bit-identical HDR frame. Control: with no receivers the frame differs.
  Give the rig the slab's real mesh and UVs, as `euc_lighting_bake/tests/runtime.rs` uploads it.
- `an_interiors_index_with_probes_is_refused`: the interior fails and its host stays `Active`.
- Unit: cells' and interiors' receiver keys differ in bit 62, bit 63 is set in both, and 1,000 instances of
  two of each are all different.

**Settings.** None. Rooms bake with `r.gi.bake_*` and `r.gi.lightmap_*`, and read within
`r.gi.stream_key_reads`.

**Goldens.** None added or re-blessed. If one moves, this package has a bug.

**Done when.** `cargo test -p euc_lighting_bake -p euc_world_render`, the first also with
`--features tools`; the `euc_engine_mcp` and surface contract tests; `xtask check-deps`, `check-server`,
`check-settings`, `check-plan`; `xtask ci`. Status `review`.

**Review.**
- No cook step's version or bytes changed, and `MBLC` and `MBLK` stay version 1.
- A world without interiors builds the scenes it built, so its bakes stay cached.
- `gather`, the payload builder and the streamer each have one code path for cells and interiors.
- Provisional on WPART-41 (`review`).

**Built.** Reviewed by the Decision Maker (delegated), 2026-12-27: accepted, with small fixes that are in.
`euc_lighting_bake`: `src/cell.rs` (`interior_scene`, `CellBaker::bake_interior`,
`bake_interiors`), `src/cell_payloads.rs` (`baked_interior_payloads`), `src/command.rs`,
`src/agent_tool.rs`. `euc_world_render`: `src/baked_lighting.rs` (one map of places, a cell or an
interior), `src/statics.rs` (`interior_instance`). Tests as above.
- A sealed room's probe holds at most 0.5% of the open one's, and a streamed room's HDR frame is bit for
  bit the one with its atlas and receivers placed by hand.
- `gather` reads a cell's lights for a room it hosts even when the cell's own content is out of reach; its
  meshes only when they are in reach, as before.
- Run: all tests of `euc_lighting_bake` (with `tools`) and `euc_world_render` (lavapipe), `euc_engine_mcp`'s
  `lighting` and `contract`, `euc_verify`'s `surface_contract` and `doc_freshness`, rustdoc and clippy on
  the changed crates, `xtask check-deps`, `check-server`, `check-settings` and `check-plan`. No golden
  moved. `xtask ci` was not run for this WP alone.

**Still open:**
- Done, a room has probes of its own: LGT-67.
- Done for worlds the two commands cook: LGT-66.
- Moving a chair retraces the probes of every cell within the margin, and their lightmaps, not the room's
  alone, because they share the light.
- A room hosted above the leaf level gets probes only from leaf cells the manifest lists (LGT-22's limit).
- A moving door's opening is baked open.
- A leaf cell given no height range has 0 to 0 in the manifest, which cannot be told from flat ground at 0,
  so with a room at 500 m its probes cover 0 to 504 m at the widest spacing, and past about 1,020 m the bake
  is refused as over its budget. The world cook gives cells their range since LGT-66.
- Real-GPU run and real content: VER-23.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) ("Interiors and portals");
[lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Baked fallback").

### WPART-48 Cell deadlines that can be met

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-47 | review |

**Goal.** Filed by `reviews/p5/batch3-ruling.md` (point 3). A cell first reached at a look-ahead
sample is due at the sample before, which for a slow source is now, so it always misses. A cell's
deadline is when its source is predicted to bring it inside the load radius: a disk in time meets
it and a slow one misses it. The streaming gates hold the time-to-need row: 99.5% target, 98% hard.

**Read first.** `reviews/p5/batch3-ruling.md` (point 3); WPART-47's `Built`; `euc_world`'s
`planner.rs` (`lookahead_samples`, `plan`, `visit`) and `partition.rs` (`observe`);
`euc_verify_bots/src/streaming.rs` (`check`, `StreamLimits`).

**Change.** `euc_world`: `src/planner.rs`, `src/partition.rs`, `src/stats.rs`, `tests/runtime.rs`,
`tests/interiors.rs`. `euc_verify_bots`: `src/streaming.rs`, `tests/streaming.rs`. Docs:
Implementation status here and in verification's spec, `progress.md`.

**API.** `StreamLimits::min_deadline_hit_ratio` (0.995 target, 0.98 hard; a limits file without it
takes the target); `StreamReport::cell_deadlines() -> (u64, u64)` and
`cell_deadline_hit_ratio() -> f64`. No field of a report or of `StreamingStats` is added.

**Steps.**
1. The planner keeps, for each cell want not judged yet, the earliest tick a source was predicted
   to bring the cell inside its load radius: 0 ticks on for a cell inside it now, else the crossing
   between the sample before and the first one in reach, found on the motion model itself.
2. A host wanted for an interior takes the tick a source reaches that interior's activate radius,
   or its own crossing if that is sooner.
3. When the cell becomes `Active` the want is judged against that tick, once. A want let go first
   is not judged; one that no source made has no deadline.
4. `check` holds the cells' share and the interiors' share to the ratio, each on its own.
5. Find why a case is still under the row, and fix the planner.

IO due ticks and the order of work do not change.

**Tests.** `euc_world/src/planner.rs`:
`the_time_to_reach_a_cell_is_when_the_motion_brings_it_into_range` (launch, braking, a turning
aircraft, scripted). `tests/runtime.rs`:
`a_slow_sources_cells_are_due_when_it_brings_them_into_range` (6, 230 and 250 ticks a read against
4 s of look-ahead), `each_cell_want_is_judged_once_and_a_live_cell_has_no_deadline`,
`a_source_that_speeds_up_brings_the_cell_deadline_forward`,
`a_row_of_cells_exactly_at_the_radius_is_seen_ahead_of_from_either_side`. `tests/interiors.rs`: the
host's deadline in the WPART-47 tests. `euc_verify_bots/tests/streaming.rs`: every case against the
limits, and `the_gates_fail_when_streaming_is_made_worse` with two slow disks that break the row by
name and a report whose cells must not hide its interiors.

**Settings.** None.

**Done when.** `cargo test -p euc_world -p euc_world_cook -p euc_verify_bots`; the ignored
full-length test in release; `cargo run -p xtask -- ci`.

**Review.** The limits are the row's, not a run's. No due tick given to the streamer changes.

**Built (review).** As the text. Provisional on: WPART-47 (review). Choices made here:

- *Cells without content are not judged.* A cell that carries only proxies has nothing of its own
  to read (the HLOD runtime reads the proxy), and the row counts requests; pop-ins leave the same
  cells out. Before, they were in the ratio: `teleport_random` judged 1,321 of them, all late, and
  the drives counted them as met.
- *A pinned region.* A cell that only a pin wants has no deadline. One that a source also needs has.
- *Still active.* A cell wanted again before it went down is there already, and is not judged.
- *Failures.* A cell that never becomes active is in `cells_failed`, as before.
- *The planner fault.* With deadlines judged right, `drive_300` at full length still missed 31 of
  3,274 (99.05%: inside the hard limit, under the target). On its last row the car runs exactly
  384 m from a row of cells. `GridDesc::cell_range` gives a cell its lower edges and not its upper
  ones, so look-ahead did not find that row and it was asked for only once in range, by the keep
  radius's wider box; the pop-in count used the same box and did not see it either. Both boxes now
  reach 1 mm further, and the distance decides. A row on the other side was always found.

**Measured.** Full length, release, 4-core cloud container. Cell deadlines met of all judged, and
interiors':

| Case | Cells | Interiors |
|---|---|---|
| `drive_300` | 3,277 of 3,277 | none |
| `fly_500` | 5,232 of 5,232 | none |
| `circuit` | 1,014 of 1,014 | none |
| `interior_hop` | 76 of 76 | 272 of 272 |
| `teleport_random` | none: every content cell comes with the pin | none |

No case has a pop-in or a hole. Look-ahead off, or a read as long as the look-ahead (4 s), at
300 km/h breaks the hard limit.

Still open:
- A want let go before its cell is active is not judged, late or not, and a late proxy has no
  measure of its own: WPART-49.
- `teleport_random` has no deadline to judge; what a teleport waits is its own row.
- `xtask ci` was not run for this WP.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (Performance budgets, Testing); WPART-47.

### WPART-49 Late proxies and abandoned wants

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | WPART-48 | review |

**Goal.** Filed by `reviews/p5/batch4-ruling.md` (point 3). Two misses get a measure: a proxy in range
that is not resident, teleports included, held to the HLOD gap row (0, hard 0), and a want let go
after its deadline has passed. A proxy exactly at its radius is found on either side of the source.

**Read first.** `reviews/p5/batch4-ruling.md` (point 3); WPART-48's `Built`; `euc_world`'s
`hlod_runtime.rs` (`find_in_range`, `load_and_drop`, `select`), `planner.rs` (`lookahead_samples`,
the release steps of `plan` and `plan_interiors`) and `partition.rs` (`update_with_sources`,
`is_region_ready`); `euc_verify_bots/src/streaming.rs` (`check`, `StreamLimits`).

**Change.** `euc_world`: `src/hlod_runtime.rs`, `src/planner.rs`, `src/partition.rs`, `src/stats.rs`,
`tests/late_proxies.rs` (new), `tests/runtime.rs`, `tests/interiors.rs`. `euc_verify_bots`:
`src/streaming.rs`, `tests/streaming.rs`. Docs: Implementation status here and in verification's
spec, `progress.md`.

**API.** `HlodCounters::{late_proxy_ticks, late_proxy_events}`, `HlodRuntime::late_proxies()`;
`PlanStats::let_go_late`, `InteriorPlanStats::let_go_late`; `StreamingStats::{late_proxies_now,
late_proxy_ticks, late_proxy_events}` and the metric `euc.world.late_proxy`; `StreamReport::{
late_proxy_ticks, late_proxy_events}`, `StreamLimits::max_late_proxy_ticks` (0 in both columns, and in
a limits file without it). `HlodRuntime::update` keeps its signature and reads nothing ahead.

**Steps.**
1. *Late proxies.* Each tick, count every proxy within its level's radius of a source that is not
   resident, whatever else stands in for its region.
2. *Abandoned wants.* A want, of a cell or an interior, let go before it was judged is a miss when the
   tick it was needed by has passed. One let go on that tick or before is not judged.
3. *The edge.* The proxy search box reaches `EDGE_PAD_M` further; the distance decides.
4. *Gate.* `check` holds late proxies to the hole row. Abandoned wants are in the cells' and the
   interiors' deadlines, which it holds already.
5. Fix what the measures show, where that is small.

**Tests.** `tests/late_proxies.rs`: `a_proxy_exactly_at_its_radius_is_found_on_either_side`,
`proxies_are_read_ahead_of_a_moving_source_and_round_turns`,
`a_turn_finds_the_proxies_beside_the_road_there`,
`a_cut_finds_its_proxies_there_and_none_of_those_between`, `late_proxies_are_counted_and_published`,
`a_pinned_region_is_ready_with_the_proxies_a_source_in_it_has_in_range`,
`a_proxy_that_fails_to_load_does_not_hold_a_region_back`,
`memory_pressure_halts_the_look_ahead_for_proxies`. `tests/runtime.rs`:
`a_cell_want_let_go_is_a_miss_only_once_its_deadline_has_passed`,
`the_tick_a_want_is_due_is_not_past_its_deadline`, and the let-go steps of
`each_cell_want_is_judged_once_and_a_live_cell_has_no_deadline`. `tests/interiors.rs`: the same in
`each_interior_want_is_judged_once`. `euc_verify_bots/tests/streaming.rs`: every case against the
limits, and `drive_300_blind` breaks the new one by name.

**Settings.** None. Proxies are read as far ahead as cells are (`world.lookahead_s`,
`world.lookahead_air_s`).

**Done when.** `cargo test -p euc_world -p euc_world_cook -p euc_verify_bots`; the ignored
full-length test in release; `cargo run -p xtask -- ci`.

**Review.** The limit is the row's, 0 and 0. Nothing in range is left out of the count.

**Built (review).** As the text. Provisional on: WPART-48 (review). The new count showed a fault:
the HLOD runtime asked for a proxy only once it was in range, so with a disk that takes any time every
proxy was late. No hole came of it, because a coarser proxy stood in. Fixed here:

- *Look-ahead.* `WorldPartition` has the runtime read the proxies in range at each of a source's
  look-ahead samples, as the planner does cells. They are shown, and content is held for them, only
  once they are in range.
- *Turns.* It also reads what the source could reach in 1 s at its speed whichever way it went.
  Without that, 8 proxies in `drive_300` and 5 in `fly_500` were late, each just after one of the
  routes' instant right-angled turns.
- *Pins.* A pinned region's proxies, those a source anywhere in it would have in range, are read with
  its cells and kept while it is pinned. `is_region_ready` waits for them too, for bounds inside a
  pinned region. A proxy whose read has failed is not waited for.
- *Pressure.* At Hard and above look-ahead asks for no new proxy, as for cells.

Choices made here:

- *Every proxy in range counts,* also one that live cells or a coarser proxy cover: the ruling asks for
  the proxies in range, and one that fails to load counts on every tick.
- *A want let go on its due tick* is not judged: the deadline has not passed.
- *A cell that fails* never becomes active, so its want is a miss once it is let go late. It is in
  `cells_failed` as before.
- *An older test changed.* `each_cell_want_is_judged_once_and_a_live_cell_has_no_deadline` let go of
  cells that were due at once and expected no judgement; they are misses now.

**Measured.** Full length, release, 4-core cloud container. Proxies late, as times and proxy-ticks:

| Case | Before the fix | After |
|---|---|---|
| `drive_300` | 3,512 (35,540) | 0 |
| `fly_500` | 2,544 (25,788) | 0 |
| `teleport_random` | 4,815 (48,796) | 0 |
| `circuit` | 1,207 (12,249) | 0 |
| `interior_hop` | 0 | 0 |

No want was let go late in any case, before or after, and every deadline is still met: 3,275, 5,232
and 1,014 cells, and 76 cells and 272 interiors in `interior_hop`. No case has a pop-in or a hole, and
the longest teleport wait is still 15 ticks. `drive_300` had 3,277 cells before: proxies come sooner,
so released cells are held for less time. World partition's update costs 6.3% more
instructions on `bench_partition_update`'s run (callgrind, whole run: 2.948 G to 3.135 G), which holds
the proxies of two places while a teleport waits; that bench has no baseline row.

Still open:
- A want past its deadline and not let go when a case ends is not judged. Its cell is a pop-in by then
  if the source has it in range.
- Proxy reads carry no due tick, ahead of time or not, so a disk that orders by deadline reads them
  after the cells: WPART-50 (review).
- A cinematic's source that waits on `is_region_ready` without a pin (`euc_narrative`) does not wait
  for proxies: WPART-50 (review).
- `xtask ci` was not run for this WP.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (Performance budgets); WPART-48.

### WPART-50 Proxy reads with a due tick and a byte count

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | WPART-49 | review |

**Goal.** Filed by `reviews/p5/batch5-ruling.md`. Look-ahead proxy reads carry the tick they are
needed by. `StreamingStats` reports the proxy bytes resident and in flight, and the teleport case
records its peak against the resident payload row. A cinematic that waits without a pin gets its
proxies too. It comes before `world.hlod_atlas_px` ships above 0 (WPART-45): at 512 px an atlas adds
about 1 MB a proxy.

**Change.** `euc_world`: `src/hlod_runtime.rs`, `src/planner.rs` (when a source comes within a
distance, or could turn to it), `src/partition.rs`, `src/stats.rs`. `euc_world_cook`:
`world_stats` gives the two counts. `euc_verify_bots`: `src/streaming.rs`.

**API.**

```rust
pub struct StreamingStats { /* + */ pub proxy_resident_bytes: u64, pub proxy_in_flight_bytes: u64 }
impl HlodRuntime { pub fn resident_bytes(&self) -> u64; pub fn in_flight_bytes(&self) -> u64; }
// Gauges: euc.world.proxy_resident_bytes, euc.world.proxy_inflight_bytes
pub struct StreamReport { /* + */ pub peak_resident_proxies: u32, pub peak_proxy_resident_bytes: u64,
                          pub peak_proxy_in_flight_bytes: u64 }
pub struct StreamLimits { /* + */ pub max_proxy_resident_bytes: u64 } // 6 GB target, 8 GB hard
```

**Steps.**
1. A read ahead is due at the earlier of two ticks: when its source's own motion model brings the
   proxy into range, and when the source could be there had it turned straight to it. One in range
   already is due a tick from now, so after the cells needed now. One only a pin asks for has no due
   tick.
2. Bytes are counted by proxy, mesh, descriptor and atlas together: in flight from the request until
   the read ends, resident while held.
3. `is_region_ready` also asks for the proxies in range of a source in the region, or of one of its
   scripted look-ahead samples. A proxy whose read failed, or that memory pressure keeps from being
   read, is not waited for.

**Tests.** `tests/late_proxies.rs`: `a_proxy_read_ahead_is_due_when_the_source_brings_it_into_range`,
`a_turn_margin_read_is_due_when_the_source_could_be_there`,
`a_proxy_in_range_is_due_after_the_cells_needed_now_and_a_pinned_one_at_no_tick`,
`the_bytes_of_proxies_are_counted_in_flight_and_resident`,
`a_cinematic_that_waits_without_a_pin_waits_for_its_proxies`,
`a_cinematic_does_not_wait_for_what_nothing_reads_or_has_failed`. The streaming cases check their
proxy bytes against the row.

**Settings.** None.

**Done when.** `cargo test -p euc_world -p euc_verify_bots -p euc_world_cook`; the streaming cases at
full length in release.

**Built (review).** As above. Provisional on: WPART-49 (`review`).

**Measured.** Full length, release, 4-core cloud container. Peaks:

| Case | Proxies resident | Their bytes | Bytes in flight |
|---|---|---|---|
| `drive_300` | 878 | 1,798,144 | 56,160 |
| `fly_500` | 1,055 | 2,160,640 | 362,880 |
| `teleport_random` | 1,104 | 2,260,992 | 1,045,440 |
| `circuit` | 868 | 1,777,664 | 38,880 |
| `interior_hop` | 84 | 172,032 | 0 |

The generated proxies are about 2 KB each. At about 1.1 MB with a 512 px atlas, the teleport's 1,104
would be about 1.2 GB, a fifth of the 6 GB row; WPART-45 (review) works it out from its atlases' size. No case has a
late proxy or a missed deadline, and the longest teleport wait is still 15 ticks.

Still open:
- The row is for every payload; the check holds proxies alone to it, since the bots' disk is scripted
  and keeps no residency report.
- `xtask ci` was not run for this WP alone.

**Spec.** [world-partition.md](../../modules/world/world-partition.md) (Performance budgets); WPART-49.

### WPART-51 An object of a world file casts a shadow

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | LGT-72 | review |

**Scope.** Outline, filed by `reviews/lgt72-review.md`. In a world file an object casts a shadow only with `flags: 1`,
but the light bake counts every object. A room made without the flag lets a lamp or the sun through its walls while
the game runs. Decided: `flags` is 1 (`FLAG_CAST_SHADOW`) when it is left out; `flags: 0` turns the shadow off. To do:
the default in `world_command.rs` and its text; the tests and goldens that cook a world without the field; the guide's
line on `flags`; and a line in the change notes that says that a world must be cooked again and what it then draws. To
settle: whether the ground, as a very large caster, costs the shadow maps anything that shows; measure it.

**Built.** `flags` of a world file's object defaults to 1; `flags: 0` turns the shadow off, and a value of one's own
replaces the 1. The command's text, the guide and the world partition spec say so, and that a world has to be cooked
again and then draws shadows that it did not. `a_world_files_interiors_and_portals_are_cooked` has an object of each
kind (it fails with the old default), and the gate rooms of LGT-72 and LGT-73 no longer write the field. No golden cooks
a world file without it. Review: `reviews/wpart51-review.md`.

The ground as a caster, measured with 64 tiles of 32 m under 100 boxes, flat and tilted by 0.15, the sun low and high
(480 by 320, lavapipe, a debug build): at most 23 of 153,600 pixels differ by 1 % or more, at most one by 10 %, none is
half as bright. So the ground does not shade itself. The shadow passes take 16 ms instead of 9 under a low sun and 24
instead of 8 under a high one; that is a processor filling the maps, and no real graphics card has timed it. A world of
flat ground with nothing below it can set `flags: 0` on its tiles.

## Module rules for implementers

1. Nothing blocks the main thread on IO or decode.
2. A visible cell never unloads before its HLOD is resident.
3. Streaming changes the ECS only through commands at sync points, inside the activation budget.
4. Authoritative positions are `f64`; `f32` local positions stay in the client process.
5. `euc_world` never names another crate's payload type.
6. The planner is O(sources × cells in radius), never O(world cells).
