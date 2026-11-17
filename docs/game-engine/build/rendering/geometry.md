# Geometry build spec (`euc_geometry`)

| | |
|---|---|
| Module spec | [rendering/geometry.md](../../modules/rendering/geometry.md) |
| Crates | `euc_geometry` (L3); `euc_geometry_format` and `euc_geometry_build` (L0; GEOM-06) |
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
- The cluster builder (GEOM-06, review): `euc_geometry_build` turns a mesh into a `ClusterMesh`
  (`euc_geometry_format`, `MCLM` v1) of clusters at every level of detail, built by grouping,
  locked-boundary simplification and error propagation; any cut by the selection rule is
  watertight. Nothing draws or streams one yet.
- **Missing:** two-pass occlusion for meshlets, the cluster cook step (GEOM-14), mesh shading, software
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
| P4 | XL | GEOM-02 | review |

**Goal.** A triangle mesh becomes a `ClusterMesh`: clusters at every level of detail with the
error and bounds that let each cluster decide on its own whether it is drawn, such that any
level of detail picked by that rule has no cracks.

**Split.** The outline was XL. This WP is the builder and the format's first version. What the
spec lists beside them is filed or already owned: page packing and vertex compression are
GEOM-07's, the hierarchy over groups and the GPU traversal GEOM-08's, and the cook step, the
fallback mesh's own budget and the rendered quality gate are GEOM-14 (new, below).

**Read first.**
- Module spec: [Cook time: building the cluster DAG](../../modules/rendering/geometry.md#cook-time-building-the-cluster-dag),
  What to build items 1 to 4 and 7, the `ClusterBuildSettings` and `ClusterMesh` sketches, the
  `ClusterMesh` cooked layout, the crack-free and monotonic-error rows of the test table, task
  slicing step 5.
- `euc_asset_pipeline/src/mesh.rs` (`build_meshlets`, how `meshopt` is called).
- `euc_physics_format` and `euc_physics_cook` as the pattern for a format crate and a cook
  crate at L0 with a peer edge.
- `meshopt` 0.6: `build_meshlets`, `partition_clusters`, `simplify_with_locks`,
  `simplify_with_attributes_and_locks`, `generate_position_remap`.

**Change.**
- New `engine/crates/rendering/euc_geometry_format/` (L0; `thiserror` only): `ClusterMesh`,
  `Cluster`, `Sphere`, `Cut`, the selection rule, `validate`, and `MCLM` version 1
  (`encode`, `decode`).
- New `engine/crates/rendering/euc_geometry_build/` (L0; `euc_geometry_format`, `meshopt`,
  `thiserror`): `build_cluster_mesh`, `SourceMesh`, `ClusterBuildSettings`, `BuildStats`.
- `engine/Cargo.toml` (members and `[workspace.dependencies]`), `engine/layers.ron` (two rows
  and one peer edge; a protected file).
- Docs: the module spec's Crate(s) row and Implementation status, `progress.md`, GEOM-14.

**Decisions made here** (delegated; none marks an Open section Decided).
- **Two crates at L0.** The runtime will read cluster meshes without linking the mesh
  optimiser, so the format and the rule that picks a level live apart from the builder, as
  physics' format and cook crates do. Neither depends on the asset pipeline: the builder takes
  a plain `SourceMesh`, so tools and tests use it directly, and the cook step that feeds it a
  cooked mesh is GEOM-14.
- **The builder calls `meshopt` directly.** It is the same library the pipeline's mesh cook
  uses, at the same pin; a second wrapper in the pipeline would only add an edge.
- **The selection rule is in the format crate and is the CPU reference.** A cluster is drawn
  when its own error is within the threshold and its parent group's is not, each measured
  from a bounding sphere. Errors and spheres grow from child to parent, so the rule is local
  and any threshold gives a whole surface. `Cut::Error` is a flat threshold; `Cut::View` allows
  an error in proportion to the distance to the sphere.
- **Adjacency is by position.** Groups, locks and sections are worked out on vertices welded
  by position, so a seam in normals or uvs neither splits a group nor leaves a crack.
- **A group that will not simplify stops there.** If a group keeps more than 85% of its
  triangles, its clusters stay as they are with nothing coarser (they are roots), and every
  vertex they use is locked for good, so later levels cannot open a crack against them.
- **Sections are built apart.** Each material section has its own hierarchy, and a vertex two
  sections share never moves. A mesh therefore has one root or more a section.
- **Version 1 of `MCLM` is one vertex buffer and 32-bit indices.** It is the hierarchy, stored
  plainly, with hostile-input checks. The spec's pages, quantised positions, octahedral
  normals and 8-bit local indices change the stored form in GEOM-07, not the rule.
- **The fallback mesh is the coarsest cut** (`ClusterMesh::coarsest_indices`) until GEOM-14
  gives it its own triangle budget.
- **Group size is a target of 8**, the low end of the spec's 8 to 32: groups of 8 halve to
  about 4 parents, which keeps levels to a clean factor of two.

**API.**
```rust
// euc_geometry_format
pub struct Sphere { pub center: [f32; 3], pub radius: f32 }
pub struct Cluster { pub first_index: u32, pub index_count: u32, pub section: u16, pub level: u16,
    pub bounds: Sphere, pub cone_axis: [f32; 3], pub cone_cutoff: f32,
    pub error: f32, pub lod_bounds: Sphere, pub parent_error: f32, pub parent_bounds: Sphere }
pub enum Cut { Error(f32), View { eye: [f32; 3], error_per_distance: f32 } }
pub struct ClusterMesh { pub positions: Vec<[f32; 3]>, pub normals: Vec<[f32; 3]>,
    pub uv0: Vec<[f32; 2]>, pub indices: Vec<u32>, pub clusters: Vec<Cluster>,
    pub section_count: u16, pub bounds_min: [f32; 3], pub bounds_max: [f32; 3] }
impl ClusterMesh {
    pub fn triangles(&self, index: usize) -> &[u32];
    pub fn level_count(&self) -> u16;
    pub fn source_triangles(&self) -> u32;
    pub fn selected(&self, index: usize, cut: &Cut) -> bool;
    pub fn select(&self, cut: &Cut) -> Vec<u32>;
    pub fn cut_indices(&self, cut: &Cut) -> Vec<u32>;
    pub fn coarsest_indices(&self) -> Vec<u32>;
    pub fn validate(&self) -> Result<(), FormatError>;
}
pub fn encode(mesh: &ClusterMesh) -> Vec<u8>;
pub fn decode(bytes: &[u8]) -> Result<ClusterMesh, FormatError>;

// euc_geometry_build
pub const CLUSTER_BUILDER_VERSION: u32 = 1;
pub struct SourceMesh { pub positions: Vec<[f32; 3]>, pub normals: Vec<[f32; 3]>,
    pub uv0: Vec<[f32; 2]>, pub indices: Vec<u32>, pub sections: Vec<Section> }
pub struct Section { pub first_index: u32, pub index_count: u32 }
pub struct ClusterBuildSettings { pub max_triangles: u32, pub max_vertices: u32,
    pub group_size: u32, pub simplify_ratio: f32, pub stuck_ratio: f32,
    pub normal_weight: f32, pub uv_weight: f32, pub max_levels: Option<u16> }
pub struct BuildStats { pub source_triangles: u32, pub clusters: u32, pub levels: u16,
    pub coarsest_triangles: u32, pub roots: u32, pub stuck_groups: u32, pub max_error: f32 }
pub fn build_cluster_mesh(mesh: &SourceMesh, settings: &ClusterBuildSettings)
    -> Result<(ClusterMesh, BuildStats), GeometryBuildError>;
```

**Steps.**
1. The format crate: the types, the rule, `validate` (lengths, index ranges, finite numbers,
   and that errors and spheres grow to the parent), and the codec, whose reader checks the
   header's counts against the file's length before it allocates.
2. Level 0: weld by position, find the vertices sections share, and split each section into
   clusters of at most 128 triangles and 128 vertices with their culling sphere and cone.
3. Each level: partition the pending clusters into groups by shared positions; lock every
   position two groups use; simplify each group to half its triangles with the locks held
   (positions, and normals and uvs when the mesh has them and they are weighted); split the
   result into clusters. A group's error is its simplification's error plus the largest of
   its children's; its sphere holds its children's. The children take both as their parent's
   numbers and the new clusters as their own.
4. Stop at one cluster, at `max_levels`, or when no group simplified.
5. Fill `BuildStats` and validate the result.

**Tests.**
- `euc_geometry_format`: `a_cut_draws_a_group_or_what_replaces_it_never_both`,
  `validate_names_what_is_wrong`, `a_mesh_round_trips_and_the_bytes_are_stable`,
  `hostile_bytes_are_errors_never_panics` (every truncation, every single-bit change of two
  bits a byte, a future version, counts that promise gigabytes).
- `euc_geometry_build` (`tests/dag.rs`, on meshes generated in the test):
  - `every_cut_of_a_closed_mesh_is_watertight`: the spec's crack-free property. Three closed
    meshes, every distinct error threshold and the midpoints between them, and 300 seeded
    points of view each; every edge of every cut is used exactly once each way.
  - `a_seam_in_the_attributes_does_not_crack` (one meridian's vertices doubled);
  - `an_open_mesh_keeps_its_border_closed_to_new_holes`;
  - `sections_are_built_apart_and_stay_joined`;
  - `errors_and_bounds_grow_from_child_to_parent` (the spec's monotonic-error property);
  - `level_zero_is_the_source_mesh` (the cut at no error is the source's triangles, each once);
  - `the_hierarchy_halves_up_to_a_few_clusters`;
  - `the_build_is_deterministic_and_round_trips` (the same bytes twice; a level cap);
  - `the_recorded_error_tracks_the_real_deviation` (the worst distance from a source vertex
    to a cut, against the error the cut allowed);
  - `bad_meshes_and_settings_are_refused`.

**Settings.** None. `ClusterBuildSettings` is a cook input, not a player or project setting;
the `geo.*` rows are the runtime's.

**Done when.**
- `cargo test -p euc_geometry_format -p euc_geometry_build`
- `cargo tree -p euc_geometry_format -e normal --prefix none | grep -c '^euc_'` prints 1
- `cargo run -p xtask -- check-deps` and `check-server`
- `cargo run -p xtask -- ci`

**Review.**
- Nothing in either crate iterates a hash map; the build is single-threaded and its output is
  the same bytes for the same input.
- Locks are worked out on welded positions and handed to the simplifier a vertex.
- A stuck group's vertices are locked for good, and so are vertices two sections share.
- `decode` allocates nothing before the length check and ends in `validate`.
- `layers.ron` gains two L0 rows and one peer edge, and the geometry runtime does not depend on
  the builder.

**Follow-ups (named, not in this WP).**
- GEOM-14: the cook step, the fallback budget and the rendered quality gate.
- GEOM-07 changes the stored form to pages with quantised vertices and local indices.
- The spec's throughput target (1 s a million triangles on a 16-core cook node) needs the
  groups of a level simplified in parallel through a `CookCtx::par_map`; today a level is one
  thread.
- `ClusterMeshFlags` (skinned, masked, two-sided, displaced) and a level cap for skinned
  meshes; morph targets and skin weights are not carried.
- The spec's 10,000-mesh nightly run of the crack-free property; today it is three meshes and
  about a thousand cuts a run.

**Built (review).** As above. A torus of 16,384 triangles builds 266 clusters over 8 levels,
each level exactly half the triangles of the one before, down to one root of 128 triangles; a
rippled sheet of 20,000 triangles builds 9 levels down to 77; no group stuck in either. The
crack-free test tries more than 900 cuts across three closed meshes, over 300 of which mix
levels, and every one is watertight. On a smooth torus the worst distance from a source vertex
to a cut is 1.25, 0.99 and 0.67 times the error the cut allowed, at 2,048, 1,024 and 128
triangles (the test allows 2.5). A torus of 262,144 triangles builds in 1.9 s in a debug build
on this container, single-threaded: about seven times the spec's target, unoptimised.

Differences from the text and limits:
- Everything under "Decisions made here" and "Split". The spec's `MeshletProcessor` over the
  pipeline's `Processor` trait, the 8-wide hierarchy, pages, vertex compression, the fallback
  mesh asset, the impostor and `ClusterMeshFlags` are not in this WP.
- **The quality gate is geometric, not rendered.** The outline asked for FLIP against a
  full-resolution render at three distances; nothing draws a `ClusterMesh` yet, so the gate
  here is the measured deviation above. The rendered gate is GEOM-14's.
- The error is the simplifier's, which weighs normals and uvs with positions when the mesh
  has them; it is a distance only for a mesh without attributes.
- A mesh with many small sections has a root or more a section and never simplifies across
  them.

Provisional on: GEOM-02 (while it is at `review`).

Still open:
- Person check: approve the `euc_geometry_format` and `euc_geometry_build` rows and their peer
  edge in `engine/layers.ron`, a protected file.
- Person check: build a real scanned or authored mesh of a million triangles or more and look
  at its cuts; every test mesh here is a generated torus or sheet.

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

### GEOM-14 Cluster cook step, fallback mesh and the rendered quality gate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GEOM-06, APIPE-09 | todo |

**Scope.** A cook step over `euc_ddc`'s `CookStep` that builds a `ClusterMesh` from a cooked mesh
through `Cooker::step_runner` (keyed on the mesh, the settings and `CLUSTER_BUILDER_VERSION`),
with the groups of a level simplified through `CookCtx::par_map`; a fallback mesh held to
`fallback_triangle_budget`; the cook report's per-mesh row; and the quality gate the spec asks
for, a cut drawn at three distances against the full-resolution mesh (FLIP mean at most 0.01).
Gate: the double-cook passes; the FLIP bound; the throughput budget measured.

**Spec.** Task slicing step 5 (the quality gate) and What to build item 7.
