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
  meshes stay on the instance path.
- The visibility buffer under `visbuffer` (GEOM-13, review): both instance-cull passes and the
  meshlet cull write every kept instance's records at its LOD into one record space, drawn into
  `vis.ids` once per instance at `MaterialClassify`; the renderer classifies them. Per-instance
  CPU work runs only when the scene's slots change (`bench_geometry_cpu`).
- **Missing:** two-pass occlusion for meshlets, the cluster builder and `ClusterMesh`, mesh shading, software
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
| P3a | L | REND-06, GEOM-02, GEOM-03, GEOM-04 | review |

**Goal.** Under the `visbuffer` pipeline the id raster draws what culling keeps, at the LOD it
picked, once per instance, instead of every instance at LOD 0, so the pipeline's GPU and CPU cost
follow what is on screen.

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

**Done when.** `cargo test -p euc_geometry -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.** With REND: the producer contract in `euc_renderer::visbuffer` (who makes `vis.ids`,
when the renderer's raster stands down), and that no instance is drawn twice or dropped.

**Spec.** Geometry spec, Implementation status (GEOM-13); renderer spec, the visibility buffer
(REND-06); `reviews/rend06-pr222-review.md`, ruling 1.

**Built.** `euc_geometry::visbuffer`. Under `visbuffer` (`visbuffer_active`) `CullingFeature`
produces `vis.ids` and `vis.clusters` in every view but shadows. Both instance-cull passes write,
for each instance they keep that `id_raster_draws`, the records of the LOD they chose (runs of 128
triangles of its range, as `clusters_of` cuts them) into one of three group regions (one-sided,
mirrored, two-sided), counted atomically into indirect draws (`geometry.vis.draws`); the draw
lists are still written, for shadows, translucency, feature-drawn materials and the debug views.
The meshlet cull writes its survivors into the same record space and skips materials an id raster
does not draw; instances with meshlets leave the instance cull's records through a per-slot bit
mask, so each instance's records come from one place. `geometry.vis_raster` draws the first
pass's records at `MaterialClassify` before `geometry.hzb_early`; `geometry.vis_late_begin` starts
each group's late records after its first-pass ones, and `geometry.vis_raster_late` draws what
`geometry.cull_late` finds before the renderer classifies. `VisBufferFeature` builds after any feature that
declares it creates `vis.ids` (`CullingFeature` always does); when the view's graph then holds the
ids and records it skips its own records and `renderer.vis_raster` and classifies and resolves the
producer's ids (counter `produced`), and otherwise its raster draws as without culling. Frozen views keep their records with their draw lists. The
record capacity per group is the meshlet items plus each instance's largest LOD's record count,
and it and the meshlet items are worked out again only when `GpuScene::draw_revision` (new: it
moves on spawn, despawn and `set_geometry`), `MeshPool::geometry_revision` (new: an added geometry
can reuse a removed one's id) or the meshlet table change (counters `vis.instance_scans`,
`meshlet.item_scans`); `geometry.vis_clamp` keeps each indirect draw inside its region before each
raster. `CullStats::clusters` and `late_clusters`
count the instance cull's records; `VisReader` reads a view's `VisFrame` back, and
`MeshletFrame::groups` are the shared records. Under `deferred` the meshlet ids are drawn at
`VisibilityBuffer` as before. Tests (`euc_geometry/tests/visbuffer.rs`): the shared scene through
culling matches deferred through culling (ids but at edges, depth, albedo, normals) with each
drawable instance holding exactly `clusters_of` its LOD; a row of three LOD'd spheres, one behind
the camera and one cube behind a wall have records at LODs 0, 1 and 2 and none for the culled two,
and match deferred; a disoccluded cube gets one late record and its ids the same frame; a meshlet
sphere and a plain cube are each drawn once, the sphere's records exactly its visible meshlets;
the scans run once over unchanged slots and again after a spawn; a frozen view keeps its records;
a geometry id reused for another mesh gets that mesh's records and matches deferred. The
comparisons check motion and the shading-model word too. A feature that declares `vis.ids` and
makes nothing leaves the renderer's raster on (`euc_renderer/tests/visbuffer.rs`).
Five mutations (no late records, no meshlet mask, no late begin, no late raster, 256-triangle
records) each fail a test. `bench_geometry_cpu` (10,000 instances) records the feature's CPU per
frame: 0.043 ms at 1,000 instances, 0.075 ms at 10,000 and 0.090 ms at 40,000 in this container,
against a 0.15 ms target. Limits: the cull's `visbuffer` variant binds 17 storage buffers per stage
(`VIS_CULL_STORAGE_BUFFERS`) and is built only where the adapter allows them; the plain cull keeps
14, so adapters with 16 (D3D12 binding tiers 1 and 2) still cull and the renderer's raster draws
the visibility buffer; meshlets then draw no ids under `visbuffer` either
(`without_the_record_writing_cull_the_renderer_draws_the_visibility_buffer`, through
`CullingFeature::without_vis_cull`). `draws_stay_inside_their_regions_when_the_records_overflow`
caps the regions (`with_record_cap`) and checks the clamped draws. Meshlet instances have one cull pass, so under `visbuffer` a disoccluded
one appears a frame late until two-pass occlusion for meshlets. The bench times `prepare` and
`build`, not the passes' recording.

## Module rules for implementers

1. Every GPU culling path has a CPU twin and a property test against it.
2. Cook output is deterministic.
3. Culling never drops a visible object (the disocclusion test guards it).
