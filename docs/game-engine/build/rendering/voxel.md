# Voxel build spec (`euc_voxel`)

| | |
|---|---|
| Module spec | [rendering/voxel.md](../../modules/rendering/voxel.md) |
| Crates | `euc_voxel` (L3), `euc_voxel_data` (L1, shared, VOX-08a), `euc_voxel_bake` (L3, tool side) |
| Level now | v1, with run-time edits and chunked rebuilds (VOX-05), chunk LODs (VOX-07), texel edits (VOX-09) and the bake processor (VOX-06) in review |
| Next level | v2: replicated edits (VOX-08a to VOX-08e, P4m; VOX-08a to VOX-08c in review), the bake processor (VOX-06), the agent surface (VOX-10) |
| Checked against | `main` at `24aa012` |

## Where the code stands

- `HeightField` (`from_fn`, `from_cells`, `from_alpha`), `heightfield_mesh` (greedy tops, merged
  walls, closed bottoms), `UvMap`, `pixel_material`/`pixel_instance`, `ObliqueBox`, `sprite_mesh`,
  `SpriteFrames`, `upload`/`VoxelGeometry`, `append`. A 2D game's voxel view was built on it.
  Faces of one plane share vertices where their UVs agree, and `voxel.merge_faces` is read
  (VOX-01, done); on blocky ground that cuts a merged mesh's vertices by about a tenth.
  `Atlas::pack` and `pack_within` pack padded images into one texture with a `UvMap` each
  (VOX-02, done).
  `TileAnimator` swaps animated tiles' atlas images frame by frame and returns only the changed
  rectangles, which `Atlas::upload_rects` writes into the texture; `FigureParams` reads
  `voxel.figure_depth` (VOX-04, done).
  `VoxelLod` builds 2x2 and 4x4 block LODs (dominant height, averaged colour) and `upload_lods`
  registers them as the renderer's mesh LODs (VOX-03, done).
  `VoxelChunks` cuts a field into chunks that `VoxelEdit`s change and that mesh again a budgeted
  number a frame, nearest first; `encode_edits` gives an edit list one byte encoding,
  `ChunkEdits` holds a chunk's edits for cell deltas and saves, and `ChunkGeometries` swaps
  rebuilt meshes in the renderer (VOX-05, done).
  `VoxelChunks::with_lods` gives each chunk coarse levels that close on their own, so neighbours
  at any two levels show no crack; `rebuild_lods` rebuilds every level of a chunk in one frame,
  charged every level's columns, and writes the levels' texels into the atlas;
  `ChunkGeometries::replace_lods` uploads them as one geometry (VOX-07, review).
  `EditOp::Paint` and `EditOp::Blend` change the texels the chunks hold (`with_texels`) with
  their base beside the heights', persisting in `ChunkEdits`; a painted chunk rewrites its fine
  texels and every level's averages without meshing, and `MVED` version 2 holds texel ops while
  height-only lists keep version 1 (VOX-09, done).
  `euc_voxel_bake` bakes a `.voxbake.ron` (an image and its heights) in the cook into a
  `.voxbaked` file (`BakedVoxels`, `MVXB`): every chunk's levels and their atlas, which a game
  loads with no meshing as live chunks (VOX-06, review).
  The data model (height fields, chunks, edits and their encoding) is in `euc_voxel_data`, a
  shared crate a dedicated server links, re-exported by `euc_voxel`, whose meshing is the
  `ChunkMeshing` trait (VOX-08a, review).
  `VoxelChunks::apply_within` applies an edit's slice inside a region, a region's chunk edits
  encode as `MVCE` (`encode_chunk_edits`, `decode_chunk_edits`, a region-bounded decoder for
  bytes from the network), a catch-up loads with `load_region_edits`, and `region_base_hash`
  is a region's fixed FNV-1a-64 base hash; the edit types derive `Reflect` (VOX-08b, done).
  `euc_voxel_net` (L4, shared) replicates edits: a client's request is validated, applied and
  sent as ordered per-region batches to every client a region reaches, paced by bytes (VOX-08d,
  done); a client that missed a region's batches gets it as one snapshot, paged under its own
  budget share, and resyncs on a gap, and the server and the follow are in every build
  (VOX-08e, done). The connection prune is one merge-walk a map, and the server warns once
  when its rates can overflow a client's catch-up buffer (VOX-13 and VOX-14, done).
  The `voxel_*` agent tools inspect, preview, bake and try edits on bake files and baked fields
  (VOX-10, done).
- **Missing:** a T-junction-free mesher whose rectangles share corners, other facades.

v2 has no phase. VOX-05 to VOX-07, VOX-09 and VOX-10 sit under P4 and VOX-08a to VOX-08e and VOX-12 to VOX-14 under P4m.

## Work packages

### VOX-01 Shared vertices

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** `heightfield_mesh` emits indexed meshes with vertices shared between faces of the same
plane and UV continuity, cutting a route's vertex count by about four.

**Read first.** `src/mesh.rs`.

**Tests.** Existing watertight and volume tests pass; `shared_mesh_has_fewer_vertices` (ratio checked
on a generated field); `uvs_unchanged_by_sharing` (every face samples the same texels).

**Settings.** `voxel.merge_faces` live (off keeps the old output).

**Done when.** `cargo test -p euc_voxel`; `cargo run -p xtask -- ci`.

**Review.** Output deterministic and sorted.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-b.md` B8; record `reviews/done-sweep/VOX-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### VOX-02 Texture atlas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** Several images pack into one atlas with padding, and `UvMap` places a field in its atlas
rectangle, so a map and its neighbours share one material and draw in fewer calls.

**API.** `pub struct Atlas { .. } impl Atlas { pub fn pack(images: &[PixelImage]) -> Result<(Atlas, Vec<UvMap>), VoxelError>; }`

**Tests.** `atlas_rects_do_not_overlap`, `padding_prevents_bleed` (nearest sampling at rect edges).

**Done when.** `cargo test -p euc_voxel`; `cargo run -p xtask -- ci`.

**Review.** Atlas size within the device's max texture size; error otherwise.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-b.md` B9; record `reviews/done-sweep/VOX-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### VOX-03 Distance LODs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | VOX-01 | done |

**Goal.** Far areas use a coarser mesh (2x2 and 4x4 pixel blocks with the dominant height and an
averaged texel), registered with the renderer's mesh LODs.

**Tests.** `lod_mesh_is_watertight`, `lod_vertex_ratio`.

**Done when.** `cargo test -p euc_voxel`; `cargo run -p xtask -- ci`.

**Review.** After VOX-01 to VOX-03, a game that builds map meshes needs no meshing code of its own.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-b.md` B5 (sample, passed); record `reviews/done-sweep/VOX-03.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### VOX-04 Animated tiles in 3D and figure depth

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | VOX-02 | done |

**Goal.** Animated tiles (water, flowers) animate in the 3D view by updating their atlas rectangles,
and `voxel.figure_depth` sets sprite figure depth.

**Tests.** `animated_tile_updates_texels`; settings test.

**Settings.** `voxel.figure_depth` live.

**Done when.** `cargo test -p euc_voxel`; `cargo run -p xtask -- ci`.

**Review.** Updates only the changed rectangles.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-b.md` B8 (sample, passed); record `reviews/done-sweep/VOX-04.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### VOX-05 Run-time edits and chunked rebuilds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | VOX-03 | done |

**Goal.** A game changes a height field while it runs (digs a hole, raises a wall, fills a
ditch) with plain edit commands, and only the chunks an edit touched are meshed again, a few
per frame within a budget, nearest the player first. The same list of edits gives the same
heights, the same chunk bytes and the same meshes on every platform. An edit is a small value
with one byte encoding, so a game's save, a replay or (in P4m) the networking layer can carry
it. A chunk's edits read back as a reflected value, so a voxel world placed in world
partition's cells keeps them through its cell deltas (WPART-13) and saves (GAME-45) with no
voxel-specific code in either.

**Read first.** Module spec: Implementation status, What to build item 6, Evolution path.
This crate's `src/lib.rs` (`HeightField`, `VoxelParams`, `upload`), `src/mesh.rs` (the
rectangles, the walls and which pixels they read, `weld`), `src/lod.rs`. World-partition build
spec WPART-13 (the delta is a diff of reflected components against what activation wrote;
`always_persist`), and GAME-45 in the gameplay-framework build spec. `euc_reflect`'s derive
(`#[reflect(path = ...)]` pins a persisted type's name, ECS-22). Renderer: `MeshPool::upload`,
`single`, `remove_geometry`, `GpuScene::set_geometry`. `docs/game-engine/settings.md`.

**Change.** `euc_voxel` only:
- `src/mesh.rs`: the mesher meshes a window of the field (a chunk), reading the pixels around
  it, with positions relative to the window's corner. `heightfield_mesh` is the window that is
  the whole field, and its output does not change.
- `src/chunk.rs` (new): `ChunkCoord`, `ChunkParams`, `VoxelChunks` (the field cut into square
  chunks, the dirty set, the rebuild queue, each chunk's edits against its base), `ChunkEdits`
  (the reflected, persisted form), `ChunkGeometries` (the rebuilt meshes in the renderer).
- `src/edit.rs` (new): `VoxelEdit`, `EditShape`, `EditOp`, `EditReceipt`, the `MVED` edit-list
  encoding.
- `tests/chunks.rs`, `tests/persist.rs`, `tests/bench_rebuild.rs` (new); dev-dependencies on
  `euc_world`, `euc_world_cook`, `euc_ecs`, `euc_asset_db`, `euc_math` and
  `euc_verify_harness` for them (dev-dependencies are not layer edges).
- `voxel.settings.ron`: `voxel.chunk_size`, `voxel.rebuild_columns`. The module spec's
  Implementation status, a Performance budgets section, and `verify/baselines` for its rows.

`euc_world`, `euc_gameplay`, the renderer and the networking crates are not changed.

**API.**

```rust
pub const CHUNK_SIZE: &str = "voxel.chunk_size";
pub const REBUILD_COLUMNS: &str = "voxel.rebuild_columns";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChunkCoord { pub y: u32, pub x: u32 }            // ordered row by row

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkParams { pub chunk_size: u32, pub rebuild_columns: u32 }
impl Default for ChunkParams { /* 32, 4096 */ }
impl ChunkParams { pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool; }

pub enum EditShape { Pixel { x: u32, y: u32 }, Rect { rect: [u32; 4] },
                     Disc { centre: [u32; 2], radius: u32 } }
pub enum EditOp { Set(Option<u16>), Raise(i16) }
pub struct VoxelEdit { pub shape: EditShape, pub op: EditOp }
impl VoxelEdit { pub fn encode(&self, out: &mut Vec<u8>); }
pub fn encode_edits(edits: &[VoxelEdit]) -> Vec<u8>;
pub fn decode_edits(bytes: &[u8]) -> Result<Vec<VoxelEdit>, VoxelError>;   // never panics
pub struct EditReceipt { pub changed: u32, pub dirtied: u32 }

pub struct VoxelChunks { /* field, chunk size, dirty set, edits by chunk */ }
impl VoxelChunks {
    pub fn new(field: HeightField, chunk_size: u32) -> Result<Self, VoxelError>; // all dirty
    pub fn field(&self) -> &HeightField;
    pub fn chunk_size(&self) -> u32;
    pub fn chunk_counts(&self) -> [u32; 2];
    pub fn chunk_rect(&self, chunk: ChunkCoord) -> Option<[u32; 4]>;
    pub fn chunk_of(&self, x: u32, y: u32) -> Option<ChunkCoord>;
    pub fn apply(&mut self, edit: &VoxelEdit) -> EditReceipt;
    pub fn is_dirty(&self, chunk: ChunkCoord) -> bool;
    pub fn dirty_count(&self) -> usize;
    pub fn mark_dirty(&mut self, chunk: ChunkCoord);
    pub fn next_rebuilds(&mut self, columns: u32, focus: Option<[u32; 2]>) -> Vec<ChunkCoord>;
    pub fn chunk_mesh(&self, chunk: ChunkCoord, uv: &UvMap, params: &VoxelParams)
        -> Result<MeshData, VoxelError>;
    pub fn rebuild(&mut self, columns: u32, focus: Option<[u32; 2]>, uv: &UvMap,
        params: &VoxelParams) -> Result<Vec<(ChunkCoord, MeshData)>, VoxelError>;
    pub fn chunk_bytes(&self, chunk: ChunkCoord) -> Vec<u8>;
    pub fn chunk_edits(&self, chunk: ChunkCoord) -> ChunkEdits;
    pub fn edited_chunks(&self) -> impl Iterator<Item = ChunkCoord> + '_;
    pub fn load_chunk_edits(&mut self, edits: &ChunkEdits) -> Result<EditReceipt, VoxelError>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Reflect)]
#[reflect(path = "euc_voxel::ChunkEdits")]
pub struct ChunkEdits { pub chunk: [i32; 2], pub columns: Vec<[i32; 2]> }

pub struct ChunkGeometries { /* chunk -> VoxelGeometry */ }
pub struct ChunkSwap { pub chunk: ChunkCoord, pub geometry: Option<GeometryId>,
                       pub retired: Option<VoxelGeometry> }
impl ChunkGeometries {
    pub fn new() -> Self;
    pub fn get(&self, chunk: ChunkCoord) -> Option<GeometryId>;
    pub fn replace(&mut self, renderer: &mut Renderer, chunk: ChunkCoord, mesh: &MeshData)
        -> Result<ChunkSwap, VoxelError>;
    pub fn remove_all(&mut self, renderer: &mut Renderer);
}
```

**Steps.**
1. Window meshing. Each chunk meshes its own tops (and bottoms) and owns the walls on the
   edges at its west and north sides and inside it; the chunks on the field's east and south
   borders also own the edges there. A wall reads the pixels on both sides of its edge, so a
   chunk reads one pixel past its west and north sides. Every edge of the field has one owner,
   so the chunk meshes together close exactly as the whole mesh does, and greedy rectangles
   and wall runs stop at chunk sides. Positions are relative to the chunk's corner (a chunk is
   drawn at `corner * voxel_size`), so big fields keep `f32` precision; UVs are the field's.
2. Edits are integers only. A shape is clipped to the field; `Set` writes a height or a hole,
   `Raise` adds a signed step count to columns, saturating at 0 and 65,535, and leaves holes.
   An edit outside the field changes nothing and is not an error. A changed pixel dirties its
   chunk and the chunks that own its east and south edges.
3. The rebuild queue. `next_rebuilds` takes dirty chunks nearest `focus` (squared distance in
   pixels from the chunk's centre, then row, then column) until their pixel area passes
   `columns`; at least one chunk is always taken, so the queue always drains. The budget is in
   columns meshed, not time, so which chunks rebuild in a frame is the same on every machine;
   the bench gives the time a column costs. `voxel.rebuild_columns` sets it.
4. The encoding: `MVED`, a version (`u16`, 1), the count (`u32`) and each edit as a tag byte
   and fixed little-endian fields. `decode_edits` refuses an unknown version or tag, a hole
   flag other than 0 or 1, a count the bytes cannot hold, and trailing bytes; it never panics.
5. Edits against the base. For each edited pixel the chunk keeps what the field held before
   its first edit; a pixel put back to that leaves the list. `chunk_edits` is that list as
   `[local index, height or -1]`, ascending, so the same state gives the same value whatever
   order the edits were made in. `load_chunk_edits` first puts the chunk back to its base,
   then writes the list, so loading it twice is loading it once.
6. Persistence. A game that places its voxel world in cells gives the entity that owns a chunk
   a component holding its `ChunkEdits` (cooked empty), copies `chunk_edits` into it after
   edits, and calls `load_chunk_edits` when the cell activates. The cell delta holds the
   patch from empty to the list, and the save holds the delta: nothing voxel-specific is added
   to `euc_world` or `euc_gameplay`.
7. The renderer side. `ChunkGeometries::replace` uploads a rebuilt chunk's mesh as a new
   geometry and returns the one it replaces; the game points the chunk's instance at the new
   geometry (`GpuScene::set_geometry`, or spawns or despawns it when the chunk gains or loses
   its mesh) and then frees the retired one, so no frame draws a freed mesh. An empty mesh
   leaves the chunk with no geometry.

**Tests.** `tests/chunks.rs`: `whole_field_mesh_is_unchanged_by_windowing` (a golden hash of
`heightfield_mesh`'s bytes taken before the change), `chunk_quads_are_the_whole_fields_quads`
(per-pixel faces: the chunks' quads, moved to their corners, are exactly the whole mesh's),
`merged_chunks_are_watertight_and_hold_the_whole_volume`,
`an_edit_dirties_its_chunk_and_the_owners_of_its_edges`,
`rebuilding_dirty_chunks_matches_meshing_from_scratch` (seeded edits, rebuilt chunk by chunk,
then compared with a fresh `VoxelChunks` of the edited field),
`the_rebuild_queue_keeps_its_budget_and_takes_the_nearest_first`,
`the_queue_always_drains`, `the_same_edits_give_the_same_bytes_and_meshes` (a golden hash of
every chunk's bytes and mesh after 500 seeded edits, so another platform must match it),
`edits_round_trip_through_bytes`, `damaged_edit_bytes_never_panic_the_reader` (every
truncation and 20,000 seeded damages), `raise_saturates_and_keeps_holes`,
`edits_outside_the_field_change_nothing`,
`chunk_edits_do_not_depend_on_the_order_of_the_edits`,
`loading_chunk_edits_twice_is_loading_them_once`, `an_edit_put_back_leaves_no_chunk_edits`,
the settings test. `tests/persist.rs` (real `euc_world` activation on `ScriptedIo`):
`voxel_edits_survive_cell_unload_and_reload`,
`voxel_edits_survive_a_save_into_a_fresh_world`, `an_unedited_voxel_cell_leaves_no_delta`.
A GPU test (skipped without an adapter): `chunk_geometries_swap_and_free`.

**Settings.** `voxel.chunk_size` (Int 8 to 256, default 32) and `voxel.rebuild_columns` (Int
64 to 1,048,576, default 4,096), both live through `ChunkParams::apply_setting`.

**Done when.** `cargo test -p euc_voxel`, the bench run in release, and
`cargo run -p xtask -- ci` pass.

**Review.** Nothing in the edit, queue or encoding path reads a clock, an unseeded RNG or a
hash map's order. The whole-field mesh is unchanged. `euc_voxel` gains no normal dependency.
The cost of a chunk rebuild is in the module spec's budgets, with a bench.

**Not in this package** (filed as their own): chunk LODs and texel edits (VOX-07, P4);
replicating edits and a server-side home for the voxel data (VOX-08, P4m; now VOX-08a for the
crate and VOX-08b to VOX-08e for replication).

**Built (review).** As above, in `euc_voxel` only (`src/chunk.rs`, `src/edit.rs`, the window
in `src/mesh.rs`, `tests/chunks.rs`, `tests/persist.rs`, `tests/gpu.rs`,
`tests/bench_rebuild.rs`). Every test named above passes, the GPU test on lavapipe; the two
golden hashes of `the_same_edits_give_the_same_bytes_and_meshes` were taken on x86-64 Linux.
The bench on a loaded four-core cloud container: about 0.9 ms for a frame's default budget
(four 32 × 32 chunks of about 1,000 quads each) and about 0.3 ms for one chunk.

Provisional on: the reference machine's bench samples (the budget rows were set from a cloud
container), and GAME-45's save wiring for the save half of persistence (the test encodes and
decodes the cell deltas as GAME-45 does, without `euc_gameplay`).

Choices, each made here:
- **Edits live with the chunks, not in a log.** `VoxelChunks` keeps, per chunk, what each
  edited pixel held before its first edit, so what is saved is bounded by the chunk's area,
  not by how long the player dug, and a pixel put back costs nothing. The edit list
  (`MVED`) is the separate, ordered form for replays and the network.
- **Persistence through a game component, not a voxel hook in `euc_world`.** WPART-13 already
  diffs reflected components against what activation wrote; a component holding the chunk's
  `ChunkEdits`, cooked empty, makes the delta the chunk's edits with no new code in
  `euc_world` or `euc_gameplay`. The type path is pinned (`euc_voxel::ChunkEdits`) because
  saves name it. The game owns the component, because `euc_voxel` has no ECS dependency.
- **The budget is in columns meshed, not milliseconds.** Which chunks rebuild in a frame is
  then the same on every machine (replays and tests see the same frames), and the bench turns
  columns into time for the budget rows. A game that wants a time budget scales
  `voxel.rebuild_columns` by its own measurement.
- **Chunk-local positions.** A chunk draws at its corner, so vertex positions stay small on a
  big field. Edge ownership (west and north sides, plus the field's east and south borders)
  gives every wall one owner, so chunks need no seam pass.
- **A faster weld hasher.** Weld's lookup map now uses a small multiply-rotate hasher: it is
  never iterated, so the output is unchanged (the whole-field goldens prove it), and it halved
  the rebuild cost. Not for untrusted input, which mesh vertices are not.
- **Integer-only edits with one encoding.** Discs are `dx² + dy² <= r²` in whole pixels, raises
  saturate in integers, and the reader refuses anything but the one encoding (seeded damage
  that still decodes re-encodes to the same bytes).
- **Shared crate deferred to VOX-08 (now VOX-08a).** A dedicated server cannot link
  `euc_voxel` (a client crate over the renderer). P4 is single-player, so the split waits for
  P4m, where it becomes a new crate with layer edges for a person to approve. The edit, chunk
  and encoding code already names no renderer type, so it moves as it is.

Still open:
- Carried to VOX-11 (delegated review, Decision Maker, 2026-11-28): `reviews/done-sweep/retro-689.md` S1, the chunk size in `ChunkEdits`; due before any game ships a release whose saves hold `ChunkEdits`.
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-28): VOX-05: the bench samples.
- Chunk LODs: an edited chunk has one LOD; VOX-03's LODs are for whole fields (VOX-07).
- Edits change heights only, not texels (VOX-07).
- Replication and a server-linkable crate (VOX-08, P4m; now VOX-08a to VOX-08e).
- Rebuilds run on the calling thread; a game with many edits a frame may want them on the job
  pool, which `VoxelChunks::chunk_mesh` (`&self`) already allows.

Person check (delegated, Decision Maker, 2026-11-28): met, `reviews/done-sweep/batch25-ruling.md` P5 to P7; the bench samples are carried to VER-20 (`reviews/done-sweep/batch26-ruling.md` #6):
- `euc_voxel` gains dev-dependencies on `euc_world`, `euc_world_cook`, `euc_ecs`,
  `euc_asset_db`, `euc_math` and `euc_verify_harness` for its tests; dev-dependencies are not
  layer edges, and no normal dependency or `layers.ron` entry changed.
- The two new settings and their ranges: `voxel.chunk_size` (8 to 256, default 32) and
  `voxel.rebuild_columns` (64 to 1,048,576, default 4,096).
- The budget rows (1 ms and 0.3 ms targets, 2 ms and 0.6 ms hard limits) want samples from
  the reference machine.
- The board was not updated: the `eucalyptus` MCP server does not connect in these
  containers.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch26-ruling.md` #6, with its person checks decided in `reviews/done-sweep/batch25-ruling.md` P5 to P7; carries: the bench samples to VER-20, and VOX-11, due before any game ships saves holding `ChunkEdits` (C1); record `reviews/done-sweep/VOX-05.md`, on the ci at 488f5297 that batch 25 accepted (`ci-logs/done-sweep/main-ci-488f5297.log` and `-tail.log`; no file of its crates changed up to df3cce6e). Every dependency is `done`.

### VOX-06 Bake processor

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VOX-05, VOX-07, VOX-09, APIPE-04, APIPE-09, PROC-22 | done |

**Goal.** A voxel field is authored as a small bake file beside its image, and the ordinary cook
turns it into one baked file that a game loads with no meshing at all: every chunk's meshes at
every LOD level, the atlas that holds the field's texels and every level's averages, and the
heights, so the game can still edit, paint and persist the field at run time exactly as a field
it built itself (VOX-05, VOX-07, VOX-09). The bake is a Strict cook step: the same inputs give
the same bytes on every machine and every worker count, an unchanged bake is one cache read,
and the chunks are meshed in parallel on the cook's workers. The bake runs as one of the asset
pipeline's source generators (PROC-22), so a changed image or bake file re-bakes in every cook
and each baked version is recorded in the asset database with its provenance.

The agent surface the outline also held (`voxel.*` tools) is its own package, VOX-10: it lives in
the engine MCP crate, which is being changed elsewhere, and builds on what this package bakes.

**Read first.** Module spec: Implementation status (VOX-03 to VOX-09), What to build item 7,
Evolution path v2. This build spec: VOX-05, VOX-07 and VOX-09 (their Built paragraphs).
`euc_voxel`'s `src/chunk.rs` (chunks, dirty set, held texels), `src/chunk_lod.rs` (`chunk_lods`,
`ChunkLodAtlas`, `write_texels`), `src/atlas.rs` (`pack`, `write_region`), `src/edit.rs` (`MVED`,
the one-encoding reader this format copies). The step harness: `euc_ddc`'s `CookStep`,
`CookCtx::par_map`, `StepRunner::run` and `double_cook` (APIPE-09). The bake crates built the
same way: `euc_tilemap_cook` (`MapCooker`, a step keyed on its source files) and
`euc_procgen_bake` (`BakeGenerator`, the `SourceGenerator` of PROC-22, and its provenance
entries). `euc_asset_pipeline`'s `generate.rs` (`SourceGenerator`, `GenerateCtx`,
`GeneratedFile`) and `decode_pixel_texture`. `engine/layers.ron` (a new crate's row and peer edge).

**Change.**
- `euc_voxel` (`src/baked.rs`, new): `BakedVoxels`, the baked field, with its one byte encoding
  (`MVXB`) and a reader that never panics; `BakedVoxels::chunks` gives a `VoxelChunks` with
  nothing dirty, holding the baked texels, and `lod_atlas` the `ChunkLodAtlas` to edit it with;
  `bake_field` builds a `BakedVoxels` from a field and its image, with a hook to mesh the chunks
  in parallel. `euc_voxel` gains no dependency. `tests/baked.rs` (new).
- `euc_voxel_bake` (new crate, L3, tool side, never shipped): `VoxelBakeSpec` (the
  `.voxbake.ron` file), the cook step `euc.voxel.bake`, `VoxelBaker` (bake, double-cook) and
  `VoxelBakeGenerator` (the source generator). Dependencies: `euc_voxel` (a peer edge at L3),
  `euc_asset_pipeline` without default features, `euc_asset_db`, `euc_ddc`, `blake3`, `ron`,
  `serde`, `thiserror`, all already in the workspace. `tests/bake.rs`, `tests/cook.rs` (new).
- `engine/Cargo.toml` (member and workspace dependency), `engine/layers.ron` (the crate at L3 and
  the edge to `euc_voxel`; protected, a person check).
- The module spec's Implementation status, Crate(s) and Integration points; `progress.md`'s row.

The renderer, the asset pipeline, the asset database and the engine MCP crate are not changed.

**The baked file holds meshes, not just heights.** Meshing is most of what loading a voxel field
costs (VOX-05's bench: about 0.25 ms a 32-pixel chunk, so a 1,024 by 1,024 map is a quarter of a
second); the bake moves it to the cook, where it runs once and is cached. The heights and the
texels come along so a baked field is still a live field: the game builds `VoxelChunks` from it
in one copy, edits and paints it, and rebuilds only what it changes. The atlas is packed by the
bake (the field's image first, then one image per level), so the meshes' UVs are final and the
field is exactly one atlas image, as held texels need (VOX-09).

**API.**

```rust
// euc_voxel
pub const BAKED_MAGIC: [u8; 4] = *b"MVXB";
pub const BAKED_VERSION: u16 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct BakedVoxels {
    pub field: HeightField,
    pub chunk_size: u32,
    pub lod_levels: u32,
    pub params: VoxelParams,
    /// Image 0 is the field's texels; images 1..=lod_levels each level's averages.
    pub atlas: Atlas,
    /// Every chunk, row by row: its meshes and errors (texels and fine left empty: they are in
    /// the atlas).
    pub chunks: Vec<ChunkLods>,
}
impl BakedVoxels {
    pub fn encode(&self) -> Result<Vec<u8>, VoxelError>;
    pub fn decode(bytes: &[u8]) -> Result<Self, VoxelError>;      // never panics
    /// Chunks with levels and the baked texels held, nothing dirty: the meshes are these.
    pub fn chunks(&self) -> Result<VoxelChunks, VoxelError>;
    pub fn lod_atlas(&self, chunks: &VoxelChunks) -> Result<ChunkLodAtlas, VoxelError>;
}

/// Bakes `field` with `image` (its size) as its texels: packs the atlas, builds every chunk's
/// levels with `map` (which must return the results in input order; a serial map or a cook
/// step's `par_map`), and writes their texels in chunk order.
pub fn bake_field<M>(field: HeightField, image: &PixelImage<'_>, chunk_size: u32,
    lod_levels: u32, params: &VoxelParams, map: M) -> Result<BakedVoxels, VoxelError>
where M: FnOnce(&[ChunkCoord], &(dyn Fn(&ChunkCoord) -> Result<ChunkLods, VoxelError> + Sync))
    -> Vec<Result<ChunkLods, VoxelError>>;

// euc_voxel_bake
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoxelBakeSpec {
    pub name: String,                // the baked file is `<name>.voxbaked` beside the bake file
    pub image: String,               // content path of the colour image (PNG)
    pub heights: HeightSource,
    #[serde(default)] pub region: Option<[u32; 4]>,
    #[serde(default = ..)] pub voxel_size: f32,     // 1.0
    #[serde(default = ..)] pub step: f32,           // 1.0
    #[serde(default = ..)] pub bottom: bool,        // true
    #[serde(default = ..)] pub merge_faces: bool,   // true (voxel.merge_faces' default)
    #[serde(default = ..)] pub chunk_size: u32,     // 32 (voxel.chunk_size's default)
    #[serde(default = ..)] pub lod_levels: u32,     // 2 (voxel.chunk_lods' default)
}
pub enum HeightSource {
    /// `height` where the colour image is at least half opaque, holes elsewhere.
    Alpha { height: u16 },
    /// Each pixel's `channel` of a second image of the same size, times `scale`; a pixel whose
    /// value is `hole` (when given) is a hole.
    Map { image: String, channel: Channel, scale: u16, hole: Option<u8> },
}
pub enum Channel { R, G, B, A }

pub const BAKE_STEP: &str = "euc.voxel.bake";
pub const BAKE_STEP_VERSION: u32 = 1;
pub const BAKE_EXTENSION: &str = "voxbake.ron";
pub const BAKED_EXTENSION: &str = "voxbaked";
pub const BAKED_TYPE: &str = "euc.voxel.baked";
pub const GENERATOR_NAME: &str = "voxel.bake";

pub struct VoxelBaker<'a> { /* runner */ }
impl<'a> VoxelBaker<'a> {
    pub fn new(runner: &'a StepRunner) -> Self;
    pub fn bake(&self, spec: &VoxelBakeSpec, read: &dyn Fn(&str) -> Result<Vec<u8>, String>)
        -> Result<BakedFile, VoxelBakeError>;
    pub fn double_cook(&self, spec: &VoxelBakeSpec,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<bool, VoxelBakeError>;
}
pub struct BakedFile { pub bytes: Vec<u8>, pub key: CacheKey, pub cache_hit: bool,
                       pub warnings: Vec<String> }
pub struct VoxelBakeGenerator;   // impl SourceGenerator
```

**Steps.**
1. The format. `MVXB`, version 1, little-endian: flags (`bottom`, `merge_faces`; other bits
   zero), the field's width and height, chunk size, levels, voxel size and step (`f32` bits);
   the heights as `u16` each with a hole bit set per pixel (a hole's height is 0); the atlas
   (width, height, each image's rectangle, then its RGBA); then every chunk row by row: its level
   count and per level the error and the mesh (positions, normals, UVs as `f32`, indices as
   `u32`). The reader refuses a wrong magic or version, set reserved bits, a hole with a height,
   sizes the bytes cannot hold, a chunk count or level count other than the field's, an index
   past its mesh's vertices, a non-finite float, atlas rectangles outside the atlas or an image 0
   other than the field's size, and trailing bytes; seeded damage never panics it. A mesh with
   any other vertex stream (tangents, colours, skin) is refused by the writer: voxel meshes have
   none.
2. Building. `bake_field` makes `VoxelChunks::with_lods(field, size, levels).with_texels(image)`,
   packs `[image, level images]` with `Atlas::pack` (contents of the level images filled from
   the chunks after), builds the `ChunkLodAtlas`, maps every chunk through `chunk_lods` (which
   reads only) with the caller's map, then writes each chunk's texels into the atlas in chunk
   order and drops them from the chunks. Building is a pure function of the field, the image and
   the parameters, and the map only changes where each chunk is built, so any worker count gives
   the same bytes.
3. Loading. `BakedVoxels::chunks` gives `VoxelChunks::with_lods` holding the texels of atlas
   image 0, with nothing dirty: what the chunks would build is what is baked (a test proves it
   against `rebuild_lods` on a fresh field). The game uploads the atlas, calls
   `ChunkGeometries::replace_lods` for each baked chunk, and from then on uses the chunks and
   `lod_atlas` as any edited field.
4. The bake file and the step. `VoxelBakeSpec` is RON. The step's inputs are the spec in its
   canonical RON (so formatting does not miss the cache), the colour image's bytes and, for
   `Map`, the height image's; it decodes the PNGs (`decode_pixel_texture`, exact sRGB texels),
   cuts the region, builds the field, and calls `bake_field` with `CookCtx::par_map`. Errors
   name the bake: an image of another size, a region outside it, a chunk size the levels do not
   divide, an atlas past 8,192 a side.
5. The generator. `VoxelBakeGenerator` reads `*.voxbake.ron`, bakes on the cook's step runner,
   and returns `<folder><name>.voxbaked` with type `euc.voxel.baked` and an
   `Origin::Procedural` entry: the bake file's id as its graph, seed 0, the step's cache key in
   hex as its hash (every input bound in), no node, and `euc.voxel.bake@1` as its step. The
   licence is the images' and the bake file's, joined with `AND` when they differ, or
   `NOASSERTION`.

**Tests.** `euc_voxel/tests/baked.rs`: `baked_chunks_are_what_the_chunks_build` (a baked field's
meshes and atlas equal a fresh `VoxelChunks` with texels drained by `rebuild_lods`, at zero to
three levels, ragged border chunks included), `a_baked_field_loads_clean_and_edits_as_a_built_one`
(nothing dirty; the same edits and paint on a loaded and a built field give the same meshes,
atlas and `ChunkEdits`), `baked_bytes_round_trip`, `the_map_order_does_not_change_the_bytes` (a
serial map against one that builds in reverse and reorders), `damaged_baked_bytes_never_panic_the_reader`
(every truncation and 20,000 seeded damages; a damage that still decodes re-encodes to the same
bytes), `the_reader_refuses_what_the_writer_never_writes`, `the_same_field_gives_the_same_bytes`
(a golden hash). `euc_voxel_bake/tests/bake.rs`: `a_bake_is_the_same_on_any_worker_count`
(runners of 1, 2, 3 and 8 workers, and `double_cook`), `an_unchanged_bake_is_a_cache_hit`,
`a_changed_image_or_spec_misses`, `formatting_the_bake_file_does_not_miss`,
`alpha_and_map_heights`, `a_region_cuts_the_images`, `bad_bake_files_are_errors_not_panics`.
`euc_voxel_bake/tests/cook.rs`: `a_cook_bakes_and_records_the_file` (through
`Cooker::generate_sources`: the file written beside the bake file, its provenance entry),
`an_unchanged_cook_writes_nothing`, `a_changed_image_rebakes_in_the_next_cook`,
`the_licence_follows_the_bake_file_and_its_image`, `a_broken_bake_file_writes_nothing`,
`a_baked_file_loads_and_edits` (decoded and turned into chunks with no rebuild queued; a paint
rebuilds into the baked atlas). `tests/bake.rs` also has `the_bake_is_bake_field`.

**Settings.** None. A bake file carries its own chunk size, levels and merge flag, defaulting to
`voxel.chunk_size`, `voxel.chunk_lods` and `voxel.merge_faces`'s defaults, because a cook step is
keyed on its inputs and a project setting read inside it would be an input the cache did not know.

**Done when.** `cargo test -p euc_voxel -p euc_voxel_bake`, `cargo run -p xtask -- check-deps`,
`check-server` and `check-plan`, and `cargo run -p xtask -- ci` pass.

**Review.** Nothing in the bake reads a clock, an unseeded RNG, the environment or a hash map's
order; the crate denies the determinism lints. Bytes are the same for every worker count and
for the double cook. The reader never panics and holds one encoding. `euc_voxel` gains no
dependency; the new crate is tool side and ships in no game. The `layers.ron` rows are a person
check.


**Built.** As above: `src/baked.rs` in `euc_voxel` (`BakedVoxels`, `bake_field`, the
`MVXB` writer and reader, and a crate-private `VoxelChunks::clear_dirty`), and the new crate
`euc_voxel_bake` (`VoxelBakeSpec`, the step `euc.voxel.bake`, `VoxelBaker`,
`VoxelBakeGenerator`), with its `engine/layers.ron` row and peer edge and its workspace entries.
Every test named above passes. The golden of `the_same_field_gives_the_same_bytes` (786,841
bytes for the 70 by 45 test field in 16-pixel chunks with two levels) was taken on x86-64 Linux.
`check-deps`, `check-server` and `check-plan` pass.

Provisional on: VOX-05, VOX-07 and VOX-09 (done), whose chunks, levels and held texels the
bake builds, and PROC-22 (review), whose `SourceGenerator` runs it in the cook; APIPE-04 and
APIPE-09 are done.

Choices, each made here:
- **The baked file holds meshes, the atlas and the heights.** Meshing is what loading a voxel
  field costs, so the bake does it once in the cook; the heights and texels ride along so a
  baked field is still live (edits, paint, `ChunkEdits`), and a test shows a loaded field and a
  built one stay byte-equal through 240 seeded edits and paints.
- **The format and its reader live in `euc_voxel`, the bake in a new tool-side crate.** A game
  loads the file with the crate it already links, and no game links the cook, the image
  decoder or the asset database through it (`euc_voxel` gains no dependency). The new crate
  mirrors `euc_lighting_bake` and `euc_procgen_bake`: L3, tool side, never shipped, the
  determinism lints denied.
- **`bake_field` takes the map as a closure.** `euc_voxel` cannot name the step harness, so the
  cook step passes `CookCtx::par_map` and a test passes a serial map; because each chunk reads
  only the field and the image and the texels are written in chunk order after the map, the
  bytes do not depend on the map (tests reverse it and split it over threads), and a map that
  drops or reorders chunks is an error, not a wrong file.
- **The bake packs its own atlas**: the field's image first, then one blank image per level,
  filled from the chunks. The meshes' UVs are then final and the field is exactly one atlas
  image, as held texels need. It is what a game building the field itself would pack, and a
  test checks the baked atlas against that build at zero to three levels.
- **No compression in `MVXB`.** Raw little-endian streams keep the reader small, panic-free and
  one-encoding; packages compress their blocks with zstd already. The 70 by 45 test field
  (rough ground, 5,097 quads over all chunks and levels) is 786,841 bytes, about 92% of it
  `f32` vertex streams and the rest the 128 by 128 atlas; quantised positions would roughly
  halve it, left for when a game's maps show the need.
- **Every chunk is listed, with the meshes it has.** A chunk of holes is one empty mesh, as
  `chunk_lods` gives it, so the reader checks the chunk count against the field and each chunk's
  level count against the levels its sides divide by.
- **The bake file carries its own chunk size, levels and merge flag**, defaulting to the
  settings' defaults; a project setting read inside a step would be an input the cache does not
  know. No new setting.
- **Keyed on the canonical bake file.** The step's input is the parsed file written back in one
  layout, so comments, order and spelled-out defaults do not miss the cache; the images are keyed
  on their bytes, and the height image only for `Map`.
- **Provenance as `Origin::Procedural`**, as PROC-22's bakes: the bake file's id as the graph,
  seed 0, the step's cache key in hex as the hash (every input bound in), no node, and
  `euc.voxel.bake@1`. A dedicated origin variant would change `euc_asset_db`, outside this
  package. The licence joins the bake file's and its images' distinct licences with `AND`.
- **Heights from alpha or from one channel of a second image**, times a scale (up to 257, so
  255 times it fits a height), with an optional hole value: enough for pixel art whose height
  is painted beside its colours, with no game's tile rules in the engine.

Still open:
- The agent surface: VOX-10, which waits for the engine MCP crate to settle.
- Packaging: the asset pipeline has no importer for `.voxbaked`, so a cook records the baked file
  in the asset database but does not yet carry it into a package; a game reads it from content
  for now. Carrying it is a row in the asset pipeline's formats, outside this package. Filed as APIPE-49.
- The bake runs every chunk of a field in one step; a huge field re-bakes whole when one pixel
  changes. Per-chunk steps would cache finer at the cost of more cache entries.
- Person check (delegated, architect): met; the `layers.ron` row and peer edge (batch48-ruling-a A9).
- The golden on another platform: carried to VER-23.
- Person check (delegated, architect): met; provenance as `Origin::Procedural`.
- Person check: the board was not updated; the `eucalyptus` MCP server does not connect in these
  containers.

No shader, material, PSO or setting changes. No third-party crate added.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-a.md` A9: MARK WITH CARRY (VER-23) AND FILING (APIPE-49); record `reviews/done-sweep/VOX-06.md`, built in #739 (`0570b88d`), merged tree = #739's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### VOX-07 Chunk LODs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VOX-05 | done |

**Goal.** An edited chunked field keeps distance LODs. Each chunk is one renderer geometry with
its own coarse levels (VOX-03's 2x2 and 4x4 blocks, made from the chunk's pixels), so far
ground draws with a quarter or a sixteenth of the faces; an edit rebuilds every level of the
chunks it touched in the same frame, within VOX-05's column budget, and writes the levels' new
texels into the atlas by rectangle, as VOX-04 does for animated tiles. The renderer picks each
instance's LOD on the GPU, so two neighbouring chunks may draw at any two levels: the meshes
show no crack between them whatever the pair, and the same edits give the same meshes and atlas
bytes on every platform.

Texel edits (paint a column, a scorch mark), which the outline also held, are their own package
(VOX-09): they change the edit encoding and what a chunk persists, and plug into the level
texels this package writes.

**Read first.** Module spec: Implementation status (VOX-03, VOX-05), Performance budgets. This
build spec: VOX-03, VOX-04, VOX-05 (its Built paragraph). `src/lod.rs` (`VoxelLod`,
`upload_lods`), `src/chunk.rs` (dirty set, `next_rebuilds`, `ChunkGeometries`), `src/mesh.rs`
(`window_mesh`, the walls a window owns), `src/atlas.rs` (`write_image`, padding). Renderer:
`MeshPool::add_geometry` (one to `MAX_LODS` meshes, each with a geometric error), and
`euc_geometry`'s `pick_lod` / `select_lod` (the LOD is picked per instance from the camera
distance to its sphere, with no regard to its neighbours).

**Change.** `euc_voxel` only:
- `src/chunk.rs`: `VoxelChunks` gains LOD levels (`with_lods`, `from_params`, `lod_levels`);
  with levels each chunk closes on its own (see the seam method below), an edit dirties only its
  own chunk, and a chunk's rebuild cost counts every level's columns. `ChunkParams` gains
  `lod_levels`. `ChunkGeometries` holds every chunk as a `VoxelLodGeometry` and gains
  `replace_lods`; `ChunkSwap::retired` becomes a `VoxelLodGeometry` (it has the same `remove`
  and `geometry`).
- `src/chunk_lod.rs` (new): `ChunkLodAtlas` (where each level's image is in the atlas),
  `ChunkLods` (one chunk's meshes, finest first, and their errors), `LodRebuild`,
  `VoxelChunks::lod_image_sizes`, `chunk_lods`, `rebuild_lods`.
- `src/atlas.rs`: `Atlas::write_region` writes part of an image and repeats its edge into the
  padding where the part reaches it, returning the rectangle to upload.
- `src/lod.rs`: the upload of meshes with errors is shared with `ChunkGeometries`.
- `tests/chunk_lods.rs` (new), `tests/gpu.rs` (a LOD swap), `tests/bench_rebuild.rs` (a frame
  with LODs).
- `voxel.settings.ron`: `voxel.chunk_lods`. The module spec's Implementation status and a budget
  row, and `verify/baselines` for it.

`euc_renderer`, `euc_geometry` and every other crate are unchanged.

**Seam method: every chunk level closes on its own (skirts).** Chosen over stitching (transition
strips between a fine and a coarse neighbour, as Transvoxel or geomipmapping do) because the
renderer picks LODs per instance on the GPU: the CPU never knows which level a neighbour draws,
so any stitch would need a mesh per neighbour pair and a CPU LOD pick that agrees with the GPU's
every frame. A closed chunk needs neither. Each level of a chunk is the chunk's own pixels (or
blocks) meshed as if everything outside it were a hole, so on every side it stands a wall from
its column tops down to 0, facing out. Between chunks A and B at any two levels, wherever A's
column at the side stands above B's, A's outward wall covers the gap, and the other way round,
so nothing behind shows through; where they stand level the two walls face away from each other
on one plane, hidden behind the tops and culled from either side. The cost is those hidden walls,
about a chunk's perimeter of wall runs per level (measured below), and the gain is that a chunk's
meshes depend on its own pixels only: an edit dirties one chunk, not three, and the levels of a
chunk are rebuilt together and never wait on a neighbour. VOX-05's shared-wall chunks (no LODs,
no hidden walls) stay the default with zero levels.

**API.**

```rust
pub const CHUNK_LODS: &str = "voxel.chunk_lods";
pub struct ChunkParams { pub chunk_size: u32, pub rebuild_columns: u32, pub lod_levels: u32 }
// Default: 32, 4096, 2

impl VoxelChunks {
    /// Levels 1..=lod_levels at blocks 2, 4, 8; the chunk size must divide by the largest.
    pub fn with_lods(field: HeightField, chunk_size: u32, lod_levels: u32) -> Result<Self, VoxelError>;
    pub fn from_params(field: HeightField, params: &ChunkParams) -> Result<Self, VoxelError>;
    pub fn lod_levels(&self) -> u32;
    /// Columns meshed to rebuild `chunk`: every level's (w / block) * (h / block).
    pub fn chunk_cost(&self, chunk: ChunkCoord) -> u64;
    /// Each level's image (ceil(width / block) by ceil(height / block)), to pack in the atlas.
    pub fn lod_image_sizes(&self) -> Vec<[u32; 2]>;
    pub fn chunk_lods(&self, chunk: ChunkCoord, atlas: &Atlas, lods: &ChunkLodAtlas,
        params: &VoxelParams) -> Result<ChunkLods, VoxelError>;            // &self: job-pool safe
    pub fn rebuild_lods(&mut self, columns: u32, focus: Option<[u32; 2]>, atlas: &mut Atlas,
        lods: &ChunkLodAtlas, params: &VoxelParams) -> Result<LodRebuild, VoxelError>;
}

pub struct ChunkLodAtlas { /* the field's UvMap, each level's atlas image */ }
impl ChunkLodAtlas {
    pub fn new(atlas: &Atlas, field: UvMap, levels: &[usize], chunks: &VoxelChunks)
        -> Result<Self, VoxelError>;
}
pub struct ChunkLods {
    pub chunk: ChunkCoord,
    pub meshes: Vec<MeshData>,      // finest first; stops at the first level with no faces
    pub errors: Vec<f32>,           // 0, then half a block per level, in metres
    pub texels: Vec<(usize, [u32; 4], Vec<u8>)>,   // per coarse level: atlas image, rect, RGBA
}
pub struct LodRebuild { pub chunks: Vec<ChunkLods>, pub rects: Vec<[u32; 4]> } // rects to upload

impl Atlas {
    pub fn write_region(&mut self, index: usize, rect: [u32; 4], rgba: &[u8])
        -> Result<[u32; 4], VoxelError>;
}
impl ChunkGeometries {
    pub fn replace_lods(&mut self, renderer: &mut Renderer, lods: &ChunkLods)
        -> Result<ChunkSwap, VoxelError>;
}
```

**Steps.**
1. Levels. `with_lods(field, size, n)` (n from 0 to 3, so a geometry holds at most `MAX_LODS`)
   refuses a chunk size that does not divide by `2^n`. A chunk on the field's east or south
   border narrower than a level's block has only the levels its sides divide by; its geometry
   simply has fewer LODs.
2. Closed chunks. With levels, `chunk_mesh` meshes the chunk's own pixels as a field of their own
   (the whole of `heightfield_mesh`, positions already at the chunk's corner), and `apply`
   dirties only the changed pixel's chunk. Level k is `VoxelLod::build` of those pixels at block
   `2^k`, its colours read from the fine texels in the atlas where the field's `UvMap` places
   them, meshed at block times the voxel size, sampling the chunk's rectangle of the level's
   image. Its error is `VoxelLod::error`.
3. Level texels. The game packs one image per level (`lod_image_sizes`, contents anything) beside
   the field's image and names them in a `ChunkLodAtlas`. A chunk's level k covers the
   rectangle at its corner divided by the block in level k's image; `rebuild_lods` writes it
   with `Atlas::write_region` (padding repeated where the rectangle reaches the image's edge) and
   returns the rectangles for `Atlas::upload_rects`. On a fresh field, draining the queue fills
   every level image.
4. Budget. `next_rebuilds` charges a chunk `chunk_cost`, every level's columns, so the budget
   in `voxel.rebuild_columns` stays a measure of meshing time and every level of a chunk is
   rebuilt in the frame that takes it, never a level later. With two levels a 32-pixel chunk
   costs 1,344 columns (1,024 + 256 + 64), so the default budget takes three a frame.
5. The renderer side. `ChunkGeometries::replace_lods` uploads a chunk's levels as one geometry
   (the fine mesh at error 0) and retires the old geometry as `replace` does; a chunk with no
   faces loses its geometry. Its bounding sphere covers every level, as `add_geometry` makes it.

**Tests.** `tests/chunk_lods.rs`: `mixed_lods_leave_no_crack_at_chunk_sides` (every pair of
neighbouring chunks at every pair of levels: the walls on their shared side cover, cell by cell,
the gap between the two sides' columns, and nothing of either chunk lies outside its own
rectangle), `every_chunk_level_is_closed_and_holds_its_volume` (watertight with bottoms, and the
volume its columns or blocks hold), `the_fine_level_is_the_chunks_own_field`,
`an_edit_dirties_only_its_own_chunk_with_lods`,
`an_edit_rebuilds_every_level_of_its_chunk_in_one_frame`,
`rebuilt_lods_match_building_from_scratch` (seeded edits rebuilt within a budget against a fresh
`VoxelChunks` and atlas of the edited field: meshes and atlas bytes equal),
`the_lod_budget_counts_every_level`, `ragged_border_chunks_keep_the_levels_they_divide_by`,
`the_same_edits_give_the_same_lods_and_atlas` (a golden hash of every chunk's levels and the
atlas after 500 seeded edits), `lod_texels_land_in_their_rects_with_padding`,
`chunk_sizes_that_do_not_divide_are_refused`, `hidden_walls_cost` (the closed chunks' extra quads
against the shared ones, reported and bounded), the settings test. `tests/gpu.rs`:
`chunk_lod_geometries_swap_and_free` (skipped without an adapter). `tests/bench_rebuild.rs`:
`bench_voxel_rebuild_frame_lods`.

**Settings.** `voxel.chunk_lods` (Int 0 to 3, default 2), live through
`ChunkParams::apply_setting`.

**Done when.** `cargo test -p euc_voxel`, the benches run in release, and
`cargo run -p xtask -- ci` pass.

**Review.** Nothing in the LOD path reads a clock, an unseeded RNG or a hash map's order; colours
average in integers. No shader, material or PSO changes. The whole-field mesh and VOX-05's
shared-wall chunks (zero levels) are unchanged, goldens included. `euc_voxel` gains no
dependency.

**Built (review).** As above, in `euc_voxel` only (`src/chunk_lod.rs`, LOD levels in
`src/chunk.rs`, `Atlas::write_region`, the shared upload in `src/lod.rs`, `tests/chunk_lods.rs`,
a LOD case in `tests/gpu.rs` and `tests/bench_rebuild.rs`). Every test named above passes, the
GPU test on lavapipe. The golden hashes of `the_same_edits_give_the_same_lods_and_atlas` were
taken on x86-64 Linux. On rough ground in 16-pixel chunks the closed fine level has 3,935 quads
against 3,802 for shared walls (3.5% more). The bench, on a loaded four-core cloud container,
several runs: a default frame with two levels (three 32 × 32 chunks, every level, texels
written) 1.06 to 1.67 ms median, against 1.05 to 1.14 ms for VOX-05's frame of four chunks
without levels in the same runs; one chunk without levels 0.19 to 0.28 ms.

Provisional on: VOX-05 (review), and the reference machine's bench samples (the new budget row
copies VOX-05's frame row, 1 ms target and 2 ms hard limit, because charging every level's
columns is meant to keep a frame's time where VOX-05 put it).

Choices, each made here:
- **Seam method: every level closes on its own (skirts).** The renderer picks LODs per instance
  on the GPU (`pick_lod`), so the CPU cannot know which level a neighbour draws; stitching
  (transition strips, as Transvoxel or geomipmapping do) would need a CPU LOD pick that agrees
  with the GPU's and a mesh per neighbour pair. A closed chunk needs neither, and its meshes read
  only its own pixels, so an edit dirties one chunk instead of up to three and all its levels are
  rebuilt together. The price is the walls hidden between level neighbours, 3.5% of the quads at
  the fine level here; they are back to back on one plane, so neither shows from either side.
- **Every level of a chunk is rebuilt in the frame that takes it.** A chunk is charged every
  level's columns in `voxel.rebuild_columns` (1,344 for a 32-pixel chunk with two levels), so
  no frame shows a new fine level beside a stale coarse one, and the budget still tracks
  meshing time: the default budget now takes three chunks with levels, four without.
- **Levels and VOX-05's shared walls side by side.** Zero levels keeps VOX-05's chunks exactly
  (its goldens are unchanged): a game that never draws chunks from afar pays no hidden walls.
  `ChunkParams::default` has two levels because `voxel.chunk_lods` defaults to 2;
  `VoxelChunks::new` keeps zero, as before.
- **One image per level for the whole field.** A chunk's level texels are its rectangle of the
  level's image, so the atlas layout never changes as chunks rebuild, every level draws with
  the field's one material, and only the rectangles written are uploaded, as VOX-04 does.
  Colours average in integers over the fine texels under columns (VOX-03's rule).
- **Ragged chunks keep fewer levels.** A border chunk whose sides do not divide by a level's
  block stops before it, rather than meshing partial blocks that would overhang the field; its
  geometry has fewer LODs and draws its finest available level far away. A level with no faces
  ends the list the same way.
- **`ChunkSwap::retired` is a `VoxelLodGeometry`** (it has VOX-05's `geometry` and `remove`),
  because a chunk's geometry now holds several meshes. It is no longer `Copy`.
- **Texel edits split out** as VOX-09: they change the edit encoding and what a chunk persists,
  which deserves its own review, and they need only `Atlas::write_region` and the level
  rebuild built here.

Still open:
- Texel edits (VOX-09, P4).
- Rebuilds run on the calling thread; `chunk_lods` takes `&self`, so a game can build several
  chunks on the job pool and write their texels after.
- A field whose sides are not multiples of the chunk size loses levels on its east and south
  border chunks; a game that wants them everywhere sizes its field to whole chunks.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20 with VOX-05's line, reviews/done-sweep/batch27-ruling-C.md P19. The budget row (1 ms target, 2 ms hard limit) wants samples from the reference
  machine; the container's medians are above the target.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch27-ruling-C.md P20. The two new golden hashes (`GOLDEN_MESHES`, `GOLDEN_ATLAS`) were taken on
  x86-64 Linux; another platform must match them.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-C.md P21. The new setting and its range, `voxel.chunk_lods` (0 to 3, default 2).
- Not a person check (reviews/done-sweep/batch27-ruling-C.md P22): the board was not updated; the `eucalyptus` MCP server does not connect in
  these containers.

No shader, material, PSO or material hash changes. No dependency or `layers.ron` change.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, on a code read of #692 (no B or S) and the release bench in `ci-logs/done-sweep/extra-b27-benches-2.log` (1.13 ms median); the protected baseline row approved; P21 met; carries: the reference samples to VER-20 (P19), the golden hashes on other platforms to VER-23 (P20); record `reviews/done-sweep/VOX-07.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### VOX-09 Texel edits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VOX-07 | done |

**Goal.** A game changes the colours of a height field while it runs (paints a column, leaves a
scorch mark, stains the ground under a spill) with the same plain, integer-only edit commands
it digs with. A painted chunk's fine texels and every LOD level's averaged texels are rewritten
in the frame that takes it, within `voxel.rebuild_columns`, and only those texels are uploaded;
paint never meshes a chunk again, because a chunk's meshes do not depend on its colours. The
same edits give the same texels, atlas bytes and meshes on every platform. Paint persists with
the chunk's heights in its `ChunkEdits`, so world partition's cell deltas (WPART-13) and saves
keep it with no voxel-specific code in either, and an edit list that paints has one byte
encoding, as VOX-05's does.

**Read first.** Module spec: Implementation status (VOX-03 to VOX-07), Performance budgets. This
build spec: VOX-04, VOX-05 and VOX-07 (their Built paragraphs). `src/edit.rs` (`MVED`, the
reader's checks), `src/chunk.rs` (bases, dirty set, `next_rebuilds`, `load_chunk_edits`),
`src/chunk_lod.rs` (`chunk_lods`, `rebuild_lods`, `ChunkLodAtlas`), `src/atlas.rs`
(`write_region`, padding), `src/lod.rs` (`VoxelLod::build`'s colour average). `euc_reflect`'s
`#[reflect(default)]` (a value without the field loads with its default), WPART-13's patches.

**Change.** `euc_voxel` only:
- `src/edit.rs`: `EditOp::Paint` and `EditOp::Blend`; `MVED` version 2, written only for a
  list that holds a texel op.
- `src/chunk.rs`: `VoxelChunks` may hold the field's texels (`with_texels`, `texels`, `texel`)
  with each painted texel's base beside the heights'; a paint marks its chunk for a texel
  rebuild, not a mesh rebuild; `ChunkEdits` gains `texels`; `load_chunk_edits`,
  `edited_chunks` and the queue take texels into account.
- `src/chunk_lod.rs`: `ChunkLodAtlas` finds the field's atlas image; `ChunkLods` gains `fine`
  (the chunk's fine texels when the chunks hold them); level colours come from the held texels;
  `rebuild_lods` rewrites a painted chunk's texels without meshing it; `LodRebuild` gains
  `painted`.
- `tests/texels.rs` (new), a paint case in `tests/persist.rs`, `tests/bench_rebuild.rs` (a
  painted frame). The module spec's Implementation status and a budget row, and
  `verify/baselines` for it.

`euc_world`, `euc_gameplay`, the renderer and every other crate are unchanged.

**Texels are held by the chunks, not read back from the atlas.** VOX-07 averages level colours
from the field's texels in the atlas, which the game wrote. Paint needs a base to persist
against and a source of truth that does not depend on what was last uploaded, so a field that
is painted gives its texels to `VoxelChunks` (`with_texels`), which keeps them beside the
heights, with the same per-chunk base map: a texel put back to its base leaves the list. Every
rebuild of such a chunk writes its fine rectangle into the field's atlas image with
`Atlas::write_region` and averages its levels from the held texels, so the atlas always equals
the held texels after the queue drains. A field without held texels behaves exactly as VOX-07
(goldens unchanged); paint on it changes nothing.

**API.**

```rust
pub enum EditOp {
    Set(Option<u16>),
    Raise(i16),
    /// Writes this RGBA into each texel.
    Paint([u8; 4]),
    /// Mixes each texel's RGB toward this colour by its alpha, in integers:
    /// (old * (255 - a) + c * a + 127) / 255; the texel's alpha is kept.
    Blend([u8; 4]),
}
pub const EDITS_VERSION: u16 = 2;          // the newest this build reads
pub const EDITS_VERSION_HEIGHTS: u16 = 1;  // written for a list with no texel op

impl VoxelEdit {
    pub fn paint(x: u32, y: u32, rgba: [u8; 4]) -> Self;
    pub fn touches_texels(&self) -> bool;
}

impl VoxelChunks {
    /// Holds `image` (the field's size) as the field's texels, their base what it holds now.
    pub fn with_texels(self, image: &PixelImage<'_>) -> Result<Self, VoxelError>;
    pub fn texels(&self) -> Option<PixelImage<'_>>;
    pub fn texel(&self, x: u32, y: u32) -> Option<[u8; 4]>;
    /// Columns charged to rewrite a painted chunk's texels: its pixels.
    pub fn paint_cost(&self, chunk: ChunkCoord) -> u64;
    pub fn needs_mesh(&self, chunk: ChunkCoord) -> bool;
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Reflect)]
#[reflect(path = "euc_voxel::ChunkEdits")]
pub struct ChunkEdits {
    pub chunk: [i32; 2],
    pub columns: Vec<[i32; 2]>,
    /// [local index, r, g, b, a], ascending by index.
    #[reflect(default)]
    pub texels: Vec<[i32; 5]>,
}

pub struct ChunkLods { /* as VOX-07, plus */ pub fine: Option<(usize, [u32; 4], Vec<u8>)> }
pub struct LodRebuild { pub chunks: Vec<ChunkLods>, pub painted: Vec<ChunkCoord>,
                        pub rects: Vec<[u32; 4]> }
impl ChunkLodAtlas { pub fn field_image(&self) -> Option<usize>; }
```

**Steps.**
1. Ops. `Paint` and `Blend` touch texels only, `Set` and `Raise` heights only; a game that digs
   and scorches sends two edits. Texel ops touch holes too (a texel is kept whatever stands on
   it). On chunks without held texels, and in `VoxelEdit::apply` on a bare field, texel ops
   change nothing and are not an error. `EditReceipt::changed` counts pixels whose height or
   texel changed.
2. Encoding. `MVED` version 2 adds op tags 3 (`Paint`) and 4 (`Blend`), each four bytes. The
   writer writes version 1 when no edit is a texel op, so every list VOX-05 wrote encodes to the
   same bytes and a build that reads only version 1 still reads it; it writes version 2
   otherwise. The reader refuses a texel op in a version-1 list and a version-2 list with no
   texel op (version 1 is that list's one encoding), and everything VOX-05's reader refuses.
3. Held texels and their base. `with_texels` takes an image of the field's size. A texel
   change keeps the texel's value before its first change in the chunk's texel base; a texel
   put back to it leaves the base. `chunk_edits` lists `[index, r, g, b, a]` ascending;
   `load_chunk_edits` puts back the chunk's heights and texels, then lays both lists on top,
   refusing texels when none are held, a channel outside 0 to 255, or indices out of order.
   `edited_chunks` lists a chunk with either kind of edit.
4. The queue. A height change marks its chunk (and, without levels, its edge owners) for a mesh
   rebuild as before; a texel change marks only its own chunk for a texel rebuild, unless it
   already waits for a mesh. `next_rebuilds` orders both kinds together, by distance as before,
   and charges a mesh rebuild `chunk_cost` and a texel rebuild `paint_cost` (its pixels, which
   the bench shows is generous). `is_dirty` and `dirty_count` count both.
5. Rebuilds. With held texels, `chunk_lods` averages levels from them (the same rule as VOX-03:
   integer average of the texels under columns) and sets `fine` to the chunk's rectangle of the
   field image, found by `ChunkLodAtlas` as the atlas image that is exactly the field; a field
   that is not one atlas image cannot hold texels. `write_texels` writes `fine` first, then the
   levels. `rebuild_lods` rebuilds a mesh-dirty chunk as before (its texels too), and for a
   chunk waiting only for texels writes `fine` and every level's texels without meshing, listing
   it in `painted`. `rebuild` (meshes only, no atlas) refuses chunks that hold texels, so paint
   cannot be dropped silently.

**Tests.** `tests/texels.rs`: `paint_and_blend_are_integer_and_keep_alpha`,
`paint_does_not_mesh_a_chunk_again`, `a_painted_chunk_rewrites_every_level_in_one_frame`,
`painted_lods_match_building_from_scratch` (seeded height and texel edits rebuilt within a
budget against a fresh `VoxelChunks` with the edited field and texels: meshes and atlas bytes
equal), `paint_costs_its_pixels_in_the_budget`, `the_same_paint_gives_the_same_bytes` (a golden
hash of texels, meshes and atlas after 500 seeded edits), `height_only_lists_still_encode_as_v1`
(VOX-05's goldens unchanged), `texel_lists_round_trip_as_v2`,
`a_v1_list_with_a_texel_op_and_a_v2_list_without_are_refused`,
`damaged_v2_bytes_never_panic_the_reader`, `texel_chunk_edits_do_not_depend_on_order`,
`paint_put_back_leaves_no_chunk_edits`, `loading_texel_edits_twice_is_loading_them_once`,
`texel_edits_need_held_texels`, `paint_without_held_texels_changes_nothing`,
`rebuild_refuses_held_texels`, `a_field_that_is_not_one_atlas_image_cannot_hold_texels`.
`tests/persist.rs`: `painted_texels_survive_cell_unload_and_reload`,
`chunk_edits_cooked_before_texels_still_load`. `tests/bench_rebuild.rs`:
`bench_voxel_paint_frame`.

**Settings.** None: texel rebuilds share `voxel.rebuild_columns`.

**Done when.** `cargo test -p euc_voxel`, the benches run in release, and
`cargo run -p xtask -- ci` pass.

**Review.** Nothing in the paint path reads a clock, an unseeded RNG or a hash map's order;
blends and averages are integers. VOX-05's and VOX-07's goldens are unchanged, and every
height-only list encodes to the bytes it did. `ChunkEdits`'s new field loads as empty from
values written before it. No shader, material or PSO changes. `euc_voxel` gains no dependency.

**Built (review).** As above, in `euc_voxel` only (`src/edit.rs`, `src/chunk.rs`,
`src/chunk_lod.rs`, `tests/texels.rs`, two cases in `tests/persist.rs`, a frame in
`tests/bench_rebuild.rs`). Every test named above passes; the GPU tests pass on lavapipe; the
three golden hashes of `the_same_paint_gives_the_same_bytes` were taken on x86-64 Linux, and
VOX-05's and VOX-07's goldens are unchanged. The bench, on a loaded four-core cloud container:
a frame of four painted 32 × 32 chunks with two levels (fine texels and both levels written,
no meshing) 0.11 ms median, against 1.3 ms for VOX-07's frame of three meshed chunks in the
same run.

Provisional on: VOX-05 and VOX-07 (review), and the reference machine's bench samples (the new
row's 0.25 ms target and 0.5 ms hard limit are about twice the container's median).

Choices, each made here:
- **The chunks hold the texels.** VOX-07 averaged levels from whatever the game had put in the
  atlas. Paint needs a base to persist against and a source that does not depend on what was
  last uploaded, so a painted field hands its texels to `VoxelChunks`, which keeps them with
  the same per-chunk base map the heights use. The atlas is then an output: every rebuild of
  such a chunk writes its fine rectangle, so after the queue drains the atlas equals the held
  texels. Fields without held texels are exactly VOX-07's.
- **Paint never meshes.** Meshes read heights and place UVs by position, never colours, so a
  painted chunk waits in its own set for a texel rebuild (fine texels plus every level's
  averages) and keeps its geometry; a height edit promotes it to a mesh rebuild, which writes
  its texels too. Measured, a texel rebuild costs about a twelfth of meshing.
- **A painted chunk is charged its pixels.** Simple, the same unit as the rest of
  `voxel.rebuild_columns`, and generous (four painted 32-pixel chunks a frame take 0.11 ms), so
  a frame mixing digging and painting stays inside the meshing budget. A cheaper charge would
  drain big paint strokes faster; it is a person check rather than a new setting.
- **Two texel ops, integer only.** `Paint` writes RGBA; `Blend` mixes RGB toward a colour by its
  alpha with a fixed rounding and keeps the texel's alpha, which covers scorch marks, stains and
  tints without a blend-mode enum. Texel ops never change heights and height ops never change
  texels, so an edit's effect is one of the two and its encoding is unchanged in shape.
- **`MVED` version 2 only when needed.** The writer writes version 1 for a list with no texel op,
  so every list VOX-05 wrote keeps its bytes and older readers still read height-only lists;
  the reader refuses a version-2 list without a texel op, so each list has exactly one
  encoding.
- **`ChunkEdits.texels` is `[index, r, g, b, a]` with `#[reflect(default)]`.** Readable in a delta
  or an editor, bounded per channel, and values cooked or saved before VOX-09 load with no
  paint (a test cooks a cell without the field and runs it through unload, reload and edits).
- **`rebuild` refuses chunks that hold texels.** It has no atlas, so taking painted chunks there
  would drop their paint silently; `rebuild_lods` works at zero levels too.
- **The field must be exactly one atlas image to hold texels**, so its padding is repeated
  correctly where a chunk reaches the field's edge; `ChunkLodAtlas::field_image` finds it.

Still open:
- A field that both holds texels and animates tiles (VOX-04) in the same atlas image: the
  animator writes the atlas, not the held texels, so the next rebuild of a chunk overwrites it.
  A game keeps animated tiles out of a painted field's image for now.
- Rebuilds run on the calling thread, as in VOX-05 and VOX-07.
- Replicating paint with the other edits (VOX-08, P4m; now VOX-08b to VOX-08e): the encoding is ready for it.

Person check:
- (Delegated, Decision Maker, 2026-11-29: carried to VER-20, reviews/done-sweep/batch32-ruling.md P2; the row approved, the qa-lead approval below, reviews/done-sweep/batch32-ruling.md Q4.) The budget row (0.25 ms target, 0.5 ms hard limit) wants samples from the reference machine.
- (Delegated, Decision Maker, 2026-11-29: decided as built, reviews/done-sweep/batch32-ruling.md P4.) The paint charge (a chunk's pixels) and whether it should be cheaper.
- (Delegated, Decision Maker, 2026-11-29: decided, reviews/done-sweep/batch32-ruling.md P4.) `ChunkEdits` gained a persisted field (`texels`, defaulted) under its pinned path
  `euc_voxel::ChunkEdits`.
- (Delegated, Decision Maker, 2026-11-29: carried to VER-23, reviews/done-sweep/batch32-ruling.md P1.) The three new golden hashes (`GOLDEN_TEXELS`, `GOLDEN_MESHES`, `GOLDEN_ATLAS` in
  `tests/texels.rs`) were taken on x86-64 Linux; another platform must match them.
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The board was not updated: the `eucalyptus` MCP server does not connect in these containers.

No shader, material, PSO or material hash changes. No dependency, setting or `layers.ron`
change.

qa-lead approval of the `euc_voxel::bench_voxel_paint_frame` row in `verify/baselines/reference/euc_voxel.json`: given (delegated, Decision Maker, 2026-11-29), reviews/done-sweep/batch32-ruling.md Q4

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 4; the paint charge and `ChunkEdits.texels` decided (P4); carries: the row's samples to VER-20 (P2), the goldens on another platform to VER-23 (P1); record `reviews/done-sweep/VOX-09.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### VOX-08a Shared voxel data crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VOX-05, VOX-06, VOX-11 | done |

**Goal.** Split from VOX-08 (replicated voxel edits, P4m, M) with VOX-08b to VOX-08d by the
delegated review of its expansion (`reviews/p4m-b16-vox08-plan-ruling.md` V1 and Q11, on
`plans/p4m-b16-vox08-expansion.md`), in the shape of ANIM-20a/b; a reference to VOX-08 elsewhere
means them together, VOX-08d's split into VOX-08d and VOX-08e included
(`reviews/p4m-b16d-vox08d-plan-ruling.md`). The ruling's conditions V1 to V24 and protected items P1 and P2 bind
these packages; each names the ones it carries. A dedicated server cannot link `euc_voxel`, a client crate over the renderer. Move the render-free data model into
a new shared crate, `euc_voxel_data`, which `euc_voxel` re-exports, so the server-side voxel
work (VOX-08b to VOX-08e) has a crate to build on. A pure move: no byte, behaviour or golden
change.

**Scope.**
- `euc_voxel_data` at `crates/rendering/euc_voxel_data`: L1 in `engine/layers.ron`, no peer
  edge (V23, Q1); `side = "shared"`, `ships = true`, both determinism lints denied, normal
  dependencies `euc_reflect` and `thiserror` only.
- It holds `VoxelError` (without `From<RenderError>`), `PixelImage`, `HeightField`, the edits
  and their `MVED` encoding (`edit.rs`, moved whole), and the render-free part of `chunk.rs`
  (`VoxelChunks`, `ChunkEdits`, `ChunkCoord`, `ChunkParams`, the setting keys and constants).
- `euc_voxel` re-exports every moved name. Its meshing methods on `VoxelChunks` become the
  `ChunkMeshing` trait with today's exact signatures (V2, Q2; the ruling's fact 1:
  `rebuild_lods` returns `LodRebuild`).
- `clear_dirty` becomes ordinary, documented public API (the server calls it every tick);
  `take_rebuilds` and `untake` are `#[doc(hidden)] pub` (V2).
- `ChunkEdits` keeps `#[reflect(path = "euc_voxel::ChunkEdits")]`.
- Not here, by the ruling: `bounds` made public, `Reflect` on the edit types, `apply_within`,
  `MVCE` and the base hash are VOX-08b.

**Tests.** Every existing `euc_voxel` test passes with only its imports changed, every golden
unchanged (the VOX-05 encoding and determinism tests among them).
`euc_voxel_data/tests/data.rs`: `chunk_edits_reflect_under_the_pinned_path`, and the edits
applied and persisted with no renderer linked. `cargo run -p xtask -- check-deps` and
`check-server` (one more shared crate checked).

**Spec.** [voxel.md](../../modules/rendering/voxel.md) (Crate(s), Integration points); the
ruling's V1, V2 and V23.

**Built.** As scoped. `euc_voxel_data` holds `lib.rs` (`VoxelError`, `PixelImage`,
`HeightField`), `edit.rs` (moved with `git mv`, unchanged) and `chunk.rs` (everything of
`euc_voxel/src/chunk.rs` but the meshing and `ChunkGeometries`/`ChunkSwap`). `euc_voxel`'s new
`src/meshing.rs` holds `ChunkMeshing` and its implementation for `VoxelChunks` (`chunk_mesh`,
`rebuild`, `lod_image_sizes`, `chunk_lods`, `rebuild_lods`, the bodies as they were), with
`chunk_field` and `build_lods` as crate-private free functions; `src/chunk.rs` keeps
`ChunkGeometries` and `ChunkSwap`. The four upload sites that used `From<RenderError>` call a
crate-private `render_err`. `PixelImage::contains` stays private in the new crate, and
`euc_voxel`'s LOD builder has its own copy of the check. Module spec, Implementation status
(VOX-08a).

Provisional on: VOX-06, VOX-11 (both done; PR 853 review M2).

Choices, each made here:
- **The trait is open, not sealed.** Nothing in the ruling asks for a seal, and a seal would
  add a hidden supertrait for no caller's benefit.
- **No moved test copies.** The plan offered moving the goldens into the new crate; the ruling
  asks for the existing VOX-05 tests unchanged as the proof, so they stay in `euc_voxel` with
  only `ChunkMeshing` added to their imports, and `euc_voxel_data` gets new render-free tests
  only.
- **`rebuild`'s error path** marks each taken chunk dirty with `mark_dirty` instead of
  extending the private dirty set: without held texels no chunk waits for its texels only, so
  the state after an error is the same.

Still open:
- Person check: met; architect sign-off at PR 853 (`reviews/p4m-b16a-pr853-review.md` A1), not lapsed (batch49-ruling-a A2).
- Person check: met; the API break is named in PR 853's body ("API break (V2)").
- Person check: the board was not updated; the `eucalyptus` MCP server does not connect in
  these containers.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-a.md` A2: MARK; record `reviews/done-sweep/VOX-08a.md`, built in #853 (`7f06c3c5`), merged tree = #853's head (`reviews/p4m-b16a-pr853-review.md`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### VOX-08b Voxel data for replication

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VOX-08a | done |

**Goal.** Split from VOX-08 (`reviews/p4m-b16-vox08-plan-ruling.md` V1). The render-free data
additions the net crate needs, in `euc_voxel_data`, testable without the network. The
hostile-input decoder gets its own review here, apart from the net plumbing.

**Scope.**
- `VoxelEdit::bounds` made `pub`: the server caps an edit's cost by its clipped box.
- `VoxelChunks::apply_within(edit, rect)`: `apply` touching only pixels inside `rect`, so a
  client applies each region's slice of an edit exactly once (`Raise` and `Blend` are not
  idempotent).
- `VoxelEdit`, `EditShape` and `EditOp` derive `Reflect`, so the replay privacy check can walk
  `NetEdits` (V6).
- `MVCE`, one region's chunk edits as bytes (`encode_chunk_edits`, `decode_chunk_edits`), with
  a version the net crate's wire module asserts (V7). The decoder is region-bounded (V11): it
  is given the region's rect and chunk size; refuses a chunk outside the rect, repeated or
  out-of-order chunks, a count above the chunk's own area (narrow edge chunks included), an
  index at or past that area, heights outside -1 to 65,535, texels on a field with none, a
  `chunk_size` of 0 or another than the field's, and trailing bytes; reserves no more than its
  input holds (TERR-30's guard); and re-encodes every input it accepts to the same bytes.
- The region base hash (V16): a fixed FNV-1a-64 over a region's base heights and texels, not
  for security, to catch content or build mismatches.

**Tests.** `apply_within_regions_equals_apply` (every shape and op; discs and rects straddling
4 regions, the field's edges and narrow last chunks; `Raise` and `Blend` exactly);
`mvce_round_trips_and_has_one_encoding`;
`damaged_mvce_never_panics_and_reserves_no_more_than_it_holds` (`u32::MAX` counts, a count
above a chunk's area, a chunk past the rect or field, duplicate or unordered chunks, an
edge-chunk index past its area, heights of -2 and 65,536, texels on a field with none, a
`chunk_size` of 0 or one that differs, truncation at every byte, trailing bytes);
`mvce_seeded_damage_is_refused_or_reencodes_identically` (100,000 seeded mutations, peak
allocation at most k times the input, as `euc_replication/tests/alloc.rs`);
`catch_up_then_batches_equals_live`; base-hash vectors. Fuzz targets in `engine/fuzz`:
`mvce_decode` and `voxel_page_assembly`, with seeds, as `client_batch` and `server_rpc` have.

**Spec.** [voxel.md](../../modules/rendering/voxel.md); the ruling's V1, V6, V7, V11, V16 and
its tests list (Data, 08b); the expansion's "`MVCE` chunk-edits encoding" and "Clipping".

**Built.** `euc_voxel_data/src/region.rs` and `src/chunk.rs`, with no new normal
dependency and no `engine/layers.ron` change.
- `VoxelEdit::bounds` is `pub`, unchanged (x0, y0, x1, y1, ends exclusive, in `u64`).
- `VoxelChunks::apply_within(edit, rect) -> EditReceipt`: `apply` with its box intersected with
  `rect`; `apply` now calls the same private loop, so its behaviour and bytes are unchanged.
- `VoxelEdit`, `EditShape` and `EditOp` derive `Reflect` under pinned paths
  `euc_voxel_data::VoxelEdit`, `euc_voxel_data::EditShape` and `euc_voxel_data::EditOp`;
  `ChunkEdits` keeps `euc_voxel::ChunkEdits`.
- `ChunkRegion` (`new(field, chunk_size, rect, texels)`, `VoxelChunks::region(rect)`; `chunks`,
  `contains`, `chunk_area`, `chunk_count`, `max_encoded_len`): a rectangle of whole chunks inside
  the field, chunks of 1 to `MAX_REGION_CHUNK_SIZE` (256) pixels, at most 65,535 chunks with
  coordinates that fit a `u16`.
- `MVCE` (`CHUNK_EDITS_MAGIC`, `CHUNK_EDITS_VERSION` = 1): `encode_chunk_edits(region, edits)
  -> Result<Vec<u8>, VoxelError>` and `decode_chunk_edits(bytes, region) -> Result<Vec<ChunkEdits>,
  VoxelError>`, the layout the expansion gives, only edited chunks listed. The decoder refuses
  each case the scope lists, plus another magic or version, a chunk count above the region's
  chunks, every count above the bytes left (checked before anything is reserved), and a chunk
  listed with no edit; the encoder refuses the same entries through the same check, so each
  region state has one encoding. `VoxelChunks::region_edits(region)` and
  `load_region_edits(region, edits)` (absolute: unlisted chunks go back to their base; all
  checked first, so a refusal changes nothing). `load_chunk_edits`' checks moved into a private
  `check_chunk_edits` that the region load also runs; its behaviour is unchanged.
- The base hash: `fnv1a64(bytes)`, `region_base_hash(field, texels, rect)` and
  `VoxelChunks::region_base_hash(rect)` (over the chunks' base, so edits do not move it), over
  the rect's four `u32`s, a texels byte, every height as an `i32` (-1 a hole) row by row, then
  every RGBA row by row when texels are held.
- `euc_reflect` now reflects `i8` and `i16` (as `Value::I32`): `EditOp::Raise(i16)` needed it for
  the derive. Reflection spec, Implementation status (VOX-08b).

Tests: `tests/replication.rs` has `apply_within_regions_equals_apply` (64 fixed edits, every
shape by every op, across the regions' corners, past the field's edges, over the narrow last
chunks and with `u32::MAX` shapes, plus 400 seeded, on region tilings and a tiling that cuts
chunks, with 0 and 2 levels; state and receipt equal after every edit),
`mvce_round_trips_and_has_one_encoding` (the layout pinned byte for byte),
`the_encoder_refuses_entries_the_decoder_would`, `a_region_is_whole_chunks_inside_the_field`,
`catch_up_then_batches_equals_live`, `region_base_hash_vectors` (FNV-1a's own vectors and pinned
region hashes, each checked against an independent implementation when written) and
`edit_types_reflect_under_their_pinned_paths`. `tests/alloc.rs` (no libtest harness, a
`CountingAllocator`) has `damaged_mvce_never_panics_and_reserves_no_more_than_it_holds` (every
case the ruling lists, every truncation and trailing byte of 38 good inputs) and
`mvce_seeded_damage_is_refused_or_reencodes_identically` (100,000 seeded mutations through the fuzz
target's own entry; one allocation at most 4 times the input plus 256 bytes, all held at most 5
times). The fuzz target `mvce_decode` in `engine/fuzz` calls the tests' fixture
(`tests/common/mod.rs`, by path, as the replication targets do); `tests/fuzz_seeds.rs` writes and
checks its four seeds. `euc_reflect/tests/derive.rs`: `narrow_signed_integers_round_trip`. Every
existing `euc_voxel`, `euc_voxel_bake` and `euc_reflect` test and golden is unchanged. Module
spec, Implementation status (VOX-08b).

Provisional on: VOX-08a (done).

Choices, each made here:
- **The coders take the region.** The expansion sketched `encode_chunk_edits(&[ChunkEdits])`
  and `decode_chunk_edits(bytes)`; V11 gives the decoder the region, and the encoder takes it
  too, so the two share one check and "one encoding" holds by construction, not by a test alone.
- **A region is whole chunks.** `ChunkRegion` refuses a rect that cuts a chunk, so "a chunk
  outside the rect" is exact; `apply_within` takes any rect, since a slice needs no chunks.
- **Unedited chunks are never listed**, and a listed one with no edit is refused: one encoding
  for an unedited chunk, and the smallest entry (18 bytes) bounds the chunk count.
- **Reflect paths at the crate root**, `euc_voxel_data::…`, not the default `…::edit::…` and not
  `euc_voxel::…`: the types are new to reflection with no saved name to keep, and the root is
  where they are named; `ChunkEdits` keeps its older pin.
- **`i16` reflected in `euc_reflect`** rather than a hand-written `Reflect` for `EditOp`: a
  hand-written impl would be `Opaque`, which the replay privacy check refuses ("not described").
  This touches `euc_reflect` (L0, the reflection spec's), which is not a protected path.
- **The base hash includes the rect and whether texels are held**, so a client with the right
  heights but a different region layout or no texels still mismatches.
- **`fnv1a64` is public**, so the net crate's descriptor checks use the same hash.

Still open:
- Deferred to the net crate: the fuzz target `voxel_page_assembly` and its seeds, now VOX-08e's
  (catch-up), since VOX-08d was split. Page assembly (`VoxelRegionPage`'s `page`, `pages` and `seq`, the follow's
  `Assembling` state, V12's page bounds) lives in `euc_voxel_net`, which does not exist yet; the
  data side it ends in (decode, then `load_region_edits`) is in `mvce_decode`, which loads every
  accepted input twice as a catch-up. `catch_up_then_batches_equals_live` is built here on the
  data alone (the server's batches and seqs kept by the test); the same over the network is
  VOX-08e's late-joiner tests. The `client_rpc` voxel seeds need VOX-08d's registry and are its.
- Person check (delegated reflection owner, Decision Maker, 2026-12-08): met; the change to `euc_reflect` (a new `Reflect` for `i8` and `i16`) approved (batch50-ruling.md B3).
- Person check: the board was not updated; the `eucalyptus` MCP server does not connect in
  these containers.
- The VER-07 per-crate fuzz test (`tests/fuzz.rs`) was not extended: neither the ruling nor
  the expansion asks for it.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch50-ruling.md` B3: MARK; record `reviews/done-sweep/VOX-08b.md`, built in #859 (`c8bd78c8`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `tests/alloc.rs` at L15477 and L15479). Every dependency is `done`.

### VOX-08c Server field source from the bake

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | VOX-08a, VOX-06 | done |

**Goal.** Split from VOX-08 (`reviews/p4m-b16-vox08-plan-ruling.md` V1, V24, Q6); no longer
optional. The server's base field comes from the same cooked `MVXB` the clients load, so
server and clients start from one base.

**Scope.** Move `MVXB`'s header and its heights and field-texels parse into `euc_voxel_data`,
skipping the meshes, and have `euc_voxel`'s baked reader (`BakedVoxels::decode`) call it, so
there is one parser, not two. A game that builds its field in code instead stays safe through
VOX-08b's base hash, checked against the field descriptor in VOX-08d.

**Tests.** A baked file read by the new reader gives the same field and texels as
`BakedVoxels::decode`; the bake goldens (`euc_voxel/tests/baked.rs`) are unchanged; damaged
headers and heights never panic the reader.

**Spec.** [voxel.md](../../modules/rendering/voxel.md) (the bake processor); the ruling's V24
and Q6; VOX-06.

**Built.** `euc_voxel_data/src/baked.rs`: `BakedBase` (the field, chunk size, levels,
voxel size, step, the bottom and merge flags, and the field's texels) with `read`, `image` and
`chunks`; `BAKED_MAGIC` and `BAKED_VERSION` moved here (`euc_voxel` re-exports them). The base
parse, header to atlas texels, is one hidden `read_baked_prefix` that `BakedVoxels::decode`
calls before it reads the chunks' meshes with its own reader from `chunks_at`, so the checks and
their order are the ones decode had. The level image sizes are one hidden `lod_image_sizes`
that `ChunkMeshing::lod_image_sizes` calls. `VoxelParams::check` still runs in decode; the
shared reader repeats its rule (finite, above 0) because `VoxelParams` is `euc_voxel`'s. Tests in
`euc_voxel/tests/baked.rs`: `a_servers_read_of_the_base_matches_the_clients_decode` (four
fields: field, layout, parameters, texels and chunks equal) and
`damaged_baked_bytes_never_panic_the_servers_read` (every cut of the base refused, the base
alone read, 20,000 damaged files: whatever a client decodes the server reads the same base
from); the VER-07 fuzz target `voxel_baked` also reads every input with `BakedBase::read`. The
bake goldens and every other `euc_voxel` and `euc_voxel_bake` test are unchanged. Module spec,
Implementation status (VOX-08c).

Provisional on: VOX-06, VOX-08a (both done).

Choices, each made here:
- **The server does not read the meshes.** The scope says to skip them; a file with damaged
  meshes loads on a server and is refused by every client, which is the clients' failure to
  report, not a different base.
- **The texels are copied out of the atlas** (the field's image only), so `BakedBase` holds
  no level images.

Still open:
- Person check: the board was not updated; the `eucalyptus` MCP server does not connect in
  these containers.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch50-ruling.md` B4: MARK; record `reviews/done-sweep/VOX-08c.md`, built in #857 (`02cbf2cd`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### VOX-08d Replicated voxel edits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | VOX-08b, VOX-08c, REPL-05, REPL-06, REPL-10 | done |

**Goal.** Split from VOX-08 (`reviews/p4m-b16-vox08-plan-ruling.md` V1). Its expansion
(`plans/p4m-b16-vox08d-expansion.md`) was past M, so the delegated review
(`reviews/p4m-b16d-vox08d-plan-ruling.md`) approved a split. This package is the net crate and
the live edit stream; catch-up and resync are VOX-08e.

A client asks the server for a list of `VoxelEdit`s. The server checks it and applies it. It
sends the accepted edits in one ordered stream per region to every client the region reaches.
Each client applies them with the same result (VOX-05's encoding and determinism).

**Off by default (R2).** This package alone could not serve a real session: edits replicated with
no catch-up or resync, which VOX-08e added, removing the gate.
- A late joiner, a re-entered edited region, a dropped multicast and both R1 cases leave a client
  at its base, and in the tail cases silently.
- `add_voxel_server` and `add_voxel_follow` exist only under a non-default cargo feature
  (`unfinished-sync`), with the tests built under it. Clippy, the tests and `check-server` run
  over the gated code with the feature on.
- VOX-08e removes the feature in the same PR that adds catch-up and resync.
- On a detected gap the client logs a warning once per region.

**Convergence claim (R1).** It converges only for:
- clients whose every region spawned on `events` before its first edit;
- a link with no dropped multicast;
- a replay from tick 0.

The never-edited rule is kept as a saving that VOX-08e keeps, not as this package's convergence
proof. The stale join spawn and the held despawn re-entry are VOX-08e's.

**Scope.** A new crate `euc_voxel_net` with the ruling's conditions written in.
- **Placement.** L4 beside `euc_gameplay_net`, in `crates/rendering/`, owned by the voxel spec
  (V23). `side = "shared"`, never depending on `euc_voxel`.
- **Wire types (V7, R5).** All four RPCs, all reliable, in `euc_voxel_net::wire::v1`, so the
  Hello hashes and the new pin move once:
  - `VoxelEditRequest` (to server, 8 a second);
  - `VoxelEditBatch` (multicast);
  - `VoxelRegionPage` (to client);
  - `VoxelResync` (to server, 2 a second).

  There are also two components: `NetVoxelRegion` on each region entity and `NetVoxelField` on
  each field's descriptor entity (global class).
- **The `wire::v1` docs (R5)** define every field of `VoxelRegionPage` and `VoxelResync`, and how
  VOX-08e uses them, because 08e changes no wire type, no hash and no meaning:
  - `seq` is the region's seq when the catch-up was encoded;
  - `page` counts from 0 of `pages`;
  - the pages' bytes, joined, are one MVCE encoding of the region at that seq;
  - `have` is the client's last applied seq.
- **Interop (R5).** The PR states that an 08d end and an 08e end share a Hello and interoperate
  safely:
  - an 08d client drops pages and stays `Unsynced`;
  - an 08e client against an 08d server never gets pages and stays `Unsynced` on edited regions.
- **Regions and seq.** Regions are replicated entities with an ordered `seq` each, which never
  wraps: past `u32::MAX` the region refuses as `"busy"` (V14). `net_region_chunks` is in
  `VoxelNetDesc`, not a setting (V17). "Synced" is keyed on what multicast reaches, through the
  read-only `ReplicationServer::multicast_reaches` and `queued_rpcs` (V4), which go into the
  replication spec's API block.
- **Region cap (M2).** A named constant `MAX_REGION_PIXELS` (65,536) caps a region's pixel area,
  and so the page assembly bound (V12).
  - Registering a field refuses one whose region is above it. The region is `(region side ×
    chunk_size)²` pixels, with the side in chunks from `VoxelNetDesc` (1 to 32), so a region is
    at most 256 pixels a side (`reviews/p4m-b16b-pr859-review.md` M2).
  - The check runs on both ends, in `add_field` and `VoxelNetFields::insert`.
  - `ChunkRegion::new` allows more, which is right for the data type; the cap is the net crate's,
    and the module spec says so.
- **The descriptor and the fold (V16, R4).**
  - The per-region base hash is on `NetVoxelRegion`, sent with the spawn. `NetVoxelField` carries
    one fold.
  - The fold is FNV-1a-64 over `width`, `height`, `chunk_size`, `region_chunks`, `texels`, then
    each region's `region_base_hash` as a little-endian u64, regions in row-major order (y, then
    x). It is defined in the module spec and pinned by a test.
  - The client checks the fold before following any region. A per-region hash that disagrees
    after the fold matched is a `Mismatch` for the whole field.
  - The descriptor's caps are clamped on the client to its own constants
    (`MAX_EDITS_PER_REQUEST`, `MAX_REGION_PIXELS`).
- **Validation.** Stage 1 runs in the ruling's order: field, count, outside the field, area and
  side, texels, region, then the policy last on the clipped bounds. The reason strings are stable
  and listed in the module spec (V5). The side check bounds fan-out to `MAX_EDIT_REGIONS` (4),
  and the sender is charged area plus a per-slice weight (V8).
- **Every server-side cap (R3).**
  - The request and resync rates.
  - The pixel budget with slice cost.
  - A bounded backlog, `MAX_PENDING_EDIT_BYTES`, that refuses as `"busy"` (V10). Also a
    per-connection share of it, `MAX_PENDING_EDIT_BYTES / 4`, so one client cannot turn every
    honest edit into `"busy"`.
  - `MAX_TICK_BATCHES`, so a split batch's seqs go in one send (V14). A group waiting behind the
    game's multicasts is counted in `VoxelNetStats`.
  - "busy" is checked before the pixel bucket is charged, so a busy request costs the sender
    nothing; the client's own bucket keeps the same order.
  - `VoxelResync` with an unknown field or region is refused here, with `"voxel: unknown field"`
    and `"voxel: unknown region"`. The handler only counts, and its inbox is drained every tick.
- **Pacing (V9, R6).** Pacing is by bytes as a share of the replication budget:
  `voxel.net_edits_kbps`, with the runtime clamp in integer math that warns once. The module spec
  gives the amplification figures computed from the constants and the RPC header bits.
- **Memory (V13).** The server's bounds are listed in the module spec. `VoxelNetStats` rows and
  buckets are pruned on disconnect, and idle ticks allocate nothing. The sync pass allocates
  nothing; its cost at 64 clients × 1,024 regions is measured and recorded in the CPU row. A
  follow-up WP is filed if it is over 0.25 ms a send (R9).
- **Replay (V18, R9).** A seek shows the base: the follow resets a field when its descriptor
  proxy's `Entity` changes, not its `NetEntity`. File the follow-up for voxel region state in
  replay keyframes.
- **Settings (V17, R7).** These rows:
  - `voxel.net_max_edits_per_request` (1 to 43);
  - `voxel.net_max_edit_area`;
  - `voxel.net_pixels_per_s`, with a minimum of at least 512 (one pixel edit costs 1 + 256);
  - `voxel.net_edits_kbps`, with its `NoMoreThan` rule against `repl.budget_kbps_avg`.

  `request_edits` returns `TooLarge`, not `Budget`, for a request that costs more than the
  client's whole bucket.
- **Policy.** Drain refusals are counted in `VoxelNetStats`, not in anti-cheat (V19). There is no
  client prediction (V22).
- **The PR (V20).** It states what is untouched, and quotes `cargo tree -p euc_voxel_net -e
  normal`, with the required `LEAN` row in `xtask/src/server.rs`. It shows
  `cargo doc -p euc_voxel_net --no-deps` clean under `-D warnings` and the fuzz clippy clean for
  its new fuzz code. Docs as V21 lists them.

**Tests.** In `tests/edits_net.rs`, `tests/codec.rs`, `tests/alloc.rs` and `tests/fuzz_seeds.rs`,
as the expansion's 3.14 lists them:
- two clients converging within R1's limits;
- rejected edits changing nothing, including `u32::MAX` shapes and a policy that sees the clipped
  bounds;
- malformed MVED bytes disconnecting, and an unknown `MVED` version as `Malformed`;
- the request flood rate-limited;
- the pixel budget, with busy costing nothing and `TooLarge`;
- oversize requests;
- at most four regions an edit;
- a bounded per-peer byte rate, reporting the measured bytes a slice;
- the backlog cap and its per-connection share as `"busy"`;
- batches past the multicast cap keeping their order;
- sync waiting for multicast reach;
- an edited region not followed before its catch-up;
- a mismatched base or chunk size refused loudly, through the fold, and the fold pinned;
- field registration refusing a region past `MAX_REGION_PIXELS`;
- a resync flood drained and counted;
- a gap warning once per region;
- the batch recording without a replay listing;
- a replay from the start converging;
- a seek showing the base, including across a reconnect;
- stats pruned on disconnect;
- the schema-hash pin with the versions asserted;
- the codec round trips;
- idle ticks and the sync pass allocating nothing;
- the `client_rpc` voxel seeds.

Replication's `tests/rpc.rs` covers the two accessors.

Two of these were replaced by design in later WPs: the seek's base by REPL-41's keyframe state, the edited region's wait by VOX-08e's catch-up.

**Person checks (R10).**
- P1: `"euc_voxel_net": 4` in `engine/layers.ron`, with no peer edge; architect, at the PR.
- P2: `schema_hash` gains the four RPCs, and `class_table_hash` gains `voxel_region` and
  `voxel_field`. The new voxel pin gets G4-style approval at the PR. These do not move:
  - replication's `GOLDEN_SCHEMA_HASH` (0x5f4d_4646_54a5_c365);
  - replication's `GOLDEN_CLASS_TABLE_HASH` (0x9616_7566_35c0_7350);
  - `euc_gameplay_net`'s pins.
- The two replication accessors are additive and read-only. `euc_voxel_net` is not under
  `engine/crates/*/euc_net_*/**`.
- Met (delegated, Decision Maker, 2026-12-08): P1 and P2 approved at PR 864's review, standing for the row and pins as merged (batch51-ruling A1).

**Gate.** The full `cargo run -p xtask -- ci`, with the log in the PR.

**Spec.** [voxel.md](../../modules/rendering/voxel.md) (Integration points: replication);
replication spec (events, relevance, RPCs); `reviews/p4m-b16-vox08-plan-ruling.md` V3 to V22,
P1 and P2; `reviews/p4m-b16d-vox08d-plan-ruling.md` R1 to R7, R9 and R10;
`plans/p4m-b16-vox08d-expansion.md` sections 2 and 3.

**Built.** `euc_voxel_net` in `engine/crates/rendering/euc_voxel_net`, L4, `side =
"shared"`, `"euc_voxel_net": 4` in `engine/layers.ron` with no peer edge, and a `LEAN` row in
`engine/xtask/src/server.rs` (no `euc_voxel`, renderer, RHI, materials or wgpu). Edits replicate;
catch-up and resync are VOX-08e's, which removed the gate below.
- **The gate (R2).** The server and the follow (`add_voxel_server`, `add_voxel_follow` and what
  they use) are built only under `unfinished-sync`, off by default. The crate's dev-dependency on
  itself with the feature turns it on for its own tests, so the workspace clippy
  (`--all-targets`) and `cargo test` build, lint and test the gated code with no change to
  `engine/ci/pre-merge.ron`. `xtask check-server` gained `check_unfinished` (the `UNFINISHED`
  table, with two unit tests): no workspace crate's normal build with its default features turns
  the feature on. Without the feature the validator refuses every request as
  `"voxel: unknown field"`, since no server exists.
- **Wire (R5).** All four RPCs and both components in `wire::v1`, every field documented with
  how VOX-08e uses it. The derive has no arrays, so region coordinates and rects are flat fields
  (`region_x`, `region_y`, `rect_x` to `rect_h`), not `[u16; 2]` and `[u32; 4]`. Hashes are `i64`
  bit patterns. Hello hashes: a registry with only `register_voxel_replication` (40 m regions)
  has `schema_hash` 0xa4f8_275e_42db_e260 and `class_table_hash` 0xc27f_e621_4cc8_e9b8, pinned
  by `the_voxel_types_pin_the_schema_hash` beside `EDITS_VERSION == 2` and
  `CHUNK_EDITS_VERSION == 1`; an empty registry's are 0x35b7_7be6_0a4b_e5ac and
  0x2d68_33f1_e1b0_3e66. Replication's `GOLDEN_SCHEMA_HASH`, `GOLDEN_CLASS_TABLE_HASH` and
  `euc_gameplay_net`'s pins are unchanged. A client without the voxel registry, or with another
  region radius, is refused at `Hello`.
- **Replication.** Two read-only accessors, `ReplicationServer::multicast_reaches` (built on
  `sendable`, what multicast delivery uses) and `queued_rpcs`, in the replication spec's API
  block; no behaviour changed. Their tests are `multicast_reaches_is_what_multicast_uses` in
  `tests/relevancy.rs` (its spatial and fault helpers are there, not in `tests/rpc.rs`) and
  `queued_rpcs_counts_the_queue` in `tests/rpc.rs`.
- **Settings.** `voxel.net_max_edits_per_request`, `voxel.net_max_edit_area`,
  `voxel.net_pixels_per_s` and `voxel.net_edits_kbps`, all live (`VoxelNetParams::apply_setting`
  reads each), with the `NoMoreThan` rule against `repl.budget_kbps_avg`; the runtime clamp to
  half of it warns once.
- **Choices made here.** `request_edits` takes `&mut World` (the client's pixel bucket lives in
  the follow's resource). A client's bucket refills by the server ticks it has heard, which
  advance with snapshots and events, so a session with no snapshot traffic at all holds it; the
  tests' sessions carry one moving pawn, as a game has. A client that sees a region spawn as
  unedited and its first batch in one receive (latency bunching) still follows it: an `Unsynced`
  region at its base takes seq 1, since the base and seq 1 are the server's state at 1.
  One disagreement follows (`reviews/p4m-b16d-pr864-review.md` C4): a region whose spawn goes in
  the same send as its first batch is not reached at that send's sync pass, so the server never
  syncs it (from the next pass `edited` keeps it unsynced), while the client, having applied seq
  1, is `Synced { 1 }`. The client follows every later batch, since multicast reaches it, but its
  own requests there are refused as `"voxel: region not relevant"` (`Invalid`, at `Info`) for as
  long as the region stays in view. Safe behind the gate; VOX-08e's catch-up syncs it, and its
  test is `a_region_spawned_with_its_first_batch_takes_edits_after_its_catch_up`.
  `VoxelNetError` gained `Refused` (a client-side check's stable reason) and `Registry`.
- **Measured.** The sync pass (the whole idle flush) at 64 clients × 1,024 regions: 0.75 ms a
  send optimised, in a cloud container, over R9's 0.25 ms, so VOX-12 is filed. Each peer's voxel
  bytes over 10 s at 4 KB/s: 41,140 (the bound is 40,960 plus one group), 23.4 bytes a slice.
- **Follow-ups filed.** REPL-41 (voxel region state in replay keyframes, V18) and VOX-12 (the
  sync pass's cost, R9).

Not verified here: the full `cargo run -p xtask -- ci` (run by the coordinator), Miri, the
determinism double run, cargo-deny, `check-server` with the feature on (the tests build it on;
no non-test build may), and instrumented `cargo fuzz` runs (the `client_rpc` target built and
ran its seeds and 40 s of uninstrumented inputs). Person checks P1 and P2 stand.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch51-ruling.md` A1: MARK; record `reviews/done-sweep/VOX-08d.md`, built in #864 (`ab120d1d`), merged tree = #864's head, approved at `reviews/p4m-b16d-pr864-review.md` (P1, P2; C2 and C4 met, C3 moot), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### VOX-08e Voxel catch-up and resync

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | VOX-08d, VOX-12 | done |

**Goal.** Split from VOX-08d (`reviews/p4m-b16d-vox08d-plan-ruling.md`). A client that joins late,
re-enters a region, or misses a batch gets the region's chunk edits as an absolute catch-up, and
then follows the live edits. That makes replicated voxel edits fit for real sessions, and the
package removes VOX-08d's off-by-default gate. It changes no wire type, no hash and no meaning,
and adds no layer row.

**Scope.**
- **Server catch-up.** A region that is reached, not synced and edited starts a catch-up, one in
  flight per client (V3). A region never edited is synced at once, as in VOX-08d.
- **Snapshot once (V15).** The catch-up is encoded once, at the region's seq when it starts, and
  held until every page is queued. It is never re-read from live state. Batches after that seq go
  out as multicasts in the meantime.
- **Paging (V9).** Pages go with `send_rpc_to` only while `queued_rpcs(conn)` is below 16, under
  `voxel.net_catchup_kbps`. `RpcQueueFull` means wait. The rates' sum is at most half of
  `repl.budget_kbps_avg`: the V-T13 test plus the runtime clamp. The server holds at most one
  region's catch-up bytes per client (V13).
- **Resync (V3).** It is honoured only for a region that is reached and synced for the sender,
  which it unsyncs so a fresh catch-up follows. Otherwise it is ignored and counted, never
  `Invalid`.
- **Client pages (V12).** Assembly is keyed by `(field, region, seq)`, one at a time. A page
  whose seq is above the region's seq starts an assembly, even in `Synced`; that fixes both R1
  cases. These are refused and counted, and each drops the assembly and sends a resync:
  - `pages` above `ceil(max_mvce_bytes(rect) / MAX_PAGE_BYTES)`;
  - `page >= pages`;
  - a duplicate page;
  - a change of `pages` within one seq.

  A page for a region with no proxy is dropped and counted with no resync: the server has
  already abandoned that catch-up or is about to (V12; the plan ruling's G8).
- **No resync loop (R8).** A page whose seq is at or below a `Synced` region's seq is dropped
  without a resync, and it does not count as a refusal.
- **Buffering (G4).** Only the region being assembled buffers batches, bounded in bytes by
  `MAX_ASSEMBLY_BUFFER_BYTES`. On overflow the buffer is cleared, the assembly finishes and the
  region resyncs at the run's end.
- **Resync sending.** On a gap the client resyncs, under its own rate bucket. `RpcNotConnected`
  (a replay) leaves the region at its base.
- **Removing the gate (R2).** The `unfinished-sync` feature goes. The module spec's
  Implementation status, `progress.md` and VOX-08d's note drop "not for sessions with late
  joiners".
- **Settings.** The `voxel.net_catchup_kbps` row and its `NoMoreThan` rule.

**Tests.** In `tests/catch_up_net.rs`, as the expansion's 4.3 lists them:
- R1's two cases: `a_join_spawn_edited_in_flight_converges` and
  `a_held_despawn_reentry_converges`;
- R8: `a_page_at_or_below_the_seq_is_dropped_without_a_resync`;
- the same-send case of VOX-08d's seq-1 choice (`reviews/p4m-b16d-pr864-review.md` C4):
  `a_region_spawned_with_its_first_batch_takes_edits_after_its_catch_up`;
- two clients converging over a bad link;
- honest clients never refused over the bad-link seeds;
- a late joiner;
- a region entering relevance mid-edit;
- leaving and re-entering a region;
- a region relevant before its spawn;
- the hysteresis edge;
- a dropped multicast resyncing;
- a buffer overflow resyncing;
- resync rate and cost;
- the catch-up's budget share (V-T13);
- a stalled client never filling its RPC queue;
- a catch-up as one snapshot;
- pages past the region's bound refused (each V12 refusal);
- catch-up memory at one region.

`tests/alloc.rs` gains an assembly in flight and a full buffer. The fuzz target
`voxel_page_assembly` goes in `engine/fuzz`: pages and batches fed to the follow, with seeds
written by `tests/fuzz_seeds.rs` (deferred from VOX-08b).

**Person checks.** None protected. The PR repeats V20's untouched list and the `cargo tree` quote.

**Gate.** The full `cargo run -p xtask -- ci`, with the log in the PR.

**Spec.** [voxel.md](../../modules/rendering/voxel.md) (Integration points: replication);
`reviews/p4m-b16-vox08-plan-ruling.md` V3, V9, V12, V13 and V15;
`reviews/p4m-b16d-vox08d-plan-ruling.md` R1, R2 and R8; `plans/p4m-b16-vox08d-expansion.md`
section 4; the expansion `plans/p4m-b17-vox08e-expansion.md` and its ruling
`reviews/p4m-b17-vox08e-plan-ruling.md`, whose G1 to G8 are part of this scope.

**Built.** Built on main after VOX-12, to the ruling's G1 to G8, in two commits: the
catch-up with the gate still on, then the gate's removal.
- **Server (G1, G3).** One catch-up a client, in a row with its byte bucket and region cursor,
  pruned with the connection. The flush runs, in order: the prune; the full-queue rule (a client
  whose queue is at `MAX_QUEUED_RPCS` has every region the last flush multicast to it unsynced);
  the sync pass, which also marks each client's round-robin candidate and abandons a catch-up
  whose region is no longer reached; the starts, at most `MAX_CATCHUP_STARTS_PER_FLUSH` (4) a
  flush, clients taking turns from a cursor, each only when page 0 can go now and the region's
  `max_encoded_len()` fits under `MAX_CATCHUP_BYTES_HELD` (16 MiB), charged before the encode,
  and nobody after a client that does not fit; the paging under `voxel.net_catchup_kbps`, with
  the queue watermark and the `CATCHUP_STALL_SECONDS` (5) abandon; then the batches. A debug
  assertion checks that the bytes held are the sum of the live charges. The resync handler
  honours a resync for a region synced for the sender and not its catch-up in flight, and
  ignores and counts the rest; its `have` is not read.
- **Client (G2, G4, G5).** One assembly, keyed by field, region and seq: pages in order, page 0
  always a fresh start, a refused run's resync re-armed at its end, a new or lost proxy dropping
  the assembly and buffer, a replaced assembly leaving its region `Unsynced`. Only the region
  being assembled buffers, within `MAX_ASSEMBLY_BUFFER_BYTES` (4 MiB, a constant: a client cannot
  know the server's clamped rates without a wire change); no batch is applied past a gap.
  `send_voxel_resyncs` sends the flags under the client's own bucket from a cursor;
  `add_voxel_follow` registers it as a `NetSend` callback (`RESYNC_ORDER`, before replication's
  send).
- **Settings and pacing (G8).** `voxel.net_catchup_kbps`, Int 1 to 256, default 16, live, with
  its `NoMoreThan` rule. The edits are clamped to half of `repl.budget_kbps_avg` less 1 KB/s, so
  the catch-up's 1 KB/s floor comes out of the edit share and the sum is at most half at every
  budget from 8; `a_catch_up_stays_within_its_budget_share` checks the default budget and 8.
- **Docs (G7, G8).** `VoxelNetFields::chunks_mut` and the module spec's Integration points say
  that editing the server's chunks outside the stream breaks catch-up too. `wire::v1` gains the
  restart line and its docs are in the present tense; no name, field or hash changed
  (`the_voxel_types_pin_the_schema_hash` passes unchanged).
- **The gate (R2, E7).** The `unfinished-sync` feature, the crate's dev-dependency on itself
  and every `cfg` on it are gone. `xtask check-server` keeps `check_unfinished` and its unit
  tests with an empty `UNFINISHED` table, and the workspace test's lean count follows it.
  BUILD-36's scope drops its `voxel net clippy, feature off` step.
- **Tests.** `tests/catch_up_net.rs`, 24 tests: every name the WP lists, plus
  `a_late_joiner_gets_the_regions_chunk_edits`, `a_batch_is_never_applied_past_a_gap`,
  `a_dropped_last_batch_converges` (G3), `a_stalled_client_holds_no_catch_up_bytes` (G1's stall),
  `a_refused_run_resyncs_only_after_it_ends` and
  `a_catch_up_restarted_at_the_same_seq_converges` (G2), and
  `a_catch_up_converges_under_a_full_edit_stream` (G4). The buffer-overflow test reaches the
  4 MiB cap through the follow's arrival entry, since no fixture link carries 4 MiB inside one
  catch-up; the memory test uses a region at `MAX_REGION_PIXELS` so the 16 MiB cap binds. In
  `tests/edits_net.rs` four VOX-08d tests whose premise was a region left `Unsynced` now expect
  its catch-up (`an_edited_region_is_followed_after_its_catch_up`, the reconnect half of
  `a_seek_shows_the_base_not_stale_state`) or run without resyncs (`a_gap_warns_once_per_region`),
  `an_edit_of_a_region_not_synced_for_the_sender_is_refused` keeps the refusal check, and the
  pairwise model takes a pair from the server only when a catch-up completed that send.
  `tests/alloc.rs` asserts the allocation forms: a flush where a catch-up waits allocates
  nothing and a page sent allocates 3 times; a follow tick with an assembly in flight and no
  new page, and one with a full buffer, allocate nothing.
- **Fuzz (G6, E11).** `server_rpc` gains the voxel registry against a voxel server (flag bit 1):
  the receive, then the drain and the resync handler through the hidden `server_arrivals`.
  `voxel_page_assembly` feeds the follow raw and true pages, batches, gaps, proxy despawns and
  respawns and field resets, and asserts the bounds and that a loaded catch-up is the reference
  region. Both read the fixture in `tests/common/fixture.rs`; `tests/fuzz_seeds.rs` writes their
  seeds and runs each through the target's entry.
- **Choices made here.** A region never edited has no catch-up, so a client `Unsynced` on one
  has nothing to resync with; an honest client never gets there (only a page the server never
  sent puts it there). The bad-link test paces each client's requests at about half the request
  limit: at the full limit, a loss burst on a 20% link landed enough requests together that the
  server's two-second bucket refused one as `RateLimited` (seed 3). That is replication's
  limiter seeing arrival bunching, not a voxel refusal, and is noted for the review.
- **Review conditions (`reviews/p4m-b17-pr878-review.md`).** C1: the full-queue rule also
  abandons a client's catch-up whose region the last flush multicast to it
  (`catchups_unsynced_on_full_queue`), since its buffer may lack that batch; a fresh catch-up
  follows (`a_dropped_last_batch_during_a_catch_up_converges`). C2: while a start waits on the
  cap, a catch-up that has run past `CATCHUP_STALL_SECONDS` plus `CATCHUP_SLOW_FACTOR` (4) times
  its pages' time at the clamped catch-up rate is abandoned (`catchups_slow`), and the waiting
  client keeps the turn (`slow_readers_cannot_hold_the_catch_up_cap`: 22 clients on
  `MAX_REGION_PIXELS` regions let one page through every 4.5 s, and an honest joiner behind them
  converges within the bound). C3: a region still `Unsynced` with no assembly
  `RESYNC_RETRY_SECONDS` (3) after its resync was sent, with its proxy and no refused run in
  flight, asks again (`resyncs_retried`; `a_refused_resync_is_sent_again`, where the server drops
  the first resync as replication would refuse one). Each test fails without its fix. Note 1:
  `two_clients_at_the_full_request_rate_converge_over_a_bad_link` keeps the full rate over the
  same seeds, asserting convergence, no `Protocol` or `Invalid`, and at most one request in 10
  refused as `RateLimited`, and prints the counts; replication's `Rpc::MAX_PER_SECOND` doc no
  longer claims an honest client is never refused, and REPL-42 (security) sets the burst. N1: a
  batch buffers only into the assembly of its own region. N3: `check-server` prints the
  unfinished-feature count.

Not verified here: the reference machine, and instrumented `cargo fuzz` runs beyond the short
runs in the PR.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch53-ruling.md` B3: MARK WITH FILING (VER-45, a nightly `cargo fuzz` run); the reference machine is VER-20's VOX-08e line; the ruling's 120 s `cargo fuzz` runs of `voxel_page_assembly` and `server_rpc` at 0d563740's tree, exit 0 with no artefact (batch53-ruling Q3); record `reviews/done-sweep/VOX-08e.md`, built in #878 (`efb1b591`), filed in #861 (`f10b246d`), merged tree = #878's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### VOX-12 The voxel sync pass's cost

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | VOX-08d | done |

**Goal.** Filed by VOX-08d under `reviews/p4m-b16d-vox08d-plan-ruling.md` R9. The server's sync
pass, the first step of `flush_voxel_server`, asks `ReplicationServer::multicast_reaches` once
for every client and every region on every send. At 64 clients × 1,024 regions the idle flush
measured 0.75 ms a send optimised in a cloud container, against the 0.25 ms R9 sets.

**Scope.** Bring the idle flush under 0.25 ms a send at 64 clients × 1,024 regions on the
reference machine, allocating nothing, with the same synced sets after every send: for example
asking replication only about regions whose reach can have changed since the last send, or one
lookup a client instead of one a pair. Any new replication accessor is read-only and goes into
the replication spec's API block.

**Done when.** `the_sync_pass_cost_at_64_clients_and_1024_regions` reports under 0.25 ms on the
reference machine and its figure is in the module spec's CPU row; `cargo test -p euc_voxel_net`
and `cargo run -p xtask -- ci` pass.

**Review.** Networking code gets a person's review.

**Spec.** [voxel.md](../../modules/rendering/voxel.md) (Performance budgets, Integration points:
replication).

**Built.** Plan `reviews/p4m-b17-vox12-plan.md`, approved with conditions 1 to 5.
- **Replication: one read-only accessor.** `ReplicationServer::multicast_reached(conn)` yields
  every entity a multicast queued now would reach on `conn`, in ascending `NetEntity` order: the
  client's relevant list (grace included) filtered by the same `sendable` rule
  `multicast_reaches` uses. `None` for a connection that is not a client; allocates nothing;
  changes no state. `multicast_reached_is_the_set_multicast_reaches_is_true_for`
  (`euc_replication/tests/relevancy.rs`) checks the set and the strict order over 200 ticks with
  entities leaving past the grace, a held `Spawn` and a held `Despawn`.
- **The sync pass.** `VoxelNetServer` keeps `by_net` (every region's net and its index, sorted by
  net, rebuilt only when a region gains its net) and a bit a region for `edited`. Each client is
  one merge-walk of `by_net` against `multicast_reached`, which holds pawns and other entities
  between regions; the rules are VOX-08d's.
- **Equivalence.** `the_sync_pass_matches_the_pairwise_model_after_every_send` (`edits_net.rs`):
  two fields of 96 regions, the second added after 12 pawns so its nets sort after theirs, views
  moving every 20 ticks, a join, a reconnect, pawns despawned and spawned, a held `Spawn` and a
  held `Despawn`, and edits. Over 900 sends it checks every client's synced bit for every region
  against an in-test model that asks `multicast_reaches` pair by pair, and asserts that some
  reached list had a pawn between two regions. Two mutations of the walk (advancing past one
  non-region only, and dropping the `edited` check) each fail it. `tests/alloc.rs` already
  asserts that the idle flush, sync pass included, allocates nothing; it still passes.
- **Measured** in a cloud container, optimised: the idle flush at 64 clients × 1,024 regions went
  from 0.70 to 0.77 ms a send before to 0.110 to 0.114 ms after, under R9's 0.25 ms. The
  reference-machine figure is carried to VER-20. `prune`, which is O(clients²), takes about
  4 µs of that (0.107 ms with it removed), so it is filed as VOX-13 rather than changed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch52-ruling.md` B1: MARK WITH CARRY (VER-20, the reference machine's sync-pass figure); record `reviews/done-sweep/VOX-12.md`, built in #871 (`041b4cfb`), merged tree = #871's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### VOX-13 The voxel server's connection prune

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | VOX-12 | done |

**Goal.** Filed by VOX-12 (`reviews/p4m-b17-vox12-plan.md`, condition 3). `VoxelNetServer::prune`
asks `core.clients().any(..)` for every key of five per-connection maps on every send, which is
O(clients²): about 4 µs a send of VOX-12's 0.11 ms at 64 clients, measured in a cloud container.

**Scope.** Check the keys against the clients in one merge-walk each, since both are in
ascending `ConnectionId` order, allocating nothing; the rows kept and pruned stay the same.

**Done when.** `stats_are_pruned_on_disconnect` and `tests/alloc.rs` pass; `cargo test -p
euc_voxel_net` and `cargo run -p xtask -- ci` pass.

**Spec.** [voxel.md](../../modules/rendering/voxel.md) (Memory).

**Built.** Provisional on: VOX-12 (done).
- **The walk.** `prune` asks a `ClientWalk`, a peekable `ReplicationServer::clients()`, about
  each map's keys in ascending order: the early check is one `all_clients` walk a map, and each
  `retain` is one walk, since `BTreeMap::retain` visits keys in order. `stats.rejected`, keyed by
  (connection, reason), asks the same connection more than once in a row, which the walk
  answers the same. The `turn` check stays one scan of the clients. Allocates nothing.
- **Tests.** `stats_are_pruned_on_disconnect` and `tests/alloc.rs` pass unchanged.
  `a_middle_connection_is_pruned_and_the_others_kept` (`edits_net.rs`) drops the middle of three
  clients and checks both neighbours keep their refusal rows and synced sets. A walk that answers
  an equal key `false` fails both tests.
- **The order it relies on** (#887 review N1, N4). The replication spec's API block now says
  `ReplicationServer::clients()` yields ascending `ConnectionId`s and that this prune relies on
  it; `ClientWalk` debug-asserts both orders, the keys asked and the clients skipped. The middle
  client test also checks that both neighbours keep their pixel buckets: three more requests,
  which a fresh bucket would take whole, still meet the budget.
- **Measured** in a cloud container, optimised, three runs each:
  `the_sync_pass_cost_at_64_clients_and_1024_regions` gave 0.113 to 0.117 ms a send, against
  0.122 to 0.139 ms on main at the same tree otherwise. The container is noisy, so this is a
  direction, not a figure; the reference-machine figure stays with VER-20.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch53-ruling.md` B4: MARK; the reference-machine figure is VER-20's VOX-12 line; record `reviews/done-sweep/VOX-13.md`, built in #887 (`72c193ba`) with its review follow-ups in #891 (`d3ad115a`), merged trees = #887's and #891's heads, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### VOX-14 Warn when the catch-up buffer cannot cover the rates

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | VOX-08e | done |

**Goal.** Filed by the #878 review (`reviews/p4m-b17-pr878-review.md`, N2). A client buffers the
batches above a catch-up's seq within `MAX_ASSEMBLY_BUFFER_BYTES` (4 MiB), a constant because a
client cannot know the server's clamped rates. That covers an edit-to-catch-up rate ratio of up
to about 5 at `MAX_REGION_PIXELS`, but the settings allow up to 127 (edits 127 KB/s, catch-up
1 KB/s, at a budget of 256). Past the bound the buffer overflows, the catch-up loads and the
region resyncs, so under a steady edit stream such a region may never converge.

**Scope.** The server warns once, as it does for its other clamps, when its clamped
`edits_kbps / catchup_kbps` passes what `MAX_ASSEMBLY_BUFFER_BYTES` covers for its largest
region's `max_encoded_len()` (a catch-up of `B` bytes at `c` overlaps at most `B × e / c` of
batches, plus one tick group). The warning names the two settings. No wire, rate or behaviour
changes.

**Done when.** A test sets a ratio past the bound and finds one warning, and the defaults give
none; `cargo test -p euc_voxel_net` and `cargo run -p xtask -- ci` pass.

**Spec.** [voxel.md](../../modules/rendering/voxel.md) (Catch-up and resync, Memory).

**Built.** Provisional on: VOX-08e (done).
- **The bound.** The server keeps its largest region's `max_encoded_len()` over every field,
  updated as a field is added, and checks it with the rate clamps (install, `set_params`,
  `set_budget_kbps_avg`, a field added). A catch-up's messages are `B` plus each page's header
  (`page_message_bytes(0)` a page); with the clamped `e` and `c`, `ceil(that × e / c)` plus one
  tick group (`MAX_TICK_BATCHES × batch_message_bytes(MAX_EDIT_BYTES)`, 15,776 bytes) must be at
  most `MAX_ASSEMBLY_BUFFER_BYTES`. Past it the server warns once, naming
  `voxel.net_edits_kbps` and `voxel.net_catchup_kbps`, and counts it in
  `VoxelNetStats::catchup_buffer_warnings`. No wire, rate or behaviour changes.
- **Test.** `the_server_warns_once_when_the_catch_up_buffer_cannot_cover_the_rates`
  (`catch_up_net.rs`): none at the defaults, at the default region and at `MAX_REGION_PIXELS`
  with texels; one at 127 to 1 at a budget of 256, still one after `set_params`,
  `set_budget_kbps_avg` and 10 ticks; at `MAX_REGION_PIXELS` with texels (about 824 KB of
  catch-up messages) none at a ratio of 5 and one at 6, which matches the "up to 5" in
  `MAX_ASSEMBLY_BUFFER_BYTES`'s doc.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch54-ruling.md` B3: MARK; nothing carried (the VER-20 line #883 added is VOX-08e's); record `reviews/done-sweep/VOX-14.md`, filed in #883 (`8c3350a6`), built in #887 (`72c193ba`), merged trees = #883's and #887's heads, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### VOX-10 Voxel agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | VOX-06 | done |

**Scope.** The `voxel.*` tools in the engine MCP server: inspect a bake file or baked field (its
size, chunks, levels, quads per level, atlas), preview a chunk or the whole field at a level as
an image, bake a `.voxbake.ron` on demand through the cook's step runner, and apply an `MVED`
edit list to a baked field and report the chunks it dirtied. Split out of VOX-06, which built the
bake processor; this waits for the engine MCP crate (`euc_engine_mcp`), being changed under
another package, to settle, and is expanded against it then.

Note for its expansion (`reviews/p4m-b16b-pr859-review.md` N1): `euc_reflect` reflects `i8` and
`i16` since VOX-08b (`EditOp::Raise(i16)`), but four agent-surface and script tables that match
primitive type names do not list them and fall to their unknown arm, so a `Raise` would show as
an unknown type: `euc_agent_surface/src/reflect.rs` (the JSON schema at line 50 and the default
value at line 219), `euc_ecs/src/agent_surface.rs` (line 152), `euc_script/src/migrate.rs` (line
60) and `euc_script/src/reflected.rs` (the conversion table at line 70). Add both names to each
when this package is expanded, or in a small follow-up before it.

**Expanded and built.** Expanded against `euc_engine_mcp` as it is now (the engine
server registers a surface per module crate's `tools` feature):
- `euc_voxel_bake::VoxelSurface::new(root)` behind a new `tools` feature, registered in
  `euc_engine_mcp`. Four tools, each documented in the module spec's new "Agent surface" table:
  `voxel_inspect` (`asset.read`), `voxel_preview` (`capture`), `voxel_bake` (`asset.write`) and
  `voxel_edit` (`asset.read`).
- `voxel_bake` bakes on `Cooker::step_runner` (the project's derived-data cache and the cook's
  settings) and writes no project file. Chosen here: the baked file and its provenance stay
  the cook's (`VoxelBakeGenerator`), so the tool fills the cache, the next cook is a hit, and the
  result says whether the file on disk is missing, the same or stale.
- `voxel_preview` crops a chunk at level 0 only. A coarse level's image packs chunks by
  `lod_image_sizes`, so a coarse level is previewed whole.
- `voxel_edit` takes JSON edits (one shape and one op an edit, at most 1,024) or an `MVED` list
  in hex, applies them to `BakedVoxels::chunks` in memory and lists the dirty chunks (at most
  256 by coordinate). An `MVED` list is held to the same 1 to 1,024 edits as JSON
  (`reviews/p4-pr941-review.md` C3).
- Every file the tools read goes through one checked read: inside the project root by real
  path, a regular file by `symlink_metadata` before it is opened (a FIFO or device is never
  opened, so no call blocks on one), and at most 256 MiB. That covers the baked file beside a
  bake file too: `voxel_bake` reads it through the checked read (a link out of the root, a
  FIFO or an oversized file reads as `missing`), and `voxel_inspect`'s `baked` is whether the
  resolved path is a regular file. A bake's images get the same type check and cap inside the
  content folder (review C1).
- `voxel_preview` refuses a view larger than 4 MiB of RGBA texels (1,024 by 1,024), the asset
  preview's `MAX_PREVIEW_PNG`, before gathering the texels, and names `chunk` and a coarser
  `level`; the encoded PNG is held to the same cap (`MAX_PREVIEW_BYTES`; review C2).
  `VoxelSurface::with_preview_budget` can only lower it. The caps are constants, not settings.
- N1: `i8` and `i16` were added to the four tables, in `euc_agent_surface` `reflect.rs` (schema
  with bounds, JSON reader to `I32` with a range check), `euc_ecs` `agent_surface.rs`,
  `euc_script` `migrate.rs` and `reflected.rs` (`Conv::I8` and `Conv::I16`: `Int` pins, range
  checked, and `rt::arg_i8` and `rt::arg_i16` for emitted calls). No engine graph calls such a
  function, so no generated code changed.

Tests:
- `euc_voxel_bake` `tests/agent_surface.rs`:
  - `a_bake_through_the_tool_is_the_cooks_bake`: the tool's bake, then the cook's generator,
    then the tool again as a cache hit whose bytes equal the written file. It also checks the
    inspect numbers against the decoded field, and that a changed bake file reports `stale` and
    writes nothing.
  - `previews_read_the_baked_atlas`: whole, chunk, coarse and height previews against the atlas
    and the field, plus refusals.
  - `an_edit_list_reports_its_dirty_chunks_and_writes_nothing`: JSON and `MVED` give the same
    answer, and a paint dirties one chunk.
  - `paths_stay_inside_the_project`: `..`, absolute and missing paths, and a bake file whose
    image leaves the content folder.
  - `a_baked_link_out_of_the_project_is_not_followed` (unix): a `.voxbaked` link to a copy of
    the bake's own bytes outside the root reads as `missing` to `voxel_bake`, `baked: false` to
    `voxel_inspect`, and is refused by inspect and preview; a link inside the root is followed.
  - `a_fifo_is_refused_without_blocking` (unix): a FIFO as the baked file, read directly, and
    as a bake's image, each refused without opening it.
  - `previews_past_the_budget_are_refused`: the cap is the asset preview's 4 MiB; a budget one
    byte short of the field refuses the whole colour and height views and names `chunk` and
    `level`, a chunk and a coarse level still fit, and the budget cannot be raised.
  - `an_mved_list_is_capped_like_a_json_list`: 1,024 `MVED` edits are taken, 0 and 1,025 are
    refused at `/mved`, and 1,025 JSON edits at `/edits`.
- `small_signed_integers_have_a_schema_and_read` (`euc_agent_surface`).
- `small_signed_integers_are_int_pins` (`euc_script`).

Provisional on: VOX-06 (done), whose bake file, baked format and cook step these tools read
and run. VOX-10 is not marked `done` before VOX-06 is. It carries VOX-06's open person checks:
the `euc_voxel_bake` row and peer edge in `engine/layers.ron`, the golden of
`the_same_field_gives_the_same_bytes` on another platform, and provenance as
`Origin::Procedural` with the asset type `euc.voxel.baked`. VOX-06's ruling settled them (batch48-ruling-a A9; batch49-ruling-b B11).

Person check: the permission split, and that `voxel_bake` writes no project file (approved by
delegated check in `reviews/p4-pr941-review.md`).

**Spec.** Evolution path v2; engine-mcp spec (tool registration); VOX-06.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-b.md` B11: MARK; record `reviews/done-sweep/VOX-10.md`, built in #941 (`5b153107`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Reviewed in `reviews/p4-pr941-review.md` (APPROVE). Every dependency is `done`.

### VOX-11 Saved chunk edits record the chunk size

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | VOX-05 | done |

**Goal.** Filed by the batch 25 ruling (`reviews/done-sweep/batch25-ruling.md`, VOX-05 HOLD and P6; `reviews/done-sweep/retro-689.md` S1).
`ChunkEdits` is `{ chunk, columns: [local index, height], texels }`, and `voxel.chunk_size` is a
`Game`-scope setting a game can change between releases: a save made at 32 loads at 64 onto other
pixels with no error whenever the indices fit the new area. Carry `chunk_size` in `ChunkEdits`,
`#[reflect(default)]` as `texels` is, and have `load_chunk_edits` refuse a mismatch. It must land before any game
ships a release whose saves hold voxel edits (`reviews/done-sweep/batch26-ruling.md` C1).

**Read first.** Module spec: Implementation status (VOX-05, VOX-09), the API block. VOX-05's
**Built** paragraph above ("Persistence through a game component"). `euc_voxel/src/chunk.rs`
(`ChunkEdits`, `chunk_edits`, `load_chunk_edits`), `src/lib.rs` (`VoxelError`),
`tests/persist.rs` (the cell-delta save, as GAME-45 writes it). `euc_reflect/src/patch.rs`: a cell
delta is a field-level patch against the cooked value, so a field that did not change from the
cook is not in the save.

**Change.** `euc_voxel` only: `src/chunk.rs` (the field, `UNRECORDED_CHUNK_SIZE`,
`ChunkEdits::saved_chunk_size`, the check in `load_chunk_edits`, `chunk_edits` recording the
size), `src/lib.rs` (`VoxelError::ChunkSize`, the export), `tests/chunks.rs`, `tests/persist.rs`,
`tests/texels.rs` (hand-built values name their size). No other crate holds a `ChunkEdits`.

**API.**

```rust
pub struct ChunkEdits {
    pub chunk: [i32; 2],
    pub columns: Vec<[i32; 2]>,
    #[reflect(default)] pub texels: Vec<[i32; 5]>,
    #[reflect(default)] pub chunk_size: i32, // 0: unedited, or written before VOX-11
}
pub const UNRECORDED_CHUNK_SIZE: u32 = 32;
impl ChunkEdits {
    /// None: loads at any size (no edits, no size); Err: a negative size.
    pub fn saved_chunk_size(&self) -> Result<Option<u32>, i32>;
}
pub enum VoxelError { /* ... */ ChunkSize { chunk: [i32; 2], saved: u32, recorded: bool, current: u32 } }
```

**Steps.** Add the field with its default; record the size in `chunk_edits` when the chunk has an
edit; check it first in `load_chunk_edits`, before the coordinate and indices it gives a meaning
to; give hand-built test values their size; add the tests below.

**Tests.** Edits saved at one `voxel.chunk_size` and loaded at another are refused, naming both sizes;
a save without the field loads as before when the build's `chunk_size` is the default, and is refused
when it is not, since it cannot be told from a save made at another size (`reviews/done-sweep/batch26-ruling.md` C1). Edits taken at 32 round-trip at
32 through reflection; a save through a real cell delta at 16 is refused in a game recooked at
8 or 32 and loads at 16; an unedited chunk loads at any size; a negative size is refused.

**Settings.** None new; `voxel.chunk_size` is read as before.

**Done when.** `cargo test -p euc_voxel`, clippy and `cargo run -p xtask -- ci` pass.

**Review.** The refusal comes before anything changes and names both sizes; the default rule
matches the ruling; the cell-delta route carries the size (the cook leaves it 0); no remap.

**Spec.** [voxel.md](../../modules/rendering/voxel.md) (persistence).

**Built (review).** `ChunkEdits` carries `chunk_size`, and `load_chunk_edits` refuses edits taken
at another size with `VoxelError::ChunkSize { chunk, saved, recorded, current }` before it
changes anything; the message names both sizes. Module spec, Implementation status (VOX-11).

Provisional on: GAME-45's save wiring, as VOX-05 is (the tests encode and decode the cell deltas
as GAME-45 does, without `euc_gameplay`).

Choices, each made here:
- **An unedited chunk records no size.** A cell delta is a field-level patch against the cooked
  value, so a size the cook already held would never reach the save, and a game recooked at a new
  size would read the old save's indices at the new size, the bug this WP fixes. With the cook
  holding 0 and every edited chunk's value holding its size, each edited chunk's patch carries
  the size. An unedited value holds nothing that depends on the size (loading it puts the chunk
  back to its base), so it loads at any size, and a chunk put back as it was still leaves no
  delta. A game that cooks its chunk components with a nonzero size defeats this; the doc comment
  on the field says to cook them empty.
- **The default follows the ruling** (`reviews/done-sweep/batch26-ruling.md` C1): a value with
  edits and no size was written before VOX-11 and loads at 32 only. 32 is pinned as
  `UNRECORDED_CHUNK_SIZE`, not read from the setting's default, so a later change of the default
  does not move old saves. Refusing every unrecorded save was the other option; no game is known
  to ship saves yet, but loading them at the one size they can have been made at costs nothing.
- **No version bump.** `ChunkEdits` is a reflected type at version 1; a field with a default is
  the change reflection loads without a migration, as `texels` was (VOX-09). The same edits give
  the same value and bytes.
- **A typed variant, not `Params`.** A game can tell a save from another release (offer to
  discard the chunk's edits, or migrate them itself) from bad data; a negative size stays
  `Params`.

Still open:
- Person check (delegated, Decision Maker, 2026-12-02): decided, reviews/done-sweep/batch34-ruling.md P3. The default rule above (an edited value without the field loads at 32 and is
  refused at any other size; an unedited one loads at any size).
- Person check (delegated, Decision Maker, 2026-12-02): decided, reviews/done-sweep/batch34-ruling.md P3. `VoxelError` gains a variant; it is not `#[non_exhaustive]`, and no crate in this
  repository matches on it, but a game's exhaustive match would need an arm.
- Person check (delegated, Decision Maker, 2026-12-02): moot: the marking records the status. The board was not updated; the `eucalyptus` MCP server does not connect in these
  containers.
- Remapping a save to a new chunk size (re-cutting the edits by pixel) is not built; a game that
  changes the size refuses old saves' voxel edits.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 1, with `reviews/done-sweep/retro-b34-prs.md` §1; its checks decided (P3); record `reviews/done-sweep/VOX-11.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### VOX-15 Harden the voxel tools' checked read

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | VOX-10 | done |

**Goal.** Filed by the #941 re-review (`reviews/p4-pr941-review.md`, addendum; not blocking).
VOX-10's `read_regular` in `euc_voxel_bake/src/agent_surface.rs` checks the file type with
`symlink_metadata` and then opens the path, so a file swapped for a link or a FIFO between the
check and the open is still read.

**Scope.**
- Open with `O_NOFOLLOW` (and non-blocking on unix), or check the opened handle's own metadata
  (regular file, size within `MAX_VOXEL_FILE_BYTES`) before reading, so the check and the read
  are of the same file.
- Nit: the baked-file comparison compares lengths before bytes.

**Tests.** The existing link and FIFO tests still pass; a test that the handle check refuses a
non-regular file where the platform allows it.

**Done when.** `cargo test -p euc_voxel_bake`; `cargo run -p xtask -- ci`.

**Built.** `read_regular` checks the opened handle's own metadata instead of the path's.
It must be a regular file of at most `MAX_VOXEL_FILE_BYTES`, and the read stays bounded in case
the file grows. On unix it opens with `O_NOFOLLOW | O_NONBLOCK` (`libc`, unix only, behind
`tools`):
- A link swapped in after the path resolved fails with `ELOOP` and is refused as not regular.
- A FIFO opens without waiting for a writer and is refused by the handle check.

The baked-file comparison checks lengths before bytes.

Tests: the existing link and FIFO tests pass. The new unit test
`the_handle_check_refuses_what_is_not_a_regular_file` calls `read_regular` directly on a
regular file, a FIFO, a folder and a link.

**Spec.** [voxel.md](../../modules/rendering/voxel.md); VOX-10 above.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-e-ruling.md` row 1: MARK; built in #947 (`d82d9b5fe`); security retro read in the ruling; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### VOX-16 The voxel keyframe sink's memory bound

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | REPL-41 | done |

**Goal.** Filed by `reviews/done-sweep/batch54-ruling.md` B1 (S1, S2, N1), the security review
of REPL-41. `read_regions` allocates a page table (`vec![None; pages]`, up to 65 entries) for
each new region key on its first page and charges only the page's payload to `seed.bytes`, and
an empty payload is accepted. So a crafted replay with a voxel source grows the seed without
limit within one keyframe tick, up to `MAX_TICK_MESSAGES` records: 200,000 empty pages
(4.4 MB of records) grew a client by 324 MB with `seed.bytes` at 0
(`ci-logs/sweep2/extra-b54-ruler.log`). `MAX_SEED_BYTES`'s doc claims a bound that does
not hold. Version 2 replays and the sink are also unfuzzed.

**Scope.**
- Charge every region's page table and entry to the seed's bound when the region is first
  seen, so the bound covers what the seed holds and not only its payload; refuse a page whose
  payload is empty or, but for the last page, shorter than `PAGE_BYTES`; refuse past the bound
  before allocating. The source's output does not change (pages are full but for the last).
- `euc_replication`: `ReplayHeader::decode` applies the `module::Name` rule
  (`check_name`) to a file's source names, so names that reach logs and errors are printable.
- Fuzzing: version 2 seeds for `replay_file`, written by the replay tests, and a path that
  installs the voxel sink (`replay_file` with a voxel registry, or a target of its own beside
  `voxel_page_assembly`); `tests/fuzz_seeds.rs` writes and runs the seeds.

**Tests.** A unit test that many empty and short pages with new keys are refused once the
charged bound is reached, and that RSS or a counting allocator stays within the bound; the
existing `keyframe.rs` tests and `a_seek_shows_the_field_as_it_was_at_the_tick_sought` pass
unchanged; a header test that a non-`module::Name` source name is refused.

**Done when.** `cargo test -p euc_voxel_net` and `-p euc_replication`; the fuzz seeds test;
`cargo run -p xtask -- ci`.

**Review.** Security: a decoder of bytes a game did not make. Networking code gets a person's
review. Must land before a game loads replays it did not record.

**Spec.** [voxel.md](../../modules/rendering/voxel.md) (replay keyframes);
[replication.md](../../modules/networking/replication.md) (format version 2).

**Built.**
- *Pages.* The sink takes pages only as the source writes them: every page but a region's last
  is `PAGE_BYTES` long, the last holds 1 to `PAGE_BYTES` bytes, and a one-page region at least
  an `MVCE` header (`euc_voxel_data::CHUNK_EDITS_MIN_BYTES`, 12, now public). An empty page,
  a short page before the last and a page over `PAGE_BYTES` are refused.
- *The charged bound.* The seed charges a new region's map entry (twice the entry's size, for
  the slots a B-tree node leaves empty) and its page table (a slot a page) when the region is
  first seen, and each page's bytes, against `MAX_SEED_HELD_BYTES` before anything is
  allocated. The bound is the largest keyframe cap (16 MiB) times `HELD_PER_WRITTEN`, the most
  one written byte can cost held: a one-page region of 12 bytes is a 26-byte record held as
  an entry, a slot and 12 bytes, 5 to 1 rounded up. So it is 80 MiB, a keyframe the source
  writes at any cap is read whole, and no file grows a seed past it. The source's output does
  not change. The charge counts the bytes asked of the allocator, not its rounding: resident
  memory grows about 1.3 times the charged figure, about 107 MB at the bound (security review
  C2).
- *Names.* `ReplayHeader::decode` holds a file's source names to `check_name`, which now also
  refuses a control character (registration too), so a name that reaches a log or an error
  prints as itself.
- *Fuzzing.* `euc_replication::fuzz::replay_file_seeking` opens a file into a client given
  its sinks, plays it to its end and seeks to up to 16 keyframes. A new target,
  `voxel_replay_keyframes`, runs it with the voxel registry and sink. `tests/fuzz_seeds.rs`
  writes and runs its seeds: a recording with the voxel source and edits (it plays whole, and
  its last keyframe seeds both edited regions), a keyframe of a thousand empty pages and one of
  short first pages (each refused by the sink, naming it). `replay_file` gains a version 2
  seed, `short_hooked`, written by `tests/replay.rs`.
- *Security review.* `reviews/p4m-pr961-review-sec.md`: approved with conditions, the 80 MiB
  bound kept (a smaller one would need a per-file cap the sink can read, or a source that never
  writes regions that small). C1: the allocation test adds its regions in ascending key order,
  the order that costs the most per region. C2: the resident-memory note above.

Tests: `keyframe.rs`: `empty_and_short_pages_are_refused` (and a refused page charges and
holds nothing), `new_regions_are_refused_once_the_charged_bound_is_reached` (regions each the
last page of a 65-page table, refused at the bound and not before), and
`the_largest_keyframe_of_the_shortest_regions_is_read_whole`; the existing `keyframe.rs`
tests with regions of at least 12 bytes. `tests/alloc.rs`: 200,000 empty pages, each of a new
region, are refused and grow the client by under 4 KiB; crafted one-page regions are read
in ascending key order until the bound refuses one, and the seed then holds, counted by the
allocator, no more than it charged. `container.rs`:
`a_source_name_that_is_not_module_name_is_refused`. `tests/fuzz_seeds.rs`:
`the_voxel_replay_keyframe_seeds_are_current`. `tests/edits_net.rs`'s
`a_seek_shows_the_field_as_it_was_at_the_tick_sought` passes unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 20: MARK (module rule 4 review given here); record `reviews/done-sweep/VOX-16.md`; built in #961 (7b1b145a); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`. Module rule 4 review given in the ruling.

## Module rules for implementers

1. The engine never names a game's tiles or art; inputs are images and height functions.
2. Meshes are watertight when the field is closed.
3. No game's content enters the engine; tests generate their images.
