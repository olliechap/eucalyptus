# Voxel build spec (`euc_voxel`)

| | |
|---|---|
| Module spec | [rendering/voxel.md](../../modules/rendering/voxel.md) |
| Crates | `euc_voxel` (L3) |
| Level now | v1, with run-time edits and chunked rebuilds in review (VOX-05) |
| Next level | v2: chunk LODs and texel edits (VOX-07), replicated edits (VOX-08, P4m), the bake processor and agent surface (VOX-06) |
| Checked against | `main` at `7054c5a` |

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
  rebuilt meshes in the renderer (VOX-05, review).
- **Missing:** a T-junction-free mesher whose rectangles share corners, other facades, chunk
  LODs and texel edits, replicated edits, a bake processor, the agent surface.

v2 has no phase. VOX-05 to VOX-07 sit under P4 and VOX-08 under P4m.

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
| P4 | L | VOX-03 | review |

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
replicating edits and a server-side home for the voxel data (VOX-08, P4m).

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
- **Shared crate deferred to VOX-08.** A dedicated server cannot link `euc_voxel` (a client
  crate over the renderer). P4 is single-player, so the split waits for P4m, where it becomes a
  new crate with layer edges for a person to approve. The edit, chunk and encoding code
  already names no renderer type, so it moves as it is.

Still open:
- Chunk LODs: an edited chunk has one LOD; VOX-03's LODs are for whole fields (VOX-07).
- Edits change heights only, not texels (VOX-07).
- Replication and a server-linkable crate (VOX-08, P4m).
- Rebuilds run on the calling thread; a game with many edits a frame may want them on the job
  pool, which `VoxelChunks::chunk_mesh` (`&self`) already allows.

Person check:
- `euc_voxel` gains dev-dependencies on `euc_world`, `euc_world_cook`, `euc_ecs`,
  `euc_asset_db`, `euc_math` and `euc_verify_harness` for its tests; dev-dependencies are not
  layer edges, and no normal dependency or `layers.ron` entry changed.
- The two new settings and their ranges: `voxel.chunk_size` (8 to 256, default 32) and
  `voxel.rebuild_columns` (64 to 1,048,576, default 4,096).
- The budget rows (1 ms and 0.3 ms targets, 2 ms and 0.6 ms hard limits) want samples from
  the reference machine.
- The board was not updated: the `eucalyptus` MCP server does not connect in these
  containers.

### VOX-06 Bake processor and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VOX-05, APIPE-04 | todo |

**Scope.** An asset-pipeline processor that bakes voxel meshes, and `voxel.*` tools.

**Spec.** Evolution path v2.

### VOX-07 Chunk LODs and texel edits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VOX-05 | todo |

**Scope.** Edited chunks keep distance LODs: a rebuilt chunk rebuilds its `VoxelLod` levels too
(chunk sides a multiple of the block), and the LOD images go back into the atlas. Edits that
change texels as well as heights (paint a column, a scorch mark), written into the atlas with
`Atlas::write_image` and uploaded by rectangle as VOX-04 does, deterministic as VOX-05's.

**Spec.** Evolution path v2; VOX-03, VOX-04 and VOX-05 in this build spec.

### VOX-08 Replicated voxel edits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | VOX-05 | todo |

**Scope.** Carry `VoxelEdit` lists over the network: the server applies a client's edit request,
checks it, and sends the accepted edits in order to every client in relevance, which apply them
with the same result (VOX-05's encoding and determinism). A dedicated server cannot link
`euc_voxel` (a client crate that depends on the renderer), so the height field, chunks, edits
and their encoding move to a shared crate the server links, `euc_voxel` re-exporting them; the
new crate and its edges are a person check on `engine/layers.ron`. Late joiners get the chunks'
`ChunkEdits`.

**Spec.** Replication spec (events, relevance); VOX-05.

## Module rules for implementers

1. The engine never names a game's tiles or art; inputs are images and height functions.
2. Meshes are watertight when the field is closed.
3. No game's content enters the engine; tests generate their images.
