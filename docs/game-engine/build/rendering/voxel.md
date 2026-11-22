# Voxel build spec (`euc_voxel`)

| | |
|---|---|
| Module spec | [rendering/voxel.md](../../modules/rendering/voxel.md) |
| Crates | `euc_voxel` (L3) |
| Level now | v1 |
| Next level | shared vertices, atlas and LODs (M1), v2 when a game edits voxels at run time |
| Checked against | `main` at `7ae8947` |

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
- **Missing:** a T-junction-free mesher whose rectangles share corners, other facades, run-time edits, a bake processor, the agent
  surface.

v2 has no phase. VOX-05 and VOX-06 sit under P4 as a placeholder.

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
| P4 | L | VOX-03 | todo |

**Scope.** Chunked height fields that rebuild only edited chunks within a frame budget.

**Spec.** Evolution path v2.

### VOX-06 Bake processor and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | VOX-05, APIPE-04 | todo |

**Scope.** An asset-pipeline processor that bakes voxel meshes, and `voxel.*` tools.

**Spec.** Evolution path v2.

## Module rules for implementers

1. The engine never names a game's tiles or art; inputs are images and height functions.
2. Meshes are watertight when the field is closed.
3. No game's content enters the engine; tests generate their images.
