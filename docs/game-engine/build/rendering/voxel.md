# Voxel build spec (`euc_voxel`)

| | |
|---|---|
| Module spec | [rendering/voxel.md](../../modules/rendering/voxel.md) |
| Crates | `euc_voxel` (L3) |
| Level now | v1, with run-time edits and chunked rebuilds (VOX-05), chunk LODs (VOX-07) and texel edits (VOX-09) in review |
| Next level | v2: replicated edits (VOX-08, P4m), the bake processor and agent surface (VOX-06) |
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
  rebuilt meshes in the renderer (VOX-05, review).
  `VoxelChunks::with_lods` gives each chunk coarse levels that close on their own, so neighbours
  at any two levels show no crack; `rebuild_lods` rebuilds every level of a chunk in one frame,
  charged every level's columns, and writes the levels' texels into the atlas;
  `ChunkGeometries::replace_lods` uploads them as one geometry (VOX-07, review).
  `EditOp::Paint` and `EditOp::Blend` change the texels the chunks hold (`with_texels`) with
  their base beside the heights', persisting in `ChunkEdits`; a painted chunk rewrites its fine
  texels and every level's averages without meshing, and `MVED` version 2 holds texel ops while
  height-only lists keep version 1 (VOX-09, review).
- **Missing:** a T-junction-free mesher whose rectangles share corners, other facades,
  replicated edits, a bake processor, the agent surface.

v2 has no phase. VOX-05 to VOX-07 and VOX-09 sit under P4 and VOX-08 under P4m.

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

### VOX-07 Chunk LODs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VOX-05 | review |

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
- Person check: the budget row (1 ms target, 2 ms hard limit) wants samples from the reference
  machine; the container's medians are above the target.
- Person check: the two new golden hashes (`GOLDEN_MESHES`, `GOLDEN_ATLAS`) were taken on
  x86-64 Linux; another platform must match them.
- Person check: the new setting and its range, `voxel.chunk_lods` (0 to 3, default 2).
- Person check: the board was not updated; the `eucalyptus` MCP server does not connect in
  these containers.

No shader, material, PSO or material hash changes. No dependency or `layers.ron` change.

### VOX-09 Texel edits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VOX-07 | review |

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
- Replicating paint with the other edits (VOX-08, P4m): the encoding is ready for it.

Person check:
- The budget row (0.25 ms target, 0.5 ms hard limit) wants samples from the reference machine.
- The paint charge (a chunk's pixels) and whether it should be cheaper.
- `ChunkEdits` gained a persisted field (`texels`, defaulted) under its pinned path
  `euc_voxel::ChunkEdits`.
- The three new golden hashes (`GOLDEN_TEXELS`, `GOLDEN_MESHES`, `GOLDEN_ATLAS` in
  `tests/texels.rs`) were taken on x86-64 Linux; another platform must match them.
- The board was not updated: the `eucalyptus` MCP server does not connect in these containers.

No shader, material, PSO or material hash changes. No dependency, setting or `layers.ron`
change.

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
