# Geometry build spec (`euc_geometry`)

| | |
|---|---|
| Module spec | [rendering/geometry.md](../../modules/rendering/geometry.md) |
| Crates | `euc_geometry` (L3); `euc_geometry_build` is specified, not built |
| Level now | v1 partial: GPU culling and discrete LODs |
| Next level | v1 complete with meshlets and compute skinning (P3a), virtualised geometry (P4 to P5) |
| Checked against | `main` at `ca288cd` |

## Where the code stands

- `CullingFeature`: per-view compute frustum and previous-frame HZB culling, LOD by projected error
  (`geo.error_threshold_px`, live), compacted indirect draws for static and skinned bins, HZB build,
  shadow-view culling, `CullStatsReader`. CPU twins of the frustum, pyramid and LOD functions.
  `geo.freeze_culling` replays frozen draw lists; `GeometryDebugFeature` draws the `lod` and
  `occlusion` debug views (GEOM-01, review). Both keys are read but stay without `live: true`:
  they are session settings, and the settings check refuses a live session setting.
- `Skinning`, `SkinningFeature`: one compute pass (`geo.skin`) skins every registered skinned
  instance from the mesh pool into `geo.skinned`, linear or dual quaternion (`geo.skinning_method`,
  live), with posed bounding spheres; character rendering draws from it (GEOM-04, review).
- Meshlets: `Meshlets` registers a geometry's finest-LOD meshlets (`MeshletBounds`, from
  `build_meshlets` or from cooked triangle groups through `order_by_meshlets`);
  `CullingFeature::with_meshlets` culls them per main view (frustum, normal cone, previous-frame
  HZB) and rasterises survivors into `vis.ids` with indirect draws, records in `vis.clusters`;
  `meshlet_test` is the CPU twin, `MeshletReader` reads results back (GEOM-02, review). Skinned
  meshes stay on the instance path, and meshlet instances still draw there into the G-buffer
  until REND-06's resolve takes over.
- **Missing:** two-pass occlusion, the cluster builder and `ClusterMesh`, mesh shading, software
  raster, streamed pages, impostors, the other `geo.debug_view` values, the
  agent surface. Settings: 15 keys, 2 live, 2 more read.

## Work packages

### GEOM-01 Freeze culling and debug views

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** `geo.freeze_culling` keeps the last culling camera so a developer can fly around and see
what was culled; `geo.debug_view` shows LOD and culled state.

**Tests.** `frozen_cull_keeps_counts_when_camera_moves`; a debug view golden.

**Settings.** Both keys live.

**Done when.** `cargo test -p euc_geometry`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Freezing never affects shadow views' correctness.

### GEOM-02 Meshlet culling into the visibility buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | APIPE-07 | review |

**Goal.** Meshes with cooked meshlets are culled per meshlet (frustum, normal cone, HZB) and drawn
with indirect draws that write instance and triangle ids for REND-06.

**Read first.** Module spec task slicing step 3; APIPE-07's meshlet section format.

**Tests.** `meshlet_cull_matches_cpu_twin` (property test on random views); goldens of the test scene.

**Done when.** `cargo test -p euc_geometry -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.** Meshes without meshlets keep the instance path.

### GEOM-03 Two-pass occlusion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GEOM-02 | review |

**Goal.** Objects that leave cover appear the same frame: draw last frame's visible set, build the
HZB, then test the rest against it.

**Tests.** `disoccluded_instance_drawn_same_frame` (scripted camera move behind a wall).

**Done when.** `cargo test -p euc_geometry`; `cargo run -p xtask -- ci`.

**Review.** No double draws (counts in `CullStatsReader`).

### GEOM-04 Compute skinning

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** One compute pass skins every visible skinned instance into a shared buffer with refit
bounds, selected by `geo.skinning_method`, so many characters cost one dispatch. Character
rendering's own skinning pass (`char.skin`) moves onto this path.

**Read first.** `euc_char_render`'s `char.skin` pass; module spec task slicing step 4.

**Tests.** `compute_skinning_matches_vertex_skinning` within 1e-4; the crowd benchmark row (hard limit).

**Settings.** `geo.skinning_method` live.

**Done when.** `cargo test -p euc_geometry -p euc_char_render`; `cargo run -p xtask -- ci`.

**Review.** One skinning implementation remains, not two.

### GEOM-05 Instancing and the impostor baker

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | GEOM-02, APIPE-09 | todo |

**Scope.** Instanced draws for foliage and props at volume; the impostor baker as an asset-pipeline
processor (octahedral atlases), the only one in the engine.

**Spec.** Task slicing step 10.

### GEOM-06 Cluster DAG builder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | GEOM-02 | todo |

**Scope.** `euc_geometry_build`: grouping, locked-boundary simplification, error propagation,
`ClusterMesh` format. Gate: crack-free property test; FLIP quality.

**Spec.** Task slicing step 5.

### GEOM-07 Page streaming

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | GEOM-06, IO-06 | todo |

**Scope.** Page packing and `GeometryPageTable` streaming through `euc_io`.

**Spec.** Task slicing step 6.

### GEOM-08 Persistent traversal and cluster culling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | GEOM-07, GEOM-03 | todo |

**Scope.** Persistent-thread DAG traversal with cluster culling and two-pass occlusion.

**Spec.** Task slicing step 7.

### GEOM-09 Masked, WPO and per-cell culling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GEOM-08, WPART-12 | todo |

**Scope.** Masked and world-position-offset bins; per-cell instance culling with world partition.

**Spec.** Task slicing steps 10 and 11.

### GEOM-10 Software rasteriser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | GEOM-08 | todo |

**Scope.** 64-bit atomic software raster for small triangles. Gate: FLIP ≤ 0.005 against hardware;
30% faster on dense scenes.

**Spec.** Task slicing step 8.

### GEOM-11 Mesh-shader path and fracture swap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | GEOM-08, RHI-16 | todo |

**Scope.** Mesh-shader hardware path with indirect fallback; swapping intact meshes for fractured
ones for destruction.

**Spec.** Task slicing steps 9 and 10.

### GEOM-12 v3: work-graph traversal and runtime displacement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | GEOM-11, RHI-18 | todo |

**Scope.** Work-graph traversal, in-house partitioner, runtime micro-geometry, skinned DAG.

**Spec.** Evolution path v3.

### GEOM-13 Every culled instance into the visibility buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | REND-06, GEOM-02, GEOM-03, GEOM-04 | todo |

**Scope.** When `CullingFeature` runs, it writes `vis.clusters` and `vis.ids` for every opaque
instance an id raster draws (`euc_renderer::visbuffer::id_raster_draws`), not only meshlet meshes:
frustum and HZB culling and LOD selection per instance with the chosen LOD in each record,
instance clusters and meshlet survivors in one record space, one-sided, mirrored and two-sided
groups, and GEOM-03's late pass rasterising its survivors into `vis.ids` before
`renderer.vis_classify`. Meshlet instances stop drawing a second time on the instance path. The
renderer's `renderer.vis_raster` stays the fallback when no culling feature runs; classification
and the default resolve stay in the renderer and read whichever producer made the ids. Not the
cluster DAG or streaming (GEOM-06, GEOM-07). Review with REND.

**Tests.** With `CullingFeature` (LODs, an off-screen and an occluded instance), `visbuffer` equals
deferred within REND-06's bounds; a meshlet plus non-meshlet scene draws every instance exactly
once from one producer; culled and drawn cluster counters; an `euc_verify` budget showing CPU time
per frame no longer grows with instance count.

**Spec.** `reviews/rend06-pr222-review.md`, ruling 1.

## Module rules for implementers

1. Every GPU culling path has a CPU twin and a property test against it.
2. Cook output is deterministic.
3. Culling never drops a visible object (the disocclusion test guards it).
