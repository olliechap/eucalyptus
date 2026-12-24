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
  `occlusion` debug views (GEOM-01, done). Both keys are read but stay without `live: true`:
  they are session settings, and the settings check refuses a live session setting.
- `Skinning`, `SkinningFeature`: one compute pass (`geo.skin`) skins every registered skinned
  instance from the mesh pool into `geo.skinned`, linear or dual quaternion (`geo.skinning_method`,
  live), with posed bounding spheres; character rendering draws from it (GEOM-04, done).
- Meshlets: `Meshlets` registers a geometry's finest-LOD meshlets (`MeshletBounds`, from
  `build_meshlets` or from cooked triangle groups through `order_by_meshlets`);
  `CullingFeature::with_meshlets` culls them per main view (frustum, normal cone, previous-frame
  HZB) and rasterises survivors into `vis.ids` with indirect draws, records in `vis.clusters`;
  `meshlet_test` is the CPU twin, `MeshletReader` reads results back (GEOM-02, done). Skinned
  meshes stay on the instance path.
- The visibility buffer under `visbuffer` (GEOM-13, done): both instance-cull passes and the
  meshlet cull write every kept instance's records at its LOD into one record space, drawn into
  `vis.ids` once per instance at `MaterialClassify`; the renderer classifies them. Per-instance
  CPU work runs only when the scene's slots change (`bench_geometry_cpu`).
- The cluster builder (GEOM-06, done): `euc_geometry_build` turns a mesh into a `ClusterMesh`
  (`euc_geometry_format`, `MCLM` v1) of clusters at every level of detail, built by grouping,
  locked-boundary simplification and error propagation; any cut by the selection rule is
  watertight. Nothing draws or streams one yet.
- The cluster cook step (GEOM-14, done): the asset pipeline's `cluster_cook` builds a cooked
  mesh's `ClusterMesh` and its `FallbackMesh` (`MFBK`, within
  `geo.build.fallback_triangle_budget`) as a cached, per-host cook step with the groups of each
  level on the cook's workers, and a report row per mesh; `tests/cluster_quality.rs` renders a
  one-pixel cut against the full mesh at three distances.
- The impostor baker (GEOM-05, done): `euc_geometry_build::impostor` draws a mesh from a grid
  of directions on the CPU into an `Impostor` (`euc_geometry_format::impostor`, `MIMP` v1:
  albedo, normal and surface atlases); the asset pipeline's `impostor_cook` runs it as a
  cached cook step.
- Impostor rendering (GEOM-16, review): `Impostors` holds registered impostors and keyed,
  fadeable groups of placements; `ImpostorFeature` draws each main view's placements into the
  G-buffer as camera-facing quads that blend the three frames around the view with depth
  parallax; `geo.imposters` live; groups take a tint (`Impostors::set_tint`, CHAR-26, review).
- Impostor shadows (GEOM-22, done): shadow views draw each placement's depth with the same
  frames and coverage, biased in shadow texels; `geo.imposter_shadows` live.
- Impostor placements culled on the GPU (GEOM-23, done): groups of 256 placements or more
  live in a pool written when they change; each view culls it in a compute pass (frustum, range,
  last frame's HZB) into one indirect draw per impostor.
- Impostors for placed instances (GEOM-24, done): the instance cull hands an instance past its
  `imposter_distance` to the impostor path when its geometry has an impostor; shadow views switch
  at the main view's distance. The cross-fade is GEOM-25.
- Instancing at volume (GEOM-15, done): after each cull pass the batcher regroups every bin
  into one instanced draw per geometry and LOD on the GPU; `InstanceCulling` gives instances a
  LOD bias and a draw distance range; `InstanceBatch` spawns one mesh at many transforms.
- The mesh and impostor cross-fade (GEOM-25, done; GEOM-26, done): over `geo.imposter_fade_m`
  past the impostor distance both draw, split by one screen door, in main views, shadow views
  and the `visbuffer` id raster.
- Water culls nothing under it (GEOM-33, review): the pyramid for the next frame is built at
  `PostGeometry`, before the sea and the lakes write the depth.
- **Missing:** two-pass occlusion for meshlets, mesh shading, software
  raster, streamed pages, per-cell instance ranges (GEOM-09), the
  other `geo.debug_view` values, the agent surface. Settings: 16 keys, 6 live, 2 more read.

## Work packages

### GEOM-01 Freeze culling and debug views

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** `geo.freeze_culling` keeps the last culling camera so a developer can fly around and see
what was culled; `geo.debug_view` shows LOD and culled state.

**Tests.** `frozen_cull_keeps_counts_when_camera_moves`; a debug-view pixel check (`debug_views_tint_lods_and_show_occluded_instances`) in place of a golden (`reviews/done-sweep/batch16-ruling-c.md` C5).

**Settings.** Both keys read; they stay without `live: true` as Session settings.

**Done when.** `cargo test -p euc_geometry`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Freezing never affects shadow views' correctness.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-c.md` C5 (sample, passed), with its Tests and Settings lines corrected; record `reviews/done-sweep/GEOM-01.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### GEOM-02 Meshlet culling into the visibility buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | APIPE-07 | done |

**Goal.** Meshes with cooked meshlets are culled per meshlet (frustum, normal cone, HZB) and drawn
with indirect draws that write instance and triangle ids for REND-06.

**Read first.** Module spec task slicing step 3; APIPE-07's meshlet section format.

**Tests.** `meshlet_cull_matches_cpu_twin` (property test on random views); goldens of the test scene.

**Done when.** `cargo test -p euc_geometry -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.** Meshes without meshlets keep the instance path.

The test-scene goldens are replaced by `shared_scene_vis_ids_name_the_drawn_instances` (accepted,
`reviews/done-sweep/batch4-ruling-a.md` A7).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-a.md` A7 (sample, passed); the GPU test binary's adapter use (llvmpipe devices created) is in `ci-logs/done-sweep/extra-b4-gpu.log`, with GEOM-17 filed; record `reviews/done-sweep/GEOM-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### GEOM-03 Two-pass occlusion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GEOM-02 | done |

**Goal.** Objects that leave cover appear the same frame: draw last frame's visible set, build the
HZB, then test the rest against it.

**Tests.** `disoccluded_instance_drawn_same_frame` (scripted camera move behind a wall).

**Done when.** `cargo test -p euc_geometry`; `cargo run -p xtask -- ci`.

**Review.** No double draws (counts in `CullStatsReader`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-b.md` B5 (sample, passed); its GPU test binary (`tests/culling.rs`, L2775) ran 2.35 s in r2, so an adapter was present; record `reviews/done-sweep/GEOM-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### GEOM-04 Compute skinning

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** One compute pass skins every visible skinned instance into a shared buffer with refit
bounds, selected by `geo.skinning_method`, so many characters cost one dispatch. Character
rendering's own skinning pass (`char.skin`) moves onto this path.

**Read first.** `euc_char_render`'s `char.skin` pass; module spec task slicing step 4.

**Tests.** `compute_skinning_matches_vertex_skinning` within 1e-4; the crowd benchmark row (hard limit).

**Settings.** `geo.skinning_method` live.

**Done when.** `cargo test -p euc_geometry -p euc_char_render`; `cargo run -p xtask -- ci`.

**Review.** One skinning implementation remains, not two.

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): the crowd benchmark row (hard limit) of Tests: `bench_crowd_skinning` on a GPU with timestamps against the row; on lavapipe it records nothing.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-b.md` B8 and B13, with the architect's sign-off (delegated) for the `layers.ron` row; record `reviews/done-sweep/GEOM-04.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### GEOM-05 The impostor baker

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | GEOM-02, APIPE-09 | done |

**Goal.** A cooked mesh and its materials become a cooked impostor: an octahedral atlas of the
object seen from a grid of directions, with the albedo, normal, depth, roughness and metallic
a renderer needs to light one quad as if it were the object. The bake is a cached cook step, runs
on a CPU with no GPU, and gives the same bytes on every machine. It is the only impostor baker in
the engine: world partition's HLOD (`HlodImpostor`, WPART-20) and foliage name its assets by id.

**Split.** The outline was "Instancing and the impostor baker", size L and two things. This WP is
the baker and the cooked format. Instancing at volume is GEOM-15 (new, below), and drawing an
impostor at run time is GEOM-16 (new, below): neither needs the other to be reviewed.

**Read first.**
- Module spec: [Imposters](../../modules/rendering/geometry.md#imposters), GEO-D7, the
  `geo.build.imposter_*` settings.
- `euc_world/src/hlod.rs` (`HlodImpostor`) and `euc_world_cook/src/hlod_cache.rs` (WPART-19: a
  cook step keyed on a recipe that names its meshes by content hash).
- `euc_ddc/src/step.rs` (`CookStep`, `CookCtx::par_map`, `StepRunner`), `Cooker::step_runner`.
- `euc_asset_pipeline`: `collider_cook.rs` (a step over an L0 cook crate), `mesh.rs`
  (`decode_cooked_mesh`), `texture.rs` (`bc7_encode_block`, `bc4_encode_block`), `cook.rs`
  (`encode_material`).
- `euc_geometry_format` and `euc_geometry_build` (GEOM-06) for the split between a format crate
  and a build crate.

**Change.**
- `euc_geometry_format`: new module `impostor` (`Impostor`, `MIMP` version 1, the octahedral
  mapping and the rule that picks the three frames around a direction).
- `euc_geometry_build`: new module `impostor` (the CPU rasteriser and the baker).
- `euc_asset_pipeline`: new module `impostor_cook` behind the `mesh` feature (the cook step,
  block compression of the atlases, the settings), and a dependency on the two geometry L0
  crates. No change to `engine/layers.ron`: the pipeline is L1 and both crates are L0.
- Docs: the module spec's Implementation status, `geometry.settings.ron` (two keys live),
  `progress.md`, the asset pipeline spec's Implementation status (one paragraph).

**Decisions made here** (delegated; none marks an Open section Decided).
- **A CPU rasteriser, not the renderer.** A cook farm and these containers have no GPU, and a
  GPU's output differs by vendor, so a baked atlas would be keyed by GPU class. The baker draws
  with its own scanline rasteriser in plain `f32` and `f64` arithmetic: no `libm` call (the
  sRGB curve uses a fixed-count Newton root), so the step is `Determinism::Strict`.
- **The format is geometry's, in `euc_geometry_format`.** The runtime reads an impostor without
  linking the baker, as it reads a `ClusterMesh`. The crate keeps depending on no `euc_*` crate,
  so the atlas planes are stored in `MIMP` itself (a format tag and the levels' bytes), not as
  `MTEX` files.
- **The step lives in the asset pipeline**, as the collider step does over `euc_physics_cook`:
  it needs the cooked mesh and texture readers and the block encoders, which are the
  pipeline's. Other modules call it through `ImpostorCooker`; none bakes its own.
- **Three planes: a G-buffer, not a lit picture.** Albedo with coverage in alpha (sRGB); the
  normal in the frame's own space, x and y, z rebuilt (it always faces the camera); and a
  surface plane with depth, roughness and metallic. An impostor is then lit by the same deferred
  path as a mesh, under any sun. Block cooks store them as BC7 sRGB, BC5 and BC7.
- **Hemisphere or sphere.** `ImpostorLayout::Hemisphere` (the default) spends every frame on
  directions from the horizon up, for things that stand on the ground; `Sphere` covers every
  direction, for things seen from below.
- **Frames are a multiple of 16 pixels.** The atlas is `frames` × `frame_px`, with `frame_px`
  the largest multiple of 16 that fits `geo.build.imposter_atlas_px`: 2,048 and 12 give frames of
  160 and an atlas of 1,920. A 4x4 block then never spans two frames in the first three levels,
  and each level is filtered a frame at a time, so frames never bleed into each other.
- **Empty texels carry their neighbours' values** (dilated a frame at a time, and past the
  dilation the frame's mean), so filtering and block compression at a silhouette do not pull in
  black.
- **Raster coordinates are snapped to 1/256 of a sample.** Every edge function is then exact
  in `f64`, so a sample on an edge two triangles share goes to exactly one of them: no cracks
  and no double hits, on any machine.
- **Alpha.** A masked material is cut at its cutoff; a blended one is cut at one half. The
  baker draws with a depth buffer and has no order for blending.
- **The recipe names its inputs by content hash**, as WPART-19 does: a cache hit reads no mesh
  and no texture, and bytes that do not hash to what the recipe names are refused.
- **Spelling.** The module spec and the settings keys say "imposter"; the code and world
  partition say "impostor". The code follows world partition; the two keys keep their names.

**API.**
```rust
// euc_geometry_format::impostor
pub const IMPOSTOR_MAGIC: &[u8; 4] = b"MIMP";
pub const IMPOSTOR_VERSION: u16 = 1;
pub enum ImpostorLayout { Sphere, Hemisphere }
pub enum PlaneFormat { Rgba8, Bc7, Bc5 }
pub struct ImpostorPlane { pub format: PlaneFormat, pub levels: Vec<Vec<u8>> }
pub struct Impostor { pub layout: ImpostorLayout, pub frames: u16, pub frame_px: u16,
    pub bounds: Sphere, pub albedo: ImpostorPlane, pub normal: ImpostorPlane,
    pub surface: ImpostorPlane }
pub struct FrameWeight { pub x: u16, pub y: u16, pub weight: f32 }
pub fn grid_direction(layout: ImpostorLayout, grid: [f32; 2]) -> [f32; 3];
pub fn frame_direction(layout: ImpostorLayout, frames: u16, x: u16, y: u16) -> [f32; 3];
pub fn direction_to_grid(layout: ImpostorLayout, direction: [f32; 3]) -> [f32; 2];
pub fn frame_basis(direction: [f32; 3]) -> [[f32; 3]; 3];
pub fn frames_around(layout: ImpostorLayout, frames: u16, direction: [f32; 3]) -> [FrameWeight; 3];
pub fn frame_px_for(atlas_px: u32, frames: u16) -> u16;
pub fn level_count_for(frame_px: u16) -> u8;
impl Impostor {
    pub fn atlas_px(&self, level: usize) -> u32;
    pub fn level_count(&self) -> usize;
    pub fn frame_rect(&self, x: u16, y: u16, level: usize) -> ([u32; 2], u32);
    pub fn validate(&self) -> Result<(), ImpostorFormatError>;
    pub fn encode(&self) -> Vec<u8>;
    pub fn decode(bytes: &[u8]) -> Result<Impostor, ImpostorFormatError>;
}

// euc_geometry_build::impostor
pub const IMPOSTOR_BAKER_VERSION: u32 = 1;
pub struct BakeMesh<'a> { pub positions: &'a [[f32; 3]], pub normals: &'a [[f32; 3]],
    pub tangents: &'a [[f32; 4]], pub uv0: &'a [[f32; 2]], pub indices: &'a [u32],
    pub sections: &'a [BakeSection] }
pub struct BakeSection { pub first_index: u32, pub index_count: u32, pub material: u32 }
pub struct BakeTexture { pub width: u32, pub height: u32, pub rgba: Vec<u8>, pub srgb: bool }
pub enum BakeAlpha { Opaque, Mask(f32), Blend }
pub struct BakeMaterial<'a> { pub base_color: [f32; 4], pub metallic: f32, pub roughness: f32,
    pub normal_scale: f32, pub alpha: BakeAlpha, pub double_sided: bool,
    pub base_color_texture: Option<&'a BakeTexture>,
    pub metallic_roughness_texture: Option<&'a BakeTexture>,
    pub normal_texture: Option<&'a BakeTexture> }
pub struct ImpostorSettings { pub layout: ImpostorLayout, pub frames: u16, pub atlas_px: u32,
    pub supersample: u8, pub dilate_px: u8 }
pub struct ImpostorStats { pub frames: u32, pub frame_px: u16, pub atlas_px: u32, pub levels: u8,
    pub triangles: u32, pub coverage: f32, pub empty_frames: u32 }
pub struct BakedFrame { .. } // px, alpha, albedo, normal, depth, roughness, metallic, coverage
pub struct ImpostorBake<'a> { .. }
impl<'a> ImpostorBake<'a> {
    pub fn new(mesh: &BakeMesh<'a>, materials: &[BakeMaterial<'a>], settings: &ImpostorSettings)
        -> Result<Self, ImpostorBakeError>;
    pub fn frame_count(&self) -> u32;
    pub fn frame_px(&self) -> u16;
    pub fn bounds(&self) -> Sphere;
    pub fn render_frame(&self, index: u32) -> BakedFrame;
    pub fn render_view(&self, direction: [f32; 3], px: u16) -> BakedFrame;
    pub fn assemble(&self, frames: Vec<BakedFrame>) -> Result<(Impostor, ImpostorStats), ImpostorBakeError>;
}
pub fn bake_impostor(mesh: &BakeMesh<'_>, materials: &[BakeMaterial<'_>], settings: &ImpostorSettings)
    -> Result<(Impostor, ImpostorStats), ImpostorBakeError>;

// euc_asset_pipeline::impostor_cook (feature `mesh`)
pub const IMPOSTOR_STEP_NAME: &str = "euc.geometry.impostor";
pub const IMPOSTOR_STEP_VERSION: u32 = 1;
pub fn impostor_asset_id(mesh: AssetId) -> AssetId;
pub trait ImpostorAssets: Sync {
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String>;
    fn cooked_texture(&self, texture: AssetId) -> Result<Vec<u8>, String>;
}
pub struct ImpostorTexture { pub asset: AssetId, pub hash: ContentHash }
pub struct ImpostorMaterial { /* factors, alpha_mode, double_sided, three optional ImpostorTexture */ }
impl ImpostorMaterial { pub fn from_ir(material: &MaterialIr, textures: &[ImpostorTexture]) -> Self; }
pub struct ImpostorSource { pub mesh: AssetId, pub mesh_hash: ContentHash,
    pub materials: Vec<ImpostorMaterial> }
pub struct ImpostorCookSettings { pub bake: ImpostorSettings, pub compression: Compression }
impl ImpostorCookSettings {
    pub fn from_values(values: &Values) -> Self;
    pub fn load(project_root: &Path) -> Result<Self, AssetError>; // config/geometry.ron
}
pub struct ImpostorCooker<'a> { pub runner: &'a StepRunner, pub assets: &'a dyn ImpostorAssets,
    pub settings: ImpostorCookSettings }
pub struct CookedImpostor { pub asset: AssetId, pub bytes: Vec<u8>, pub stats: ImpostorStats,
    pub cache_hit: bool, pub verified: Option<bool>, pub warnings: Vec<String> }
impl ImpostorCooker<'_> {
    pub fn cook(&self, source: &ImpostorSource) -> Result<CookedImpostor, ImpostorCookError>;
    pub fn double_cook(&self, source: &ImpostorSource) -> Result<bool, ImpostorCookError>;
}
```

**Steps.**
1. The format: the octahedral maps for both layouts and their inverses, the frame basis, the
   three frames around a direction with their weights, `Impostor` with `validate`, and the
   `MIMP` codec, whose reader checks every length against the file before it allocates.
2. The rasteriser: an orthographic view of the bounding sphere along a frame's direction,
   edge functions with a top-left rule at `supersample`² samples a texel, a depth buffer,
   back-face culling unless the material is two-sided, per-sample albedo, normal (with the
   normal map when the mesh has tangents), roughness and metallic, textures sampled bilinearly
   at a level picked a triangle from its texel density.
3. The resolve: each texel averages its covered samples; alpha is the share covered. Empty
   texels within `dilate_px` of the silhouette take their covered neighbours' values, ring by
   ring, and the rest the mean of the frame's covered texels. Lower levels are a
   coverage-weighted box filter of a frame, filled the same way.
4. `ImpostorBake`: checks the mesh, the materials and the settings; `render_frame` is pure and
   `Sync`, so the step runs the frames through `CookCtx::par_map`; `assemble` writes the frames
   into the three atlases in frame order.
5. The step: the recipe (settings, the mesh's id and hash, each material with its textures' ids
   and hashes), the reads through `ImpostorAssets` checked against the recipe, the bake, block
   compression when the settings ask, and the packed output (stats and `MIMP`).
   `ImpostorCookSettings::from_values` reads `geo.build.imposter_views` and
   `geo.build.imposter_atlas_px`.

**Tests.**
- `euc_geometry_format` (`impostor` unit tests): `a_frame_direction_maps_back_to_its_frame`,
  `the_three_weights_sum_to_one_and_rebuild_the_direction`,
  `a_hemisphere_never_looks_from_below`, `the_frame_basis_is_orthonormal_everywhere`,
  `frame_sizes_are_whole_blocks_at_every_level`,
  `an_impostor_round_trips_and_the_bytes_are_stable`, `hostile_bytes_are_errors_never_panics`,
  `validate_names_what_is_wrong`.
- `euc_geometry_build` (`tests/impostor.rs`, on meshes generated in the test):
  `a_sphere_fills_the_disc_of_every_frame` (coverage against π/4),
  `depth_and_normals_are_the_spheres` (against the analytic sphere),
  `each_frame_sees_the_side_it_faces` (a cube with six colours),
  `a_masked_texture_cuts_holes`, `back_faces_are_culled_unless_two_sided`,
  `a_normal_map_tilts_the_normal`, `empty_texels_carry_their_neighbours_colour`,
  `lower_levels_keep_frames_apart`, `blended_frames_approach_a_direct_view` (the three frames
  around a direction, blended by their weights, against `render_view` from that direction),
  `the_bake_is_the_same_bytes_in_any_frame_order` (frames drawn last to first on three
  threads, and a pinned hash of the bytes), `bad_meshes_and_settings_are_refused`; unit tests
  `the_srgb_curve_matches_the_standard_and_round_trips` and
  `a_texture_filters_down_to_one_texel_and_wraps`.
- `euc_asset_pipeline` (`tests/impostor_cook.rs`): `an_impostor_cooks_once_and_then_hits`,
  `the_double_cook_agrees_for_any_worker_count`, `an_edit_to_any_input_changes_the_key`,
  `bytes_that_do_not_match_the_recipe_are_refused`,
  `a_sheet_seen_from_behind_warns_on_every_cook`, `block_cooks_stay_close_to_plain_ones`,
  `settings_come_from_the_project`, `the_asset_id_is_the_meshs_sub_asset`.

**Settings.** `geo.build.imposter_views` and `geo.build.imposter_atlas_px` become live.
`geo.imposters` (the run-time toggle) stays without `live`: GEOM-16 reads it.

**Done when.**
- `cargo test -p euc_geometry_format -p euc_geometry_build`
- `cargo test -p euc_asset_pipeline --test impostor_cook`
- `cargo tree -p euc_geometry_format -e normal --prefix none | grep -c '^euc_'` prints 1
- `cargo run -p xtask -- check-deps`, `check-server` and `check-settings`
- `cargo run -p xtask -- ci`

**Review.**
- No `libm` call, clock, RNG or hash-map iteration in the format, the baker or the step; the
  step is `Strict`.
- `render_frame` reads only the bake; frames are assembled in index order whatever the worker
  count.
- `Impostor::decode` allocates nothing before the length checks and ends in `validate`.
- The step refuses a mesh or texture whose bytes do not hash to the recipe's.
- The pipeline's new dependencies are L0 and behind `mesh`; a 2D build links neither.

**Follow-ups (named, not in this WP).**
- GEOM-16 draws impostors (one quad an instance, three frames blended with depth parallax).
- The `eucalyptus-cook` binary does not bake impostors by itself: which meshes get one is a
  choice of the content (a foliage type, an HLOD source), so foliage (TERR-13) and the world
  cook call `ImpostorCooker` with the meshes they place.
- Emissive, occlusion and vertex colours are not baked; a second UV set is not sampled.

**Built (review).** As above. With the default settings (12 views a side, an atlas of at most
2,048) an impostor is 144 frames of 160 texels in three atlases of 1,920 with four levels:
58.8 MB as RGBA8 and a quarter of that block-compressed. A lumpy closed mesh of 160,000 triangles
bakes in 2.0 s on one thread in a release build in this container; the step draws frames on the
cook's workers. A sphere fills each frame's disc to within 1% of π/4 of the frame, its normals
are within 0.03 and its depth within 0.01 of the analytic sphere, and a cube head on is one
face's colour, material and depth exactly. The three frames around a direction, blended by
their weights with no parallax, differ from a direct view of a 1 by 2 by 0.5 box by a mean
alpha error under 0.06 with 8 views a side and under 0.03 with 16. Block-compressed against
plain, on flat-coloured faces in frames of 64: albedo 42 dB where the object shows, alpha 55 dB,
surface 51 dB at the first level, and the normal's x and y within 11 of 255.

Differences from the text and limits:
- Everything under "Decisions made here" and "Split". The spec says 12 by 12 views in an atlas
  of 2,048; that is 170.67 texels a frame, so frames are 160 and the atlas 1,920.
- **The block encoder is the texture cook's** (`bc7_encode_block`, BC7 mode 6: one line of
  colours a block). A block that holds a hard edge between two colours and a silhouette as
  well is where it does worst (20 dB on a checker of saturated colours in frames of 32). A
  better BC7 encoder is the asset pipeline's to build and helps every texture.
- **No parallax in the blend test.** `frames_around` gives the frames and weights; the depth
  plane is there for the runtime's parallax (GEOM-16), and nothing here reprojects with it.
- A frame holds `f32` texels until it is written, 40 bytes each: about 150 MB for the default
  atlas and 2.7 GB for the largest (8,192). The step does not ask the cook's memory gate.
- Skinned meshes bake in their bind pose (a warning); vertex colours, emissive, occlusion and a
  second UV set are not baked; a blended material is cut at one half.
- The pinned hash in `the_bake_is_the_same_bytes_in_any_frame_order` was made on x86-64 Linux.
  The claim that other targets give the same bytes rests on the arithmetic used, and has not
  been run on one.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

Provisional on: GEOM-02, APIPE-09 (both at `review`).

Still open:
- Carried to GEOM-16 (delegated review, Decision Maker, 2026-11-21): GEOM-05: look at a baked atlas of a real tree and a real building (the three planes at each level), and at the object lit from its impostor once GEOM-16 draws one. Every test mesh in GEOM-05 is a generated sphere, box or sheet.
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-21): GEOM-05: run the_bake_is_the_same_bytes_in_any_frame_order (euc_geometry_build tests/impostor.rs) on an ARM machine and on Windows; the pinned hash must hold there. By reading, the bake uses f64 basic operations and IEEE sqrt only, with no libm.
- Person check (delegated, Decision Maker, 2026-11-21): the asset pipeline's dependency on euc_geometry_build and euc_geometry_format under its mesh feature (both L0, no layers.ron change): met, ci-logs/done-sweep/main-ci-79325fa8.log L13505 (layer check) and L13510 (server check); reviews/done-sweep/batch12-ruling-b.md B3.
- Whether foliage types and HLOD sources bake with the hemisphere or the sphere layout is
  theirs to choose when they call the step (TERR-13, world partition).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B3, with one person check met (delegated), the atlas look carried to GEOM-16, the ARM and Windows hash to VER-23, and GEOM-20 filed; its extra commands are in `ci-logs/done-sweep/extra-b12.log`:6 to :12; record `reviews/done-sweep/GEOM-05.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### GEOM-06 Cluster DAG builder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | GEOM-02 | done |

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

Still open:
- Person check (delegated, Decision Maker, 2026-11-20): the `euc_geometry_format` and `euc_geometry_build` rows and
  their edge in `engine/layers.ron`, met (`reviews/done-sweep/batch5-ruling-b.md` B8).
- Carried to GEOM-08 (delegated review, Decision Maker, 2026-11-20): build a real scanned or authored mesh of a million triangles or more and look
  at its cuts; every test mesh here is a generated torus or sheet.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-b.md` B8, with the architect's sign-off (delegated) for the `euc_geometry_format` and `euc_geometry_build` rows and their edge in `engine/layers.ron`, and the million-triangle Person check carried to GEOM-08; record `reviews/done-sweep/GEOM-06.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### GEOM-07 Page streaming

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | GEOM-06, IO-06 | todo |

**PR 1087 ruling (2026-12-15, `reviews/p4-architect-questions-2026-12-15-ruling.md`).** Approved with no conditions.


**Goal.** A cooked `ClusterMesh` is stored as a small always-resident root (header, the
coarsest clusters) and fixed-size streaming pages of finer clusters, with quantised vertices and
8-bit local indices. At run time a `GeometryPageTable` keeps a GPU pool of page slots and a table
from `(mesh, page)` to slot, reads pages through `euc_io` by priority and deadline, places them
and evicts the least recently used, so a mesh can always be drawn at its coarsest resident cut.
This WP builds the stored form, the residency and the uploads; nothing draws a `ClusterMesh` yet
(GEOM-08's GPU traversal is the first consumer and the GPU feedback's writer). Requests come
through one entry point that GEOM-08's feedback will call; here a CPU twin of the cut asks.
Expanded from the outline against `main` at `2b25b29c7`.

**Read first.** Module spec: Streaming geometry pages, What to build items 5, 7, 9 and 10, Data
formats (`ClusterMesh` cooked layout), Performance budgets (page pool, `geo.page_latency_frames`,
coarser-than-target at 300 km/h), Test plan (Streaming, Fuzz), Known traps. `euc_geometry_format`
(`lib.rs`: `ClusterMesh`, `Cluster`, `Cut`, `select`; `codec.rs`: `MCLM` v1);
`euc_geometry_build` (`build_cluster_mesh_with`: levels and groups); `euc_asset_pipeline`
(`cluster_cook.rs`: the cook step and its report). The pattern to copy for reads and residency:
`euc_renderer_vt` (`io.rs`: `IoPageSource`, `VtOpen`; `cache.rs`: `PageCache`; `system.rs`:
ranks, in-flight caps, cancel after 30 frames; `tests/drive.rs`). `euc_io`: `IoSource::AssetRange`,
`IoPriority`, `Deadline`, `ResidencyManager`. IO-06's Decisions (one detail number a level).

**Change.**
- `euc_geometry_format`: `MCLM` version 2 (`codec.rs`; version 1 is still read, as one root page
  holding everything, so cooked caches and tests keep working). New `page.rs`: `PageLayout`
  (the root's and each page's byte range, each page's clusters and the pages it depends on),
  `GeometryPage` (decoded: cluster records, quantised positions on the mesh's grid, octahedral
  normals 2 × 16 bits, uv0 quantised per cluster 2 × 16 bits, a local vertex list and 8-bit local
  triangles per cluster), `pack_pages` (clusters into pages in DAG order: coarsest level first,
  a group never split across pages, each page at most `PAGE_BYTES` = 128 KiB; the root holds the
  roots and the coarsest levels that fit in `ROOT_BYTES` = 16 KiB), `decode_page` (refuses
  anything outside the page and never panics; a fuzz target), and `ClusterMesh::page_of(cluster)`.
  The selection rule does not change.
- `euc_geometry_build`: `build_cluster_mesh_with` writes version 2 through `pack_pages`, with
  positions on `geo.build.position_precision_m`'s grid (made live here). The cook report row
  gains `pages` and `bytes` (the spec's report fields).
- `euc_geometry`: new `streaming.rs`: `GeometryPageTable` (CPU mirror and GPU: a pool buffer of
  `geo.pool_mb` in page slots, a table buffer of slot words a mesh, residency by LRU over the
  last frame each page was used, root pages and pages used in the last 8 frames protected),
  `GeometryStreamer` (mesh registration by `AssetId`, reading the root at registration, then
  pages by `IoSource::AssetRange`, ranked by priority, at most `geo.max_page_requests_per_frame`
  a frame and `geo.max_pages_in_flight` in flight, reads no request has wanted for 30 frames
  cancelled), `PageRequest` and the `request` entry point, `prefetch(id, max_error, deadline)`,
  and a `PageSource` trait like the virtual texture's (an IO source, and a test's model). The
  upload of an arrived page goes into its slot through the frame's command list; the table
  points at it from the next frame. A page whose dependencies are not resident is not placed
  (its clusters could not fall back to a parent).
- `euc_geometry` gains `euc_io` and `euc_asset_db` (both lower layers; the spec's Depends on
  already lists io-streaming and asset-database). No new crate, no third-party dependency.
- Settings: `geo.pool_mb` and `geo.max_page_requests_per_frame` made live;
  `geo.max_pages_in_flight` (new, 1 to 1024, default 128, live) and
  `geo.build.position_precision_m` made live.

**API.**

```rust
// euc_geometry_format
pub const PAGE_BYTES: usize = 128 * 1024;
pub const ROOT_BYTES: usize = 16 * 1024;
pub struct PageLayout { pub root: (u64, u64), pub pages: Vec<PageInfo> }
pub struct PageInfo { pub range: (u64, u64), pub clusters: std::ops::Range<u32>, pub depends_on: Vec<u32> }
pub fn pack_pages(mesh: &ClusterMesh, grid_m: f32) -> Result<(Vec<u8>, PageLayout), FormatError>;
pub fn decode_page(bytes: &[u8], info: &PageInfo) -> Result<GeometryPage, FormatError>;
impl ClusterMesh { pub fn page_of(&self, cluster: u32) -> Option<u32>; }   // None: in the root

// euc_geometry::streaming
pub struct PageKey { pub mesh: GeometryId, pub page: u32 }
pub struct PageRequest { pub key: PageKey, pub priority: f32, pub deadline_frames: u32 }
pub trait PageSource { fn request(&mut self, ...); fn cancel(&mut self, key: PageKey); fn poll(&mut self, out: &mut Vec<PageArrival>); }
impl GeometryStreamer {
    pub fn new(settings: StreamSettings) -> Self;
    pub fn register(&mut self, asset: AssetId, layout: PageLayout, root: GeometryPage) -> GeometryId;
    pub fn unregister(&mut self, id: GeometryId);
    pub fn request(&mut self, requests: &[PageRequest]);          // GEOM-08's feedback, a CPU cut
    pub fn prefetch(&mut self, id: GeometryId, max_error: f32, deadline_frames: u32);
    pub fn update(&mut self, frame: u64, source: &mut dyn PageSource) -> &PageFrame; // placed, evicted, table rows
    pub fn residency(&self, id: GeometryId) -> MeshResidency;     // resident pages / total, coarsest cut resident
    pub fn stats(&self) -> PageTableStats;                        // requests, uploads, evictions, latency
}
impl GeometryPageTable { pub fn bindings(&self) -> PageTableBindings; pub fn pool_capacity_pages(&self) -> u32; }
pub fn cut_requests(mesh: &ClusterMesh, layout: &PageLayout, resident: &dyn Fn(u32) -> bool,
                    cut: &Cut, out: &mut Vec<PageRequest>);       // the CPU twin of GEOM-08's feedback
```

**Steps.**
1. Pages in the format: `pack_pages`, `decode_page`, `MCLM` v2 with the layout after the header,
   v1 still decoded. Unit tests first: round trip within the grid, a group never split, root
   within 16 KiB, dependencies only on coarser pages, version 1 still read.
2. The builder and the cook step write v2; the cook report's `pages` and `bytes`.
3. `GeometryStreamer` on the CPU with a model page source: ranks, caps, deadlines, cancel,
   LRU with the protected set, dependencies before dependants, `residency`.
4. `GeometryPageTable` on the GPU: pool and table buffers, uploads of arrived pages, a table
   row per mesh; `bindings` for GEOM-08.
5. `cut_requests`: the pages a `Cut::View` wants that are not resident, by projected error.
6. The drive: `tests/stream_drive.rs`, a CPU twin at 300 km/h over a route lined with cooked
   meshes (a rock and a building-sized mesh, instanced along it) against the
   `console_baseline` modelled device, as REND-04's drive.

**Tests.**
- Units (format): `pages_round_trip_on_the_grid`, `a_group_stays_in_one_page`,
  `the_root_fits_and_holds_the_roots`, `pages_depend_only_on_coarser_pages`,
  `version_1_is_read_as_one_root`; a fuzz target `decode_page`.
- `euc_geometry/tests/streaming.rs`: `the_root_is_resident_at_registration`,
  `a_cut_asks_for_its_pages_coarse_first`, `requests_past_the_cap_wait`,
  `unwanted_reads_are_cancelled_after_30_frames`, `eviction_keeps_roots_and_recent_pages`,
  `a_page_waits_for_its_dependencies`, `decisions_replay` (a fixed request and arrival stream
  gives the same residency hash).
- `tests/streaming_gpu.rs` (lavapipe): an arrived page's bytes are in its slot and the table
  names the slot the next frame; an evicted slot's row is cleared.
- `tests/stream_drive.rs`: `drive_300_streams_pages_in_time`: `geo.page_latency_frames` p95 for
  pages within 50 m against 3 (limit 6); frames drawing a coarser cut than wanted against 0.5%
  (limit 2%); evict-and-ask-again of the same page under 1% a second.

**Settings.** `geo.pool_mb`, `geo.max_page_requests_per_frame` and
`geo.build.position_precision_m` made `live: true`; `geo.max_pages_in_flight` new (live).

**Done when.** `cargo test -p euc_geometry_format -p euc_geometry_build -p euc_geometry
-p euc_asset_pipeline`; the drive within its limits; `cargo run -p xtask -- ci`.

**Review.** The cut rule (`select`) is unchanged and a v2 mesh selects the same clusters as v1
for any cut. No per-frame allocation in `update` once warm. The decoder refuses every
out-of-range offset. The pool and table are charged to the residency manager like the virtual
texture atlas.

### GEOM-08 Persistent traversal and cluster culling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | GEOM-07, GEOM-03 | todo |

**Scope.** Persistent-thread DAG traversal with cluster culling and two-pass occlusion.

**Spec.** Task slicing step 7.

Still open:
- Person check: GEOM-06: build a real scanned or authored mesh of a million triangles or more and look at its cuts; every test mesh here is a generated torus or sheet.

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
| P3a | L | REND-06, GEOM-02, GEOM-03, GEOM-04 | done |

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

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): run bench_geometry_cpu on the reference machine and record its samples (0.15 ms target, 0.3 ms hard limit).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-b.md` B3 (sample, passed), with the qa-lead's `bench_geometry_cpu` baseline sign-off (delegated), GEOM-18 filed, and the reference bench carried to VER-20; record `reviews/done-sweep/GEOM-13.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### GEOM-17 Meshlet cull past one dispatch

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | GEOM-02 | done |

**Goal.** Meshlet culling works for any item count. `dispatch(item_count.div_ceil(64), 1, 1)`
(`euc_geometry/src/meshlet.rs`:896), with one item per instance and meshlet (:760), passes WebGPU's
65,535-workgroup limit at about 4.19 million items (for example 2,100 instances of a 2,000-meshlet
mesh), and at 8 million items the items buffer passes the 128 MiB binding limit; either is a
validation error. Split the dispatch or use two dimensions, and bound the items buffer. Off the
P3b → P4 gate. Filed by the GEOM-02 done ruling (`reviews/done-sweep/batch4-ruling-a.md` A7).

**Tests.** An item count past 65,535 × 64 (CPU-side, or with the limit lowered).

**Spec.** [geometry.md](../../modules/rendering/geometry.md) (meshlets).

**Built.** `euc_geometry::meshlet`. The work items are now one entry per instance
(`MESHLET_ENTRY_STRIDE`, 32 B: slot, first meshlet, the mesh's first index and base vertex, then
the instance's first work item and meshlet count), not one per (instance, meshlet); an
invocation finds its instance by a binary search over the entries' first work items
(`meshlet_work_item` is the CPU twin) and its meshlet by the offset. The dispatch is rows of at
most 65,535 workgroups (`meshlet_dispatch`, `MAX_WORKGROUPS_PER_DIMENSION`), as many rows as
the count needs, so 2,100 instances of a 2,000-meshlet mesh (4.2M tests) are two rows. The
entries are bounded by the device's storage binding and buffer sizes (4,194,304 instances at
WebGPU's 128 MiB), and the total tests by `u32`; an instance past either keeps the instance
path, which draws it at its LOD (counter `meshlet.left_out`). Tests: the CPU twins over GEOM-17's
example and uneven runs (`work_past_one_dispatch_row_is_numbered_once_each`); on lavapipe, twelve
meshlet spheres culled with one workgroup a row keep exactly the records and counts one dispatch
keeps, and with room for five entries the other seven are drawn once each from the instance
cull (`the_meshlet_cull_spans_dispatch_rows_and_bounds_its_items`).
- Provisional on: GEOM-02 (done).
- Choices: one entry per instance and a binary search rather than one item per meshlet, so the
  items buffer grows with instances, not with instances × meshlets (16 B per meshlet test
  before, 32 B per instance now), and is written in the same CPU scan; rows of workgroups rather
  than several dispatches, so the pass stays one dispatch with one bind group. 65,535 is used on
  every adapter rather than read from it: it is WebGPU's guaranteed minimum and `euc_rhi` does
  not expose the limit.
- Still open: a scene of more than about 4.2M meshlet instances (past the binding) puts the rest
  on the instance path whole; the cluster DAG (GEOM-08) replaces this path for large worlds.
- Person check: none beyond CI; no new golden.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 13; record `reviews/done-sweep/GEOM-17.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`.

### GEOM-18 Bound the visbuffer cluster records

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | GEOM-13 | done |

**Goal.** Off the P3b → P4 gate. Filed by the GEOM-13 done ruling (`reviews/done-sweep/batch10-ruling-b.md` B3), like GEOM-17. The
record space is 3 × capacity × 16 B, where capacity is each instance's largest LOD record count
summed over all instances. That passes the 128 MiB binding limit at about 2.8M records (GEOM-15's
forest under the visbuffer); `ensure` then fails and the renderer's unculled LOD0 raster takes
over. Bound the capacity, or size it by group.

**Tests.** A scene past the bound keeps culling, with the records within the binding limit.

**Spec.** [geometry.md](../../modules/rendering/geometry.md) (visibility buffer).

**Built.** `euc_geometry::visbuffer`, `culling`. The record capacity per group is
`vis_record_capacity(wanted, binding)`: the CPU's upper bound (every instance at its largest
LOD plus every meshlet test), or as many records as three groups of 16 B fit in the device's
storage binding and buffer sizes, whichever is fewer (2,796,202 a group at 128 MiB). So `ensure`
no longer fails past the binding and the renderer's unculled LOD 0 raster no longer takes over:
the culls keep writing up to the bound, and the clamp pass, which already kept draws inside
their regions, now also counts per group the records it cut (`VIS_DRAWS` words 24 to 26, read as
`VisFrame::dropped`). `CullingFeature::with_record_bytes` lowers the bound for tests. Tests:
`the_record_space_stays_inside_the_binding` (the forest's 2.8M bounded to 2,796,202 within
128 MiB) and, on lavapipe, `a_bounded_record_space_keeps_culling_and_counts_what_it_drops`: a
16-record sphere under a 4-record bound keeps culling (the renderer's raster does not run), its
records stay inside 192 bytes and 12 are counted dropped; unbounded, none are.
- Provisional on: GEOM-13 (done).
- Choices: bound the shared capacity rather than size each group separately. The upper bound
  counts every instance at its largest LOD, unculled; what a frame keeps after frustum,
  occlusion and LOD selection is a small share of it, and 2.8M records a group is 358M
  triangles a group, more than any frame draws, so the bound is not met in practice and per-group
  sizing would add CPU work per slot change (mirrored instances are known only on the GPU) for
  no gain. Dropped records are counted, not hidden.
- Still open: nothing reads `VisFrame::dropped` outside tests yet; a debug view or a metric
  could surface it (the agent surface is not built).
- Person check: none beyond CI; no new golden.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 14; record `reviews/done-sweep/GEOM-18.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`.

### GEOM-19 Per-instance cull data on the meshlet path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | GEOM-15 | done |

**Goal.** Off the P3b → P4 gate. Filed by the GEOM-15 done ruling (`reviews/done-sweep/batch11-ruling-b.md` B3). The meshlet cull
(`MESHLET_CULL_WGSL`) never reads `InstanceCullData`, so under the visibility-buffer pipeline no
distance range or LOD bias applies to a meshlet geometry's instances. Apply both in the meshlet
cull.

**Tests.** A meshlet geometry past `max_distance` draws nothing in a main view. A shadow view keeps
a caster past `max_distance` (no test asserts the Review's last item today; the shadow test covers
occlusion and non-casters only).

**Spec.** [geometry.md](../../modules/rendering/geometry.md) (instancing at volume).

**Built.** `euc_geometry::meshlet`, `culling`. The meshlet cull binds the per-instance
cull data (binding 7, flag 2) and applies it as the instance cull does: in perspective views the
draw distance range from the instance's bounds centre, and the LOD bias on the error threshold
(`geo.error_threshold_px`, now passed to the meshlet cull). Meshlets are the finest LOD only, so
a LOD bias alone would change nothing; under `visbuffer` the two culls now hand an instance over
by LOD instead: both pick its LOD with one shared WGSL function (`PICK_LOD_WGSL`, the instance
cull's former inline loop, so the two agree bit for bit), the meshlet cull keeps the instances
picked at LOD 0, and the instance cull writes the records of meshlet instances it picks past
LOD 0 (its meshlet-slot mask now skips only LOD 0). So a meshlet geometry with coarser LODs gets
them at distance, and its LOD bias moves the hand-over. Under `deferred` the meshlet cull applies
the distance range only. Tests: on lavapipe,
`meshlet_instances_keep_their_distance_range_and_lod_bias` (a meshlet sphere past a 1 m range has
no records and none of its meshlets are tested; with a LOD bias of 8 it has exactly the instance
cull's LOD 2 record and no meshlet tests; both instances in the ids), and
`a_shadow_view_keeps_a_caster_past_its_draw_distance` (the main view distance culls it, the
shadow view draws it).
- Provisional on: GEOM-15 (done).
- Choices: the LOD hand-over rather than ignoring the bias. Without it a meshlet geometry draws
  its finest LOD at every distance; with it the meshlet path is the near path and the instance
  path the far one, each instance from one cull as GEOM-13 requires. A disoccluded meshlet
  instance past LOD 0 now also gets the instance cull's late pass.
- Still open: meshlets for LODs past the finest (with the cluster DAG, GEOM-08).
- Person check: none beyond CI; no new golden.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 15; record `reviews/done-sweep/GEOM-19.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`.

### GEOM-20 Impostor step asks the cook's memory gate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | GEOM-05 | done |

**Goal.** Off the P3b → P4 gate. Filed by the GEOM-05 done ruling (`reviews/done-sweep/batch12-ruling-b.md` B3). The baker holds f32
frames at about 40 B a texel, about 2.7 GB at the settings cap (an 8192 atlas), plus a sample
buffer per worker, and the step does not ask the cook's memory gate. Reserve the estimated peak
through the gate before baking.

**Tests.** A step over the gate's limit waits or is refused, rather than allocating.

**Spec.** [geometry.md](../../modules/rendering/geometry.md) (impostors).

**Built.** `euc_geometry_build::impostor::bake_memory_estimate(settings, vertices,
workers)` gives a bake's peak: every frame's `f32` texels at level 0 and the level below, the
three atlases at every level, and per worker a frame's samples and depths, its projected vertices
and its texels (2.6 GB plus per-worker buffers at the settings cap, the ruling's figure). The
impostor step reserves it through the cook's `MemoryGate` (`cook.max_memory_gb`) after reading
the mesh and before decoding textures or baking, and holds the permit until it returns; a cache
hit reserves nothing. `ImpostorCooker` has a new `gate` field (`Cooker::memory_gate()`, new;
`None` for tools outside a cook), and `euc_ddc::CookCtx::workers` (new) gives the estimate the
worker count. Tests: `the_memory_estimate_follows_the_atlas`; `a_bake_waits_for_the_memory_gate`
(with the gate held, the bake waits and has not finished; released, it bakes, the gate's peak
covers the estimate, and a second cook from the cache leaves the gate's stats unchanged).
- Provisional on: GEOM-05 (done).
- Choices: wait, not refuse. The gate's rule for every step is that one whose estimate alone
  passes the cap runs once nothing else holds memory; the impostor step follows it, so an 8192
  atlas on a small cap still bakes, alone. The gate is a field of the cooker rather than
  something `euc_ddc`'s step runner holds, because the gate lives in the asset pipeline above it.
- Still open: world partition's HLOD cook does not bake impostors yet (WPART-20), so nothing in a
  cook passes the gate today but a direct `ImpostorCooker`.
- Person check: none.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 16; record `reviews/done-sweep/GEOM-20.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`.

### GEOM-21 Close the cluster cut's quality gap at 2.5 m

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GEOM-14 | done |

**Goal.** On the geometry module's quality gate, off the P3b → P4 gate. Filed by the GEOM-14 done
ruling (`reviews/done-sweep/batch23-ruling-b.md` B3). The spec's bound, FLIP mean ≤ 0.01 per test mesh at 3 distances
([geometry.md](../../modules/rendering/geometry.md)), stands at 2.5 m, where the one-pixel cut
gives 0.0169 when the mesh fills the view. Bring it to ≤ 0.01. Candidates: normals per cluster
level, an attribute-aware error, or the gate's framing (a framing change needs a person). Then drop
the 0.02 branch in `cluster_quality.rs`.

**Tests.** `a_one_pixel_cut_looks_like_the_full_mesh_at_three_distances`, with 0.01 at every
distance.

**Spec.** [geometry.md](../../modules/rendering/geometry.md) (quality gate).

**Built.** The cause is the gate's test mesh, not the builder or the cut rule: the
rock was a `SourceMesh` with positions and uvs and no normals, so the builder's normal-aware
error (`ClusterBuildSettings::normal_weight`, 0.5 by default, which the cook step uses with
every cooked mesh's normals) was off, and the gate measured a hierarchy simplified by position
alone. A one-pixel geometric error does not bound shading: the rock's finest lumps (5 mm high,
about 5 cm across) are under a pixel of position at 2.5 m but tilt the normal by up to 0.6 rad,
so a position-only cut flattens what the light shows. `tests/cluster_quality.rs` now gives the
rock smooth normals (area-weighted over each position, so the uv seam's two copies share one, as
an importer computes them) and draws both meshes with the cluster mesh's normals; the 0.02 branch
is gone and 0.01 holds at every distance. Measured on lavapipe (FLIP mean; triangles of the
cut):

| | 2.5 m | 6 m | 15 m |
|---|---|---|---|
| before: no normals, one-pixel cut | 0.0169 (10,179) | 0.0041 (2,388) | 0.0008 (596) |
| no normals, half-pixel cut | 0.0133 (18,855) | 0.0037 (4,783) | 0.0008 (1,194) |
| no normals, cut's own normals | 0.0168 | 0.0040 | 0.0008 |
| no normals, the rock without its finest lumps | 0.0068 | 0.0027 | 0.0008 |
| **normals, weight 0.5 (the default), one-pixel cut** | **0.0089 (19,178)** | **0.0023 (9,579)** | **0.0006 (2,389)** |
| normals, weight 1 | 0.0067 (30,354) | 0.0018 | 0.0005 |
| normals, weight 2 | 0.0048 (38,372) | 0.0012 | 0.0003 |

So "normals per cluster level" (recomputing each cut's normals) changes nothing, the threshold is
not the lever (a half-pixel cut keeps as many triangles as the normal-aware cut and is still over),
and the finest lumps alone are most of the gap. The normal-aware cut spends about twice the
triangles at 2.5 m, and four times at 15 m, which is the cost of keeping what shading shows. Two
facts the measurement corrected: the renders are deterministic frame to frame (the same mesh
drawn three times gives FLIP 0 at every distance), and at 2.5 m the rock covers 12% of the view,
not all of it; the mean is over the whole frame, so per covered pixel the error is larger, and
more so farther away (0.14, 0.20, 0.25 before; the bound counts the frame).
- Provisional on: GEOM-14 (done).
- Choices: the gate's mesh carries normals because the cook gives the builder normals for every
  mesh; the bound, the distances, the framing and the builder's default weight are unchanged
  (the default already passes, by 11% at 2.5 m on lavapipe).
- Still open: whether the gate should count covered pixels only (a framing change, for a
  person): by that measure no cut here is within 0.01 at any distance. A mesh imported without
  normals is built by position alone and its cuts are worse; the importers compute normals.
- (Carried to VER-20, batch39-ruling-a.md P2.) Person check: the means on real GPU hardware (the margin at 2.5 m is 11% on lavapipe).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-a.md` row 1; record `reviews/done-sweep/GEOM-21.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`. Carried to VER-20: see its Person-check lines.

### GEOM-28 Culling, batching, skinning and impostors within WebGPU's storage budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | REND-48 | done |

**Goal.** Filed by the RHI-35 audit (`plans/p4w-rhi35-audit.md`; ruling
`reviews/p4w-rhi35-plan-ruling.md` Q1 and Q2). Each pass keeps its own bindings within the 5
storage buffers per stage that REND-48 leaves. Over 8 at the audit: the visibility culls and
`vis_late_begin` (compute 17), `cull` and `cull_late` (14), `meshlet_cull` (13), the `batch_*`
passes and `geo.skin` (12), `vis_raster*` (11) and `impostors.pool*` (10). The visibility cull
may keep its 17 as a `Caps`-chosen fast path, but its ≤8 fallback must exist and be what the
profile run tests. It re-sizes itself from REND-48's recount when it starts, and is closed as met
by REND-48 if the recount shows nothing is left.
- REND-48's recount (`ci-logs/p4w/rend48-recount-counts.log`): only the culls are left, at compute
  13 (`cull.vis`, `cull_late.vis`, `vis_late_begin`), 10 (`cull`, `cull_late`) and 9
  (`meshlet_cull`). The batch passes, `geo.skin`, `vis_raster*` and the impostor pools are within
  8 now.

**Tests.** euc_geometry's GPU tests pass under `EUC_RHI_WEB_PROFILE=1`, the visibility-buffer
tests among them; its entries leave VER-42's allow-list.

**Spec.** [geometry.md](../../modules/rendering/geometry.md).

**Built.** REND-48's recount left three culls over 8; each now binds the scene's 3 storage
buffers and 5 of its own:
- The `InstanceCulling` table (`CullDataBuffer`) is an `Rgba32Uint` texture as wide as the
  device's `max_texture_dimension_2d` (`cull_table_shape`), read by both culls through
  `CULL_TABLE_WGSL` (`textureLoad` at the texture's own width, the floats by `bitcast`), not a
  storage buffer. That takes `meshlet_cull` from 9 to 8. A table past width by limit entries fails
  the frame in `prepare` with an error that says so, rather than dropping the cull data (C1 of
  `reviews/p4w-pr919-review.md`); `cull_data_past_the_first_row_of_the_table_is_read` narrows the
  table to 4 entries a row (`with_cull_table_width`) so the cull reads past row 0.
- The two-pass cull's occlusion-culled candidates live in the view's stats buffer after its 16
  stats words (`CANDIDATE_WORDS`), instead of the `geometry.late.candidates` graph buffer. Only a
  two-pass view's buffer has room for them, one word a scene slot; a shadow or one-pass view's is
  the 20 words alone (C2, checked by `shadow_views_cull_without_occlusion_and_skip_non_casters`). With the table, that takes `geometry.cull` and
  `cull_late` from 10 to 8. The stats reader still reads the first 16 words.
- The visibility-buffer variant binds 11 (`VIS_CULL_STORAGE_BUFFERS`, was 13) and stays the
  `Caps`-chosen fast path Q1 allows; under a page's 8 the cull takes the path without records,
  and `culled_visbuffer_matches_culled_deferred_on_the_shared_scene` checks that path's image
  against deferred (VER-42's D2).
- `only_the_visbuffer_variant_binds_past_webgpus_eight_storage_buffers` and
  `the_meshlet_cull_binds_within_webgpus_eight_storage_buffers` hold the culls' storage
  declarations to 8. `ci/web-storage-allow.ron` is empty, and xtask's `the_allow_list_is_empty`
  holds it so (C3).
- Evidence (`ci-logs/p4w/geom28-*.log`): euc_geometry's tests pass natively and under
  `EUC_RHI_WEB_PROFILE=1` without a lifted count; `xtask web-storage` finds no pipeline over 8.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-a.md` § GEOM-28; record `reviews/done-sweep/GEOM-28.md`. Its condition is met: with VER-46's regenerated `ci/web-storage-targets.ron` (approved by Ollie, cmsg_01LTfZgig7JEGHXLqUk7Vi14VwUJE3Y7E7oCd6sQfqfsEd), a strict `cargo run -p xtask -- web-storage --full` exits 0 at `204f1654` (the PR head's `engine/` tree is the same) (`ci-logs/sweep2/web-storage-full-ver46.log`). Filed GEOM-29 (S1).

### GEOM-29 Cull stats buffers are replaced create first

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | GEOM-28 | done |

**Goal.** Filed by the GEOM-28 done ruling (`reviews/done-sweep/batch36-ruling-a.md`, § GEOM-28; `reviews/p4w-pr919-review.md` S1). `view_buffers` (`culling.rs`) destroys the old stats buffer before it creates the new one, so if the create fails the stats map keeps the destroyed handle: the next build destroys it a second time, and `CullStatsReader` can hand out a dead handle. Create the new stats buffer, then swap the map entries, then destroy the old one (REND-48 C1's order), so a failed create leaves the old buffer live and no handle is destroyed twice.

**Done when.** A test with a device that fails the create keeps the view's old buffer readable; `cargo test -p euc_geometry` passes.

**Spec.** [geometry.md](../../modules/rendering/geometry.md), GEOM-28.

**Built.**
- `CullingFeature::view_buffers` now creates the new stats buffer before it touches the old one. It then swaps the map entry, and destroys the old buffer only if one was swapped out. That is REND-48 C1's order.
- When the create fails, the view's params and stats buffers stay live and stay in `CullStatsReader`'s map. No handle is destroyed twice.
- Test `culling::tests::a_failed_stats_create_keeps_the_views_old_buffer` (lib):
  - It asks for a room past the device's largest buffer, so the create fails.
  - The old buffer stays live, keeps its size and can still be read.
  - A real growth then destroys the old buffer once and leaves the new one readable.
- With the old order restored, the test fails at "the old buffer is kept".
- `cargo test -p euc_geometry --lib --test culling` passes on lavapipe with `EUC_REQUIRE_GPU=1`.
- `cargo test -p euc_geometry` (the whole crate) passes on lavapipe with `EUC_REQUIRE_GPU=1` at #991's tree (batch56-ruling B4).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/batch56-ruling.md` B4: MARK WITH FILING (GEOM-31, filed in the ruling as GEOM-30 and renumbered because TERR-34's scope ruling took GEOM-30: a new view's params buffer leaked when its stats create fails); the test and `cargo test -p euc_geometry` with `EUC_REQUIRE_GPU=1` on lavapipe at `abbbbfe24`'s tree (`ci-logs/sweep2/extra-b56-ruler.log`) and in `reviews/p4w-pr991-review.md`; built in #991 (`abbbbfe24`), merged tree = #991's head (`e1953222`). Every dependency is `done`.

### GEOM-31 A failed stats create does not leak a new view's params buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | XS | GEOM-29 | done |

**Goal.** Filed by `reviews/batch56-ruling.md` B4 (the #991 review's nit; the ruling's GEOM-30,
renumbered because `reviews/terr34-scope-ruling.md`'s GEOM-30 was filed first). For a view with no
buffers yet, `CullingFeature::view_buffers` creates its params buffer, then returns `None` when
the stats create fails, and the params buffer is never destroyed or kept. The renderer asks
again each frame, so a device that keeps refusing leaks a uniform buffer a frame, under the
memory pressure that made the create fail.

**Scope.** On a failed stats create for a new view, destroy the params buffer just created (or
keep it in `views` with room 0 so the next call reuses it); a view that had buffers keeps them
as GEOM-29 does. The same order for `batch_params_buffer` if it has the fault.

**Done when.** A test with a device that refuses the stats create for a new view, run over
several frames, leaves the device's live buffer count unchanged; GEOM-29's test passes
unchanged; `cargo test -p euc_geometry` passes with `EUC_REQUIRE_GPU=1`.

**Spec.** [geometry.md](../../modules/rendering/geometry.md); GEOM-29.

**Built.** `CullingFeature::view_buffers` notes whether it made the params buffer in this call; when the stats create then fails for that new view, it destroys that params buffer and returns `None`, so a device that keeps refusing leaks nothing frame after frame. A view that had buffers keeps them, as GEOM-29 does. `batch_params_buffer` makes one buffer and has no such fault. Test: `a_failed_stats_create_for_a_new_view_leaks_no_params_buffer` (four refused frames leave the device's live buffer count unchanged; fails without the change with 4 left); GEOM-29's `a_failed_stats_create_keeps_the_views_old_buffer` passes unchanged; both with `EUC_REQUIRE_GPU=1` on lavapipe.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep4-ruling.md` row 1: MARK; built in #1057 (`58b090058`), reviewed in `reviews/p4w-pr1057-review.md` (APPROVE WITH CONDITIONS; its conditions met: C1 by the segmented gate below, C2 by the browser net smoke there and `ci-logs/p4w/batchA-web-net-gateway-adeab88.log`, `refused_datagram_size=0`); `a_failed_stats_create_for_a_new_view_leaks_no_params_buffer` and GEOM-29's `a_failed_stats_create_keeps_the_views_old_buffer` pass with `EUC_REQUIRE_GPU=1` in the base's test step, which ran every `euc_geometry` test; on the green base ci at #1057's head `adeab886b`, segmented (`reviews/done-sweep/sweep4-ruling.md`, "The base"): `ci-logs/p4w/batchA-affected-adeab88.log` (`xtask ci --affected --base origin/main` with `EUC_REQUIRE_GPU=1`; a change outside the crates, so every crate tested; every step from lockfile through the build plan check passed, the test step with the Khronos validation layer on; Miri skipped as not installed, which `xtask miri` allows when the change touches none of its paths; it stopped at the provenance check, which needs the full history, in a shallow clone), then `ci-logs/p4w/batchA-tail-adeab88.log` (provenance check through wasm tests at the same HEAD, each step's own ok line; browser smoke and browser net smoke in Chrome, 37 wasm tests) and `ci-logs/p4w/batchA-deny-adeab88.log` (cargo deny: advisories, bans, licences and sources ok); main `58b090058`'s tree differs from `adeab886b`'s only by #1058's docs, whose readers the marking's gate ran. Every dependency is `done`.

### GEOM-30 The cull's per-view draw lists within the storage binding

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | TERR-34, GEOM-28 | done |

**Goal.** Filed by `reviews/terr34-scope-ruling.md` (C8): admitted means drawable. For every
capacity `GpuScene` admits on a device (REND-48's `data_limit`), every buffer the cull, the late
cull, the batcher, the shadow fade bins and the debug view bind per view fits
`max_storage_buffer_binding_size` and `max_buffer_size`. Today the draw arguments are bound whole,
`DRAW_BINS` (8) × `DRAW_ARGS_STRIDE` (20 B) a scene slot: at `forest_dense`'s 2,138,724 slots
that is 342,195,840 B against lavapipe's and WebGPU's 134,217,728 B. At 128 MiB the main view
stops at 838,860 slots, a shadow view with fade bins (10 bins) at 671,088 and the debug view
(16 bins) at 419,430; the visible lists (8 × 4 B) at 4,194,304. Since TERR-34 the cull's
`prepare` refuses such a frame by name (`check_draw_lists`).

**Scope.** The mechanism is this WP's to choose and state in Built. The architect's preference:
draw-argument storage that scales with draws rather than instances (bins × batch keys; the
batcher already emits one draw per geometry and LOD), and visible lists as one capacity-long list
partitioned by bin rather than eight capacity-long ones. Binding per-bin ranges is acceptable
where it is simpler. Keep geometry's module rule 1 (a CPU twin and a property test for every GPU
culling path), stay within GEOM-28's 8 storage buffers per stage under the web profile, and add
no per-instance CPU work per frame. TERR-34's `check_draw_lists` stays as a backstop that no
admitted scene reaches.

**Tests.**
- A property test that, at the largest capacity the scene admits under a 128 MiB limit, computes
  every per-view binding and checks that it fits.
- `check_draw_lists` is unreachable for any admitted scene.
- The `forest_dense` gate's refusal branch is deleted and the gate draws on lavapipe in ci
  (`visible > 0`, `draws <= 15`, an empty validation log).
- The gate also passes under `EUC_RHI_WEB_PROFILE=1`, or the Built paragraph says why that run
  is not possible.

**Done when.** The tests above pass; `cargo run -p xtask -- ci` prints `drawn` at the
"foliage forest_dense gate" step; the geometry spec's Implementation status and `progress.md`
say the per-view lists are bounded. TERR-18 can then be marked.

**Spec.** [geometry.md](../../modules/rendering/geometry.md); TERR-34, TERR-18,
`reviews/terr34-scope-ruling.md`.

**Built.** The architect's mechanism, sized as L rather than M. The per-view lists now scale with
draws, not slots times bins (`DrawListLayout`, `instancing.rs`):
- Draw arguments: `bins × stride` draws, `stride` = min(batch keys, capacity), the batch keys being
  four LODs a geometry slot. A bin draws at most one draw a key and one an instance. Unbatched lists
  (`CullingFeature::without_batching`, for tests and tools) keep `stride` = capacity.
- Visible list: one list of the scene's capacity, partitioned by bin, then the cull's scratch (two
  words a slot: the entry's word and its bin), 12 B a slot in all. The cull appends each kept
  instance to the scratch, counted in stats word 14 (15 for the late pass), instead of writing a
  draw into its bin; `batch_count` counts entries by `(bin, key)`; `batch_scan` stays per bin;
  `batch_scatter` places each entry after the entries of every bin before its own (the global
  scan) with the key's fourth table word as its cursor; `batch_draws` writes each bin's draws at
  `bin * stride`, `first_instance` pointing into the one list. No per-instance CPU work, and no
  new storage binding: the cull binds the scene's 3 and its own 5, the batcher its own 5.
- Readers: the stride is published in `DRAW_ARGS`'s size, the bins in `DRAW_COUNTS`'s
  (`euc_renderer::draw_stride`). `SceneDraw` (deferred.rs) and the debug view (debug.rs) draw bin
  `b` at `b * stride` with `stride` as the most draws; `DirectDrawFeature`'s lists give
  `stride` = capacity as before. A frozen view's key includes the stride.
- Bound: every per-slot list is at most 12 B a slot, under the scene's own 32 B record in one
  binding (REND-48), so any capacity the scene admits fits. The per-key lists are what bounds
  them: at 128 MiB, every view kind fits up to `MAX_BOUNDED_GEOMETRIES` (104,857) geometry slots,
  the debug view's 16 bins × 4 LODs × 20 B a draw. Past that, `check_draw_lists`, which now
  checks every list `DrawListLayout::bindings` names (arguments, counts, visible list, batch
  table), refuses the frame by name; no capacity reaches it.

Tests, with `EUC_REQUIRE_GPU=1` on lavapipe:
- `every_per_view_binding_fits_whatever_capacity_the_scene_admits` (lib): at 4,194,303 slots, the
  largest a 128 MiB binding admits at 32 B a slot, and 500 seeded random capacities and geometry
  counts up to the bound, for 8, 10 and 16 bins. Every binding, the stats with candidates included,
  fits and `check_draw_lists` passes. Past the bound it is refused by name.
- `the_cpu_twin_partitions_one_visible_list_by_bin` (lib, 300 seeded cases): the twin
  `draw_lists` agrees with `batch_draws` per bin, keeps each bin's draws within its stride and
  sorted, and puts every entry in exactly one run of its own key, bins in order.
- `the_gpu_lists_are_the_cpu_twins` (`tests/instancing.rs`): a frozen view's GPU lists, read back
  through `CullingFeature::frozen_lists`, equal the twin's for a forest without occlusion plus a
  mirrored row in bin 2 (arguments and counts exactly, each run as a set).
- `draw_lists_past_the_binding_are_refused_by_name` and `draw_lists_past_the_binding_fail_the_frame`
  now name the visible list under a test's bound.
- Every `euc_geometry` test passes.

The `forest_dense` gate's refusal branch is deleted. On lavapipe, in release, it prints `drawn: cull
CullStats { tested: 2138724, frustum_culled: 1702341, visible: 1818, distance_culled: 432074,
draws: 9, impostors: 2491, .. }` with an empty validation log. It prints the same under
`EUC_RHI_WEB_PROFILE=1` (WebGPU's default limits). Logs: `ci-logs/p4w/geom30-gate.log`,
`ci-logs/p4w/geom30-gate-web.log`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-14): `reviews/done-sweep/sweep7-ruling.md` row 3: MARK WITH CARRY (VER-20: the cost of the one visible list's append in TERR-18's `bench_forest_dense` on reference hardware; VER-23: the no-indirect-count path in desktop Chrome on a real GPU, with VER-49's line); built in #1067 (`dbdad1f4e`, the squash of PR head `45e05a4f4`, whose tree equals the squash's), reviewed in `reviews/p4w-pr1067-review.md` (APPROVE WITH CONDITIONS; C1 to C4 met on main: C1 by main's full ci and the stamped web-profile gate at `24e4f821f`, `ci-logs/p4w/geom30-gate-web-24e4f821f.log`, `drawn` with visible 1,818 and draws 9; C2 by `xtask web-3d` at `cd763332f` matching `goldens/web/web_3d.png`, `ci-logs/p4w/geom30-web3d-cd763332f.log`; C3 the step comment in `ci/pre-merge.ron` as approved; C4 the terrain and geometry specs and `progress.md`); F2 filed as GEOM-32. Done when: main `d446d36a0`'s full ci (`ci-logs/dm/main-d446d36a-full-ci.log`) prints `drawn` at the "foliage forest_dense gate" step (2,138,724 instances, visible 1,818, draws 9, impostors 2,491) and passes every `euc_geometry` test, the named ones included; the geometry spec and `progress.md` say the per-view lists are bounded. The review's N2, N4 and N5 are not taken (`sweep7-ruling.md` O3).

### GEOM-32 The instance cull's and batcher's dispatches past 65,535 workgroups

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | GEOM-30 | todo |

**Goal.** Filed by `reviews/p4w-pr1067-review.md` F2 (a defect older than GEOM-30). Natively,
`device_limits` takes the adapter's better values. On a GPU whose storage binding is over 128 MiB,
the scene can therefore admit more than 4,194,240 instances (`r.max_instances` defaults to 16M). The
instance cull, the late cull and the batcher's entry passes then dispatch
`instance_count.div_ceil(64)` workgroups in one dimension. That is past 65,535, WebGPU's default
`maxComputeWorkgroupsPerDimension` and the usual native value, so a scene that is admitted would not
be drawable on that hardware.

**Scope.** Dispatch these passes in two dimensions, as `meshlet_dispatch` does, and fold the
workgroup id back into a slot in the shaders. Add a test hook that lowers the per-dimension limit,
as `CullingFeature::with_meshlet_limits` does for meshlets.

**Done when.** A test with the limit lowered draws the same lists as with the default (the
GEOM-30 twin), with an empty validation log. `cargo test -p euc_geometry` passes with
`EUC_REQUIRE_GPU=1`.

**Spec.** [geometry.md](../../modules/rendering/geometry.md); GEOM-17, GEOM-30.

### GEOM-33 The sea does not cull what lies under it

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | GEOM-03, GEOM-23, ENV-07, ENV-38 | review |

**Goal.** Nothing under a sea or a lake disappears because of the water over it: meshes, impostors and meshlets, with
`geo.two_pass_occlusion` on or off, under `deferred` and `visbuffer`, natively and in a browser. A frame with no water is the same bits.

**Read first.** `reviews/p5/geom33-ruling.md`; `euc_geometry/src/culling.rs` (the header, `HzbBuild`, the end of `build`);
`euc_renderer/src/graph.rs` (`InsertionPoint`, `compile_parts`); `euc_env_render/src/ocean_gpu.rs` (`build`) and ENV-38's pass;
GEOM-24 and GEOM-25 for the switch and the band.

**Change.** `euc_renderer/src/graph.rs`: the variant, `ALL`, `name` and unit tests. `euc_geometry/src/culling.rs`: the point of
`geometry.hzb`, the header and `HZB`'s comment. New `euc_env_render/tests/under_water.rs`. `euc_env_render/Cargo.toml` and `Cargo.lock`:
dev-dependencies on `euc_geometry_build` and `euc_geometry_format`, to bake an impostor. `tests/ocean.rs`: one comment, which says the
bed stays culled with the setting off. Docs as below. No source file of `euc_env_render` changes.

**API.** `InsertionPoint::PostGeometry`, named `post_geometry`, between `MaterialResolve` and `Lighting`. "The opaque scene's
G-buffer is whole, late draws and materials included, and no water is drawn over it. Passes here only read the G-buffer."

**Steps.** 1. The variant. 2. The tests, run before step 3 and seen to fail. 3. `hzb_build.add(graph, "geometry.hzb",
InsertionPoint::PostGeometry)`. 4. Docs.

**Tests.** In `graph.rs`: `insertion_points_are_in_frame_order` also asserts the new point's neighbours and name.
`post_geometry_reads_the_depth_before_water`: one writer of a depth at `MaterialResolve`, one reader at `PostGeometry` and one modifier
at `Lighting`, declared in all 6 orders, compile with validation on and run in that order, and the reader holds the first writer's version.

In `under_water.rs`, a view of 256 by 256 pixels and 1 radian looks straight down from 6 m above a calm surface at 0. All objects are
centred at 6 m down, wholly inside the view and clear of each other: a 1 m box at (3, -3); a 1 m slab with a baked impostor at (1.5, 3) that
switches at 2 m, so it is past the 8 m band; another at (4, 3) that switches at 9 m, so it is about 4 m into the band; a 1 m
meshlet sphere at (-3, 3); and a group of 256 impostors, 16 by 16 at 0.3 m, each 0.2 m wide, centred on (-3, -3).
The *dry* run is a fresh renderer with the same scene, settings and frames, and no water.
- `what_lies_under_water_is_drawn`: a sea and a 40 m square lake, each with the setting on and off, under both pipelines, 8 frames a run.
  In every frame `CullStats`, `ImpostorCullStats` and, where the meshlet cull runs, `MeshletStats` equal the dry run's, and
  `gbuffer.albedo` and `gbuffer.ids` are the dry run's bytes. Natively, in every frame: 4 tested, 3 visible, 2 handed to impostors, 0
  occlusion culled, 0 late; and 256 placements tested, 256 drawn, 0 occlusion culled. The dry frame covers at least 1,000 pixels of the
  group (about 3,900 by hand). Where a device cannot switch instances or run `visbuffer`, only equality with the dry run is asked.
  Before step 3 it must fail from frame 2, with 256 placements occlusion culled; record that run.
- `an_eye_that_moves_agrees_with_the_dry_scene`: the same equality over 8 frames, once moving 0.1 m a frame sideways and once sinking
  0.5 m a frame from 2 m above the surface to 1.5 m below it.
- `an_orthographic_lake_hides_nothing`: the same equality in an orthographic view 13 m high. The sea does not draw there.
- `the_seabed_still_hides`: a slab 4 by 0.5 by 4 m at 3 m down over a 0.5 m box at 6 m down, setting on and off. Frame 1 draws both. Frames
  2 to 8 draw 1, occlusion cull 1 and have 0 late.
- `the_pyramid_is_built_before_the_water`: with the environment added before culling and after it, the passes that ran have
  `renderer.gbuffer_late`, `geometry.hzb`, `env.ocean_copy` and `env.ocean` in that order, setting on; without the first, setting off.

No water, same bits: every existing test and golden of `euc_renderer`, `euc_geometry`, `euc_materials`, `euc_terrain_render`,
`euc_env_render` and `euc_client` passes unedited. Once, by hand, the shared scene's G-buffer and `scene.hdr` over 4 frames, both pipelines,
setting on and off, are byte-equal between the parent commit and this one. Say so in **Built**.

**Goldens.** None new, none re-blessed. **Settings.** None.

**Docs.** `geometry.md`: Culling, `PostOpaque` becomes `PostGeometry`, and why. `renderer.md`: both lists of insertion points.
`environment.md`, Limits, `docs/guide/water.md`, "What to avoid", and ENV-07's open bullet: the culling limit goes. `progress.md`.

**Done when.** The tests above pass with `EUC_REQUIRE_GPU=1`, and `under_water` again with `EUC_RHI_WEB_PROFILE=1`, with an empty validation
log; the client checks for wasm32; `check-deps`, `check-plan` and `xtask ci` pass. `web-storage --update` adds no pair for this WP. Status `review`.

**Review.** Person checks: the insertion point, met in advance by the ruling; culling conservativeness, by the sign-off pass; a real GPU
(VER-23); the time of drawing a deep bed (VER-20).

**Must not.** Reorder features or add a `UseKind`; add a copy, pipeline, binding, setting, layer edge or crate; turn occlusion off
under water; move `geometry.hzb_early`; rename or weaken `the_bed_is_not_culled_by_the_sea_over_it`, which the web storage targets name; write
the G-buffer at `PostGeometry`.

**Spec.** [geometry.md](../../modules/rendering/geometry.md) (Culling); [renderer.md](../../modules/rendering/renderer.md) (Render feature API).

**Built.** `InsertionPoint::PostGeometry`, and `geometry.hzb` at it. No copy, pipeline, binding, setting or
feature order changed, and no source file of `euc_env_render`.

The tests came first. Run on the old point, `what_lies_under_water_is_drawn` failed from frame 2 in all
eight runs (a sea and a lake, both pipelines, the setting on and off): 256 of 256 placements, both switched
slabs and all 6 facing meshlets were occlusion culled, and with the setting off the other two instances too.
The moving, orthographic and pass order tests failed as well; `the_seabed_still_hides` passed before and
after. The sea draws under `visbuffer` with no fault of its own.

Now every frame under water has the dry run's counts, albedo and ids, in all of them. The counts are the
ruling's: 4 tested, 3 visible, 2 handed to impostors, 0 occlusion culled, 0 late; 256 placements tested and
256 drawn. The group covers 5,339 pixels, not the 3,900 worked out by hand, which left out the sides of the
cubes that a perspective view shows (at least 1,000 asked). `under_water` passes natively and with
`EUC_RHI_WEB_PROFILE=1`, where only the comparison with the dry run is asked, with an empty validation log.
The late G-buffer pass `renderer.gbuffer_late` exists under `deferred` alone, so the pass order test runs there.

No water, same bits: every test and golden of `euc_renderer` (343), `euc_geometry` (101), `euc_materials` (213),
`euc_terrain_render` (96), `euc_env_render` (226) and `euc_client` (109) passes with `EUC_REQUIRE_GPU=1`,
none edited but for the assertions this WP adds.
By hand, the shared scene with culling, lighting and the environment gave byte-equal albedo, normal, motion,
ids, depth and `scene.hdr` over 4 frames on the parent commit and on this one, under both pipelines with the
setting on and off (96 targets).

Still open:
- Person check: (Delegated, Decision Maker, 2026-12-23: met in advance, reviews/p5/geom33-ruling.md.) The insertion point.
- Person check: (Delegated, Decision Maker, 2026-12-23: met, reviews/p5/env08-signoffs.md 9.) Culling conservativeness.
- Person check: (Delegated, Decision Maker, 2026-12-23: carried to VER-23 and VER-20.) A real GPU, and the time of drawing a deep bed.
- The full `xtask ci` and `web-storage --update` have not run for this WP alone; they run once for the batch.

## Module rules for implementers

1. Every GPU culling path has a CPU twin and a property test against it.
2. Cook output is deterministic.
3. Culling never drops a visible object (the disocclusion test guards it).

### GEOM-14 Cluster cook step, fallback mesh and the rendered quality gate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GEOM-06, APIPE-09 | done |

**Goal.** A cooked mesh becomes a cooked `ClusterMesh` and a fallback mesh through a cached cook
step, with the groups of each level simplified on the cook's workers and the same bytes for any
worker count; each mesh gets a row of the cook report; and a cut the runtime rule picks is
drawn against the full mesh at three distances and judged by FLIP, the gate the spec's task
slicing step 5 asks for. The throughput budget is measured.

**Read first.** Module spec: What to build items 1 to 3 and 7, "Cook time: building the cluster
DAG" (Throughput), "Data formats and schemas" (fallback mesh, cook report), Testing (Quality,
Determinism), Performance budgets (cook throughput). GEOM-06 above;
`euc_geometry_build/src/lib.rs`; `euc_geometry_format`; the impostor step
(`euc_asset_pipeline/src/impostor_cook.rs`), whose shape this step follows; `euc_ddc/src/step.rs`
(`CookStep`, `CookCtx::par_map`, `Determinism`, `StepRunner::double_cook`); WPART-19 in
`docs/game-engine/build/world/world-partition.md` for a per-host step keyed by content hash.

**Change.** `euc_geometry_build`: `src/lib.rs` (`GroupMap`, `Serial`, `GroupOutput`,
`build_cluster_mesh_with`), `src/fallback.rs` (new), `tests/bench.rs` (new),
`Cargo.toml` (dev-dependency `euc_verify_harness`). `euc_geometry_format`: `src/fallback.rs` (new:
`FallbackMesh`, `MFBK` v1). `euc_asset_pipeline`: `src/cluster_cook.rs` (new), `src/lib.rs`,
`tests/cluster_cook.rs` (new), `Cargo.toml` (the test under `mesh`). `euc_geometry`:
`tests/cluster_quality.rs` (new), `Cargo.toml` (dev-dependencies `euc_geometry_build`,
`euc_verify`). `geometry.settings.ron`: `geo.build.fallback_triangle_budget` live. The module
spec's budget row for cook throughput names `bench_cluster_cook`.

**API.**

```rust
// euc_geometry_build
pub trait GroupMap {
    /// f(0)..f(count - 1), in that order, on any threads.
    fn map(&self, count: usize, f: &(dyn Fn(usize) -> GroupOutput + Sync)) -> Vec<GroupOutput>;
}
pub struct Serial;
pub fn build_cluster_mesh_with(mesh: &SourceMesh, settings: &ClusterBuildSettings,
    map: &dyn GroupMap) -> Result<(ClusterMesh, BuildStats), GeometryBuildError>;
pub fn build_fallback(clusters: &ClusterMesh, budget: u32)
    -> Result<(FallbackMesh, FallbackStats), GeometryBuildError>;

// euc_geometry_format::fallback
pub struct FallbackMesh { positions, normals, uv0, indices, sections: Vec<(u32, u32)> }
impl FallbackMesh { fn encode(&self) -> Vec<u8>; fn decode(&[u8]) -> Result<Self, FormatError>; }

// euc_asset_pipeline::cluster_cook
pub const CLUSTER_STEP_NAME: &str = "euc.geometry.clusters";
pub fn cluster_mesh_asset_id(mesh: AssetId) -> AssetId;  // derive(mesh, "clusters")
pub fn fallback_mesh_asset_id(mesh: AssetId) -> AssetId; // derive(mesh, "fallback")
pub trait ClusterAssets: Sync { fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String>; }
pub struct ClusterSource { pub mesh: AssetId, pub mesh_hash: ContentHash }
pub struct ClusterCookSettings { pub build: ClusterBuildSettings, pub fallback_triangle_budget: u32 }
pub struct ClusterCooker<'a> { pub runner: &'a StepRunner, pub assets: &'a dyn ClusterAssets,
    pub settings: ClusterCookSettings }
impl ClusterCooker<'_> {
    pub fn cook(&self, source: &ClusterSource) -> Result<CookedClusterMesh, ClusterCookError>;
    pub fn double_cook(&self, source: &ClusterSource) -> Result<bool, ClusterCookError>;
}
impl CookedClusterMesh { pub fn report(&self, mesh: AssetId) -> ClusterCookReport; }
```

**Steps.**
1. The builder's level loop hands its groups to a `GroupMap`: each group's simplification and
   re-split is independent, and the results are applied in group order (errors, bounds,
   stuck groups, emitted clusters), so the bytes are the same for any map that keeps order.
   `build_cluster_mesh` is `build_cluster_mesh_with(.., &Serial)`.
2. One step per mesh, `euc.geometry.clusters`, with one input, its recipe: the build settings,
   the fallback budget, the mesh's id and the hash of its cooked bytes. The step reads the
   bytes through `ClusterAssets` and refuses bytes that do not hash to the recipe, so a hit
   reads no mesh. Its version is `CLUSTER_BUILDER_VERSION << 16 | CLUSTER_STEP_VERSION`.
3. The step maps the groups through `CookCtx::par_map`. It is `Determinism::PerHost`, as
   WPART-19's HLOD proxies: meshoptimizer's simplifier is third-party floating-point code.
4. The fallback starts from the coarsest whole cut. Over budget, each section is simplified
   to its share with its border locked, then without regard to topology, then cut short as a
   last resort (each counted in `FallbackStats` and warned of); used vertices are packed in
   first-use order. It is its own sub-asset, `MFBK`.
5. The output packs the build's counters, the fallback's, the smallest error above level 0,
   the `MCLM` bytes and the `MFBK` bytes; both are decoded on every read.
6. `CookedClusterMesh::report` is the spec's per-mesh row: source triangles, levels,
   clusters, roots, stuck groups, bytes and bytes per source triangle, smallest and largest
   error, fallback triangles, warnings, whether it was a hit. Build time is not in it: a cook
   step reads no clock.
7. The quality gate renders a 153,600-triangle generated rock through the renderer, the full
   mesh and the cut `Cut::View` picks at one pixel of error, from 2.5, 6 and 15 m, and compares
   them with `euc_verify`'s FLIP.

**Tests.** `euc_asset_pipeline/tests/cluster_cook.rs`: `a_second_cook_reads_the_cache_and_no_mesh`
(also from a reopened cache; the bytes are the builder's on the cooked mesh; the report row),
`the_bytes_are_the_same_for_any_worker_count` (1, 2, 3 and 8),
`the_step_double_cooks_to_the_same_bytes` (and the cook's own 100% sample),
`the_fallback_holds_its_budget_and_its_sections` (100 to 100,000 triangles, two sections),
`a_changed_mesh_or_setting_misses_the_cache`, `bytes_that_do_not_match_the_recipe_are_refused`,
`a_shared_cache_serves_only_the_same_kind_of_host`, `the_budget_comes_from_the_project`.
`euc_geometry_build/tests/bench.rs`: `threads_build_the_same_bytes_as_one`, `bench_cluster_cook`.
`euc_geometry_format`: the fallback round trip and malformed input.
`euc_geometry/tests/cluster_quality.rs`:
`a_one_pixel_cut_looks_like_the_full_mesh_at_three_distances`.

**Settings.** `geo.build.fallback_triangle_budget` becomes live, read from the project's
`config/geometry.ron` and clamped to its declared range.

**Done when.** `cargo test -p euc_geometry_build -p euc_geometry_format -p euc_asset_pipeline
-p euc_geometry`, `cargo run -p xtask -- check-settings` and `cargo run -p xtask -- ci` pass.

**Review.** The output is a function of the key: no read outside the recipe but the hashed
mesh bytes; no clock, unseeded RNG or default-hasher container in the step or the builder. The
worker count never changes a byte. The fallback never exceeds its budget but by the one
triangle a section keeps.

**Built (review).** As above. Measured in this container (four cores, lavapipe):
- **Quality gate.** On the 153,600-triangle rock the one-pixel cut's FLIP mean is 0.0041 at
  6 m (2,388 triangles) and 0.0008 at 15 m (596): within the spec's 0.01. At 2.5 m, where the
  rock fills the view, it is **0.0169** (10,179 triangles), over the bound; a half-pixel cut
  there is still 0.0133 (18,855 triangles), so it is not a threshold to tune. The test holds
  2.5 m below 0.02 so it cannot grow unseen, and this is recorded as a difference for a person,
  not tuned away. Likely contributors: smooth normals interpolated across simplified triangles
  (the cut keeps the source vertices' normals), and FLIP's mean counting every pixel of a view
  the mesh fills.
- **Throughput.** A million-triangle rock builds at 0.54 M source triangles a second on four
  cores in release (about 1.85 s), against the budget's 1 M a second on a 16-core node (hard
  limit 0.5 M). `bench_cluster_cook` records only on 16 cores or more; the budget-sync cannot
  read the row's target ("per 16-core node"), so the row stays "cook farm metrics" and no
  baseline enforces it.
- The worker count changes no byte (1, 2, 3 and 8 workers; 2, 3 and 7 threads in the builder's
  own test); the double cook agrees.

Choices made here, for a person to confirm:
- **Per-host determinism**, as WPART-19: meshoptimizer's simplifier and meshlet builder are
  third-party floating-point code.
- **Keyed by the mesh's content hash**, as the impostor step and WPART-19: the step reads the
  bytes and refuses ones that do not match, so a hit reads no mesh.
- **The fallback is its own sub-asset (`MFBK`)**, not a section of `MCLM`: `MCLM` stays at
  version 1 and lighting and physics read a plain mesh without the cluster format.
- **The fallback starts from the coarsest whole cut**, which is crack-free, and only then
  simplifies per section with borders locked; a section keeps at least one triangle, so a mesh
  of more sections than the budget can go over it by that many.
- **No build time in the report row**: a cook step reads no clock. The cook farm's own timing
  is where build time belongs.
- **No warning at 12 bytes a source triangle**: `MCLM` v1 is uncompressed (positions and
  attributes as `f32`, 96 bytes a cluster), so every mesh would warn until page packing and
  vertex compression land. The report carries the number.

Provisional on: APIPE-09 (review).

Still open:
- Person check (delegated, Decision Maker, 2026-11-22): the quality gate at 2.5 m (FLIP mean 0.0169 against the spec's 0.01 when the
  mesh fills the view): the bound stands at all three distances; the test's 0.02 hold under 3 m is a
  ratchet, not acceptance; GEOM-21 owns closing the gap (`reviews/done-sweep/batch23-ruling-b.md` B3).
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-22): run `bench_cluster_cook` on a 16-core node and compare with the cook throughput row (1 M source triangles a second, hard limit 0.5 M); four cores here gave 0.54 M.
- Person check (delegated, Decision Maker, 2026-11-22): per-host keys for cluster meshes: confirmed (meshoptimizer is third-party floating-point
  code; `a_shared_cache_serves_only_the_same_kind_of_host`, `reviews/done-sweep/batch23-ruling-b.md` B3).
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-22): the FLIP numbers are lavapipe's; check them on a real GPU.
- Not built: a command that cooks cluster meshes for a project (nothing draws them yet), the
  BVH, page packing and compressed vertices (GEOM-07), validation rules in the asset database.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-b.md` B3 (sample, passed), with GEOM-21 filed, two Person checks made (delegated) and two carried to VER-20; record `reviews/done-sweep/GEOM-14.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### GEOM-15 Instancing at volume

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GEOM-13 | done |

**Goal.** Foliage and props at volume draw as instanced draws: however many instances the
cull keeps, each bin gets one indirect draw per mesh and LOD, built on the GPU with no CPU
step an instance. Instances get their own LOD bias and draw distance range, and one mesh at
many transforms spawns as a batch. Split from GEOM-05. Per-cell instance ranges, which make
the cull's cost follow the visible cells rather than every instance, stay GEOM-09's.

**Read first.** Module spec: "Instancing at 50M placed objects", What to build items 10 and
11, the `InstanceCullData` sketch in the Public API, task slicing step 10, Performance budgets.
`euc_geometry/src/culling.rs` (the cull, its draw lists and bins, the late pass, frozen views,
`VIS_CULL_STORAGE_BUFFERS`); the renderer's draw-list contract in `euc_renderer/src/deferred.rs`
(`DRAW_ARGS`, `DRAW_COUNTS`, `DRAW_VISIBLE`: entry `first_instance + i` of the visible list is
`slot | lod << 28`) and `DirectDrawFeature`, which already writes one instanced draw per mesh;
`GpuScene::spawn`, `slot`, `draw_revision`; GEOM-13 above for the rule that per-frame CPU work
does not walk the instances.

**Change.** `euc_geometry`: `src/instancing.rs` (new: the batcher, `InstanceCullData`,
`InstanceCulling`, `InstanceBatch`, `batch_draws`), `src/culling.rs` (the per-slot cull data
binding, the distance test and LOD bias, the batcher after both cull passes, two `CullStats`
counters), `src/lib.rs`, `tests/instancing.rs` (new), `tests/bench.rs` (`bench_forest`). The
module spec's budget table gains the forest row, and `verify/baselines/reference/euc_geometry.json`
its baseline.

**API.**

```rust
// euc_geometry::instancing
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InstanceCullData {
    pub lod_bias: f32,     // the error threshold times 2^lod_bias
    pub min_distance: f32, // not drawn nearer than this (bounds' centre, main views)
    pub max_distance: f32, // not drawn from this distance on; 0 is no limit
}
impl InstanceCullData {
    pub const NONE: Self;
    pub fn new(lod_bias: f32, max_distance: f32) -> Self;
    pub fn in_range(&self, distance: f32) -> bool;        // CPU twin of the distance test
    pub fn threshold_px(&self, threshold_px: f32) -> f32; // for select_lod
}
#[derive(Clone, Default)]
pub struct InstanceCulling(/* shared table */);
impl InstanceCulling {
    pub fn set(&self, instance: InstanceId, data: InstanceCullData) -> Result<(), String>;
    pub fn set_many(&self, instances: &[InstanceId], data: InstanceCullData) -> Result<(), String>;
    pub fn remove(&self, instances: &[InstanceId]);
    pub fn get(&self, instance: InstanceId) -> Option<InstanceCullData>;
}
pub struct BatchTransform { pub position: WorldPos, pub rotation: Quat, pub scale: Vec3 }
pub struct InstanceBatch { pub geometry: GeometryId, pub instances: Vec<InstanceId> }
impl InstanceBatch {
    pub fn spawn(scene: &mut GpuScene, geometry: GeometryId, material: MaterialId, flags: u32,
        transforms: &[BatchTransform], culling: Option<(&InstanceCulling, InstanceCullData)>)
        -> Result<Self, BatchError>; // all or nothing
    pub fn despawn(self, scene: &mut GpuScene, culling: Option<&InstanceCulling>);
}
pub fn batch_draws(kept: &[(GeometryId, u32)]) -> Vec<(GeometryId, u32, u32)>; // CPU twin

// euc_geometry::culling
impl CullingFeature {
    pub fn with_instance_culling(self, table: InstanceCulling) -> Self;
    pub fn without_batching(self) -> Self; // for tests and tools
}
pub struct CullStats { /* ... */ pub distance_culled: u32, pub draws: u32 }
```

**Steps.**
1. The cull keeps writing one entry per kept instance into its bin, as before. After it, in
   the same graph pass, the batcher regroups each bin's entries: `batch_count` counts each
   entry against its `(bin, geometry, LOD)` key and keeps its place in the key's run;
   `batch_scan` (one 64-thread workgroup a bin) turns the counts into each key's first entry
   and draw index, keys in order; `batch_scatter` writes each entry's word into its run of
   the visible list; `batch_draws` writes one draw per key with entries and sets the bin's
   count to its draws. Each step is its own compute pass. The scratch lives in the entries'
   own draw arguments, which `batch_scatter` clears, so a bin's unused entries are empty
   draws again for adapters that draw `max` entries without a count buffer.
2. The same run follows the late pass on the late lists, and covers the debug view's
   occlusion-culled bins (8 to 15) and shadow views. A frozen view captures the batched lists
   and replays them without batching again.
3. Entry threads are dispatched per instance, not per bin and capacity: each instance is in at
   most one bin of a set of lists, so a thread finds its bin by walking the eight (or
   sixteen) counts.
4. `InstanceCulling` is a table keyed by `InstanceId`. The feature writes it into a per-slot
   buffer (16 bytes a slot) only when the scene's draw revision, its capacity or the table
   changes; entries of despawned instances are dropped then. The cull reads it at binding 7:
   past the frustum test, a main perspective view drops an instance outside its distance range
   (counted in `distance_culled`), and every view scales the LOD threshold by `2^lod_bias`.
5. `InstanceBatch::spawn` spawns through `GpuScene::spawn` and undoes what it spawned on the
   first refusal, so a batch is in the scene whole or not at all.
6. Without the record-writing cull the plain cull now binds 15 storage buffers per stage, and
   the `visbuffer` variant 18 (`VIS_CULL_STORAGE_BUFFERS`).

**Tests.** `tests/instancing.rs`: `a_forest_draws_once_per_mesh_and_lod` (1,600 trees of three
species and three LODs; with occlusion off the GPU keeps exactly the trees the CPU frustum test
keeps, and its draws equal `batch_draws` over the LODs `select_lod` picks for them),
`batched_and_unbatched_forests_draw_the_same_image` (lit image and instance ids, byte for
byte, and the same counts), `disoccluded_instances_are_batched_in_the_late_lists` (three
cubes behind a wall come out as one late draw), `instances_outside_their_distance_range_are_not_drawn`
(counts against `in_range`), `a_lod_bias_picks_coarser_lods_sooner` (LODs against
`select_lod` with `threshold_px`), `cull_data_is_written_only_when_the_slots_or_the_table_change`
(the `instance_cull.writes` counter), `a_batch_spawns_whole_or_not_at_all`. `tests/bench.rs`:
`the_forest_batches_headless` (40,000 trees on any adapter) and `bench_forest` (a million
trees; GPU timestamps of `geometry.cull` and `geometry.cull_late`, on hardware only). Every
existing culling, debug, meshlet and visibility-buffer test now runs with batching on.

**Settings.** None. Batching is always on; `without_batching` is for tests and tools.

**Done when.** `cargo test -p euc_geometry`, `cargo run -p xtask -- budgets-sync`,
`cargo run -p xtask -- check-deps` and `cargo run -p xtask -- ci` pass.

**Review.** No instance is drawn twice or dropped by batching (the image test, and the counts
against the unbatched cull). The draw list contract is unchanged for every reader. No CPU work
per instance per frame. The distance test cannot drop shadow casters from a shadow view's
lists.

**Built (review).** As above. On lavapipe, `the_forest_batches_headless` culls 40,000 trees of
three species: 29,754 are drawn in 9 indirect draws where the cull used to write 29,754.
Batched and unbatched forests draw the same image and instance ids byte for byte. Every
existing culling, debug, meshlet and visibility-buffer test passes with batching on.
Choices made here, for a person to confirm:
- **Batching after the cull rather than in it.** The cull still writes one entry per instance;
  four passes regroup the lists. That leaves the cull, the late pass, the debug lists and
  frozen views as they were, and one batcher serves all of them. A cull that wrote straight into
  per-key runs would save a pass and the scratch, at the cost of a second copy of each list
  writer.
- **Keys are every geometry slot times four LODs**, scanned by one 64-thread workgroup a bin, so
  the scan's cost grows with the mesh pool, not the instances (a table of 16 bytes a key and
  bin). A pool of tens of thousands of geometries wants a sparse key list; nothing here needs
  one yet.
- **Draws come out sorted by geometry and LOD**, which also makes their order deterministic;
  the order of instances inside a draw is still the order the atomics gave.
- **The LOD bias scales the error threshold by `2^bias`** rather than adding whole LODs, so it
  works with any number of LODs and with the cluster selection rule later.
- **Distance is measured from the bounds' centre, in main perspective views only.** A mesh with
  `max_distance` D and an impostor or HLOD with `min_distance` D hand over without a gap or an
  overlap (not yet for meshlet geometries under the visibility buffer: GEOM-19). Shadow views keep casters a main view has dropped, so a far tree still shadows.
- **The `visbuffer` cull now binds 18 storage buffers** (the per-slot cull data), the plain cull
  15, so adapters with 16 still cull.
- **`InstanceBatch` spawns through `GpuScene::spawn`**, one call an instance, once. The renderer's
  scene has no bulk spawn, and adding one is the renderer's to do; after the spawn a batch costs
  nothing per instance per frame.

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-21): run bench_forest on reference hardware and confirm the new budget row (instance cull and batching over a million trees: target 0.2 ms, hard limit 0.35 ms) and its baseline in verify/baselines/reference/euc_geometry.json; lavapipe records nothing.
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-21): the four batch passes on a real GPU with and without multi_draw_indirect_count. By reading, the path without it is sound: the RHI falls back to the maximum draw count (euc_rhi command.rs:1159 to :1185) and the batcher zeroes the args past its draws.
- Person check (delegated, Decision Maker, 2026-11-21): the Built paragraph's choices (batching after the cull, keys of geometry slots times four LODs, sorted draws, 2^bias threshold, distance in main perspective views only, 18 storage buffers, spawn through GpuScene::spawn): met, reviews/done-sweep/batch11-ruling-b.md B3, with the meshlet exception filed as GEOM-19.
- Per-cell instance ranges (GEOM-09): the cull still runs a thread per instance in the scene.
- A bulk spawn in `GpuScene`, if spawning a million instances one call at a time is too slow
  for streaming cells. REND-10's `GpuScene::spawn_static` (compact static instances in a cell)
  merged while this was in review: a batch could spawn into a static cell through it; slots and
  every scene call work on such instances, so the cull data and batching hold for them.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B3 (sample, passed), with the qa-lead's `bench_forest` baseline sign-off (delegated), the Built paragraph's choices confirmed (delegated), GEOM-19 filed for the meshlet path, and two checks carried to VER-20; record `reviews/done-sweep/GEOM-15.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### GEOM-16 Impostor rendering

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GEOM-05, GEOM-13 | done |

**Goal.** Cooked impostors (`MIMP`, GEOM-05) are drawn: a placed impostor is one quad that
looks like the object from wherever the camera is, written to the G-buffer so it is lit,
depth-tested and shadowed-onto like a mesh. World partition's level-2 HLOD impostors
(`HlodImpostor`, WPART-20) can then be shown: the runtime takes placements in groups a caller
keys and fades, as `HlodRuntime::shown` gives proxies with an opacity.

**Split.** The outline held three pieces: drawing placements, switching a GPU scene instance
(props, foliage) to its impostor past an impostor distance, and the HLOD draw. This WP is the
first, the runtime every caller uses; the instance switch, shadow casting and GPU culling of
placements at volume are **GEOM-22** (outline, below). The HLOD bridge (`HlodRuntime::shown` to
`Impostors::set_group`, with the proxy meshes) belongs with world partition's render feature
(WPART-27's viewport look); this WP gives it the API and a test of placements built from
`HlodImpostor`'s fields, and adds no crate edge to world partition.

**Read first.** Module spec: Imposters, What to build item 19, GEO-D7, Rendering pipeline task
slicing step 10. GEOM-05 above (the format: grid of directions, `frames_around`, the three
planes). `euc_geometry_format/src/impostor.rs`; `euc_terrain_render/src/feature.rs` (a feature
that writes the G-buffer at `VisibilityBuffer`); `euc_renderer/src/deferred.rs` (the G-buffer's
targets). World partition build spec, WPART-09 and WPART-20.

**Change.**
- `euc_geometry/src/impostor.rs` (new), `lib.rs`: `Impostors`, `ImpostorFeature`, the WGSL.
- `euc_geometry/Cargo.toml`: `euc_geometry_format` as a dependency (L0, the format the
  runtime reads).
- `euc_geometry/tests/impostor.rs` (new).
- `geometry.settings.ron`: `geo.imposters` live.

**API.**

```rust
pub struct ImpostorId(pub u32);
pub struct ImpostorPlacement { impostor: ImpostorId, position: WorldPos, rotation: Quat, scale: Vec3 }
impl ImpostorPlacement {
    pub fn new(impostor: ImpostorId, position: WorldPos) -> Self;
    /// HlodImpostor's fields: metres from `origin`, rotation x y z w, scale.
    pub fn from_parts(impostor: ImpostorId, origin: WorldPos, position: [f32; 3], rotation: [f32; 4], scale: [f32; 3]) -> Self;
}
#[derive(Clone)] pub struct Impostors; // shared table
impl Impostors {
    pub fn register(&self, impostor: Impostor) -> Result<ImpostorId, String>;
    pub fn remove(&self, impostor: ImpostorId);
    pub fn set_group(&self, key: u64, placements: Vec<ImpostorPlacement>) -> Result<(), String>;
    pub fn set_opacity(&self, key: u64, opacity: f32); // screen-door fade, 0 to 1
    pub fn remove_group(&self, key: u64);
}
pub struct ImpostorFeature; // RenderFeature "geometry.impostors"
pub fn placement_frames(impostor: &Impostor, placement: &ImpostorPlacement, camera: WorldPos) -> [FrameWeight; 3];
pub const IMPOSTOR_FRAMES_WGSL: &str; // the WGSL port of frames_around
```

**Steps.**
1. Upload: each registered impostor's three planes as textures with every level (RGBA8, or
   BC7 and BC5 where the adapter has BC; refused with a reason where it has not), and a small
   uniform of its grid, layout, frame size, levels and bounds.
2. Per main view: cull every placement's sphere against the frustum on the CPU, write the rest
   (centre from the scene origin, world radius, rotation, scale, the group's opacity) into one
   buffer the frame's views share, and draw each impostor's placements as one instanced draw
   of a camera-facing quad at `VisibilityBuffer`, after the G-buffer's opaque draws.
3. Vertex: the quad through the sphere's centre, wide enough for its outline under
   perspective; the three frames around the direction to the camera in the object's space
   (`impostor_frames`, the port of `frames_around`); the level whose texels are about a pixel.
4. Fragment: the view ray in the object's space; per frame, meet the frame's plane, step once
   to the depth the frame holds there (parallax), and read the three planes; blend by weight
   and coverage; drop the pixel under half coverage or under the screen-door threshold of its
   group's opacity; write base colour, the normal turned back to world space (inverse scale,
   then rotation), roughness and metallic with the standard model, motion, id 0 (no GPU scene
   instance, as terrain writes) and the blended surface's depth.
5. `geo.imposters` turns the feature on and off.

**Tests** (`tests/impostor.rs`, lavapipe; numbers, no goldens).
- The shader's frame lookup against `frames_around` over 4,000 random directions, both layouts
  and two grid sizes, away from grid lines (module rule 1).
- An impostor of a flat-faced slab against the slab itself at 12 m, turned about a tilted axis
  and scaled unevenly, at three headings: coverage IoU and the mean colour difference where both
  draw.
- Depth: a wall in front hides the impostor whole (the image equals the wall's); in front of a
  wall it draws as when alone.
- A group at opacity 0.5 covers about half its pixels, 0 none, 1 all again; `geo.imposters` off
  draws nothing.
- Placements from `HlodImpostor`-style parts land where expected; one behind the camera is
  culled (counters); refusals (unknown impostor, zero scale, invalid impostor); removing an
  impostor removes its placements.
- `placement_frames` turns the camera into the object's space.

**Settings.** `geo.imposters` (live). `geo.build.imposter_views` and
`geo.build.imposter_atlas_px` are the bake's (GEOM-05).

**Done when.** `cargo test -p euc_geometry`; `cargo run -p xtask -- ci`.

**Review.** That the G-buffer an impostor writes is the standard model's (lit like a mesh),
that depth is the surface's and not the quad's, and that the HLOD bridge needs no more than
`set_group` and `set_opacity`.

**Built (review).** As the Steps above, in `euc_geometry::impostor`. Measured on lavapipe: the
slab's impostor against the slab at three headings covers the same pixels with IoU 0.988, 0.987
and 0.983 and differs by 2.1, 4.6 and 3.1 of 255 on average where both draw (bounds 0.9 and 12);
at opacity 0.5 a group covers 3,028 of 6,052 pixels. The frame lookup agrees with `frames_around`
on every compared direction (3,002 of 4,000; the rest lie within 0.001 of a grid line).
- Provisional on: GEOM-05 (done), GEOM-13 (done).
- Choices: the quad faces the camera and depth comes from the frames, so the quad's own plane
  never shows; one parallax step per frame (the cost of a second sample) rather than a search;
  CPU culling per view, which is enough for HLOD's placements (thousands) and is what GEOM-23's
  GPU cull replaces at foliage scale; one draw per impostor kind with its own textures, rather
  than an atlas array, because impostors differ in size and format; the fade is a screen-door
  dither, as character rendering fades, so impostors stay in the opaque G-buffer; the id word is
  0 because a placement is not a GPU scene instance. The pass runs at `VisibilityBuffer` with the
  G-buffer, as terrain's does, so under the `visbuffer` pipeline it draws where terrain draws.
- Still open: GEOM-22 (shadow casting), GEOM-23 (GPU culling at volume), GEOM-24 (the instance
  switch at an impostor distance with a cross-fade); BC planes are uploaded but the tests bake RGBA8 (the BC7
  encoder is the asset pipeline's); impostors draw no shadows yet.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23 with a real GPU run to VER-20, reviews/done-sweep/batch27-ruling-A.md P22. GEOM-05: look at a baked atlas of a real tree and a real building (the three planes at each level), and at the object lit from its impostor once GEOM-16 draws one. Every test mesh in GEOM-05 is a generated sphere, box or sheet. Now that it draws, look at a real tree's and building's impostor in a viewport against the mesh at the switch distance, and run `tests/impostor.rs` on real GPU hardware.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #595 retro-reviewed and clear (`reviews/done-sweep/retro-GEOM-16.md`); carries: the look to VER-23 (P22), a real GPU run to VER-20; record `reviews/done-sweep/GEOM-16.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### GEOM-22 Impostor shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | GEOM-16 | done |

**Goal.** Placed impostors cast shadows: every shadow view draws each placement's depth from
the light's side with the same frames, parallax and coverage test as the G-buffer pass, so a
far tree or building drawn as an impostor (world partition's level 2 HLOD, WPART-27) shadows
the ground as its mesh would.

**Split.** The outline held three pieces, each a review of its own: impostor shadows (this
WP: a variant of GEOM-16's pass, no new data path); placements culled on the GPU into indirect
draws for foliage at volume (**GEOM-23**, below); and a GPU scene instance with an impostor
switching to it past its impostor distance, with a cross-fade (**GEOM-24**, below), which needs
GEOM-23's GPU-written placements, since the switch is decided by the GPU cull. Shadows come
first because they need neither and the HLOD feature already places impostors.

**Read first.** Module spec: Imposters, GEO-D7. GEOM-16 above and `euc_geometry/src/impostor.rs`
(the pass, `door`, the orthographic branches). `euc_terrain_render/src/feature.rs` (a feature
that draws into `SHADOW_DEPTH` of shadow views at `VisibilityBuffer`). `euc_renderer/src/deferred.rs`
(`ScenePipelines::shadow`: reverse-Z, the slope bias a raster caster gets; `SHADOW_SLOPE_BIAS`,
`SHADOW_CONSTANT_BIAS`). `euc_renderer/src/view.rs` (`View::shadow`, orthographic).

**Change.**
- `euc_geometry/src/impostor.rs`: a depth-only pipeline (`fs_impostor_shadow`), the shadow
  branch in `build`, the setting, counters.
- `euc_geometry/tests/impostor.rs`: the shadow tests.
- `geometry.settings.ron`: `geo.imposter_shadows` (new, live).

**API.**

```rust
pub const IMPOSTOR_SHADOW_PASS: &str = "geometry.impostors.shadow";
pub const IMPOSTER_SHADOWS: &str = "geo.imposter_shadows";
pub struct ImpostorCounters { /* + */ pub shadow_drawn: u64, pub shadow_culled: u64 }
```

**Steps.**
1. A second pipeline from the same WGSL: the vertex stage as it is (in an orthographic view the
   quad faces the light and the frames are those around the light's direction), a fragment
   stage that runs the same three-frame read and coverage test and writes only `frag_depth`,
   with no colour target, into `Depth32Float`.
2. Bias in the shader: a fragment that writes its depth gets no raster bias, so the surface
   point moves away from the light by `SHADOW_CONSTANT_BIAS`-like texels plus a slope term
   from the blended normal against the light (`SHADOW_SLOPE_BIAS`), measured in the shadow
   view's texels (its orthographic height over its height in pixels), so a lit impostor does
   not shadow itself and a mesh and its impostor shadow alike.
3. The level in a shadow view: the one whose texels are about a shadow texel (the sphere's
   diameter over the view's texel size), not level 0.
4. `build`: a shadow view (`ViewKind::Shadow`) culls placements against its own frustum,
   writes them into the frame's shared placement buffer as a main view does, and adds
   `IMPOSTOR_SHADOW_PASS` on `SHADOW_DEPTH`; `uses` adds `SHADOW_DEPTH` at `VisibilityBuffer`.
   A group's screen-door opacity applies, so a fading HLOD proxy's shadow fades with it.
5. `geo.imposter_shadows` off draws no shadow pass; `geo.imposters` off draws neither.

**Tests** (`tests/impostor.rs`, lavapipe; numbers, no goldens).
- From a shadow view at three light directions, the slab's impostor against the slab drawn as
  a mesh: the shadow depth's coverage (texels nearer than the far plane) IoU and the mean depth
  difference in metres where both cover, within a texel and a few centimetres.
- A lit impostor does not shadow itself: in the same comparison its shadow depth lies behind
  the mesh's on average and in front of it by more than a texel on at most 5% of the texels.
- At opacity 0.5 about half the impostor's shadow texels are written, 0 none, 1 all; shadow
  views cull placements outside them (`shadow_culled`); `geo.imposter_shadows` off writes none
  and leaves the G-buffer image unchanged; `geo.imposters` off writes neither.

**Settings.** `geo.imposter_shadows` (new, live): on by default; a low tier turns it off.

**Done when.** `cargo test -p euc_geometry`; `cargo run -p xtask -- ci`.

**Review.** That the shadow pass reads the same frames and coverage as the G-buffer pass (one
WGSL, two fragment stages), and that the bias is in shadow texels, not a constant in metres.

**Built (review).** As the Steps above, in `euc_geometry::impostor`. Measured on lavapipe, from a
128² shadow view 4 m across (3.1 cm texels) at three light directions, the slab's impostor
against the slab drawn as a mesh: coverage IoU 0.971, 0.990 and 0.984; the impostor's depth lies
8.1, 5.0 and 6.4 cm further from the light on average where both cover, and nearer by more than
a texel on 1.3%, 1.3% and 3.8% of those texels. At opacity 0.5 the shadow covers 2,334 of 4,679
texels. The G-buffer pass draws what it drew before (the GEOM-16 slab comparison gives the same
IoU and colour numbers to the digit).
- Provisional on: GEOM-16 (review).
- **Split.** GEOM-22 was the outline of three pieces; it is now the shadows, and the GPU cull at
  volume and the instance switch are GEOM-23 and GEOM-24 (outlines below), in that order because
  the switch is decided on the GPU and needs placements the GPU writes.
- **One shader, two fragment stages.** `impostor_surface` is the three-frame read, blend and
  coverage test both stages call, so what casts is what is drawn; the shadow stage writes only
  `frag_depth`.
- **The bias is in the shader, in shadow texels.** A fragment that writes its depth gets no raster
  bias, so the depth pipeline's slope bias would do nothing: the surface point moves along the
  light by `IMPOSTOR_SHADOW_CONSTANT_TEXELS` (1.5) plus `SHADOW_SLOPE_BIAS` (2, a mesh caster's
  slope factor) times the tangent of the blended normal against the light, capped at 10. The
  constant part is there because an impostor's depth is a one-step parallax blend, good to about
  a texel; a mesh needs none.
- **The level in an orthographic view** is the one whose texels are about the view's pixel: the
  vertex stage used the perspective formula for every view, which in an orthographic view always
  gave level 0. This also changes an orthographic main view (an editor's), for the better.
- **The fade applies to shadows**, so a fading HLOD proxy's impostors fade their shadow with them.
- New setting `geo.imposter_shadows` (live), so a low tier can keep impostors and drop their
  shadows.

Still open:
- Proxy meshes of world partition's HLOD feature (`euc_world_render`) cast no shadow yet; it is
  the same depth-only variant of that feature's pass (world partition).
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch30-ruling.md P1. Look at a real tree's and building's impostor shadow on the ground in a viewport against its mesh's, and run `tests/impostor.rs` on real GPU hardware.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 4; carry: the shadow look and the real-GPU run to VER-23 (P1); record `reviews/done-sweep/GEOM-22.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### GEOM-23 Impostor placements culled on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GEOM-22, GEOM-15 | done |

**Goal.** Impostor placements at foliage volume cost no CPU time per placement per frame: a
large group's placements live in a GPU pool written only when the group changes, and every
view (main and shadow) culls them in a compute pass against its frustum, the group's range and,
in main views, last frame's HZB, writing one indirect draw per impostor. Small groups (HLOD's)
keep the CPU path, and both paths draw the same image.

**Read first.** Module spec: Imposters, GEO-D7, "Instancing at 50M placed objects". GEOM-15
(the batcher: one indirect draw per key, written on the GPU), GEOM-16 and GEOM-22 above, and
TERR-18 (`docs/game-engine/build/world/terrain-foliage.md`, its Built paragraph: 750 impostor
groups and 2,138,724 instances in `forest_dense(16)`). `euc_geometry/src/impostor.rs` (the
table, the CPU cull in `build`, the pass, the shader); `euc_geometry/src/culling.rs` (the HZB
history texture, `OCCLUSION_WGSL`, the per-view stats reader); `euc_renderer/src/feature.rs`
(`ResourceUse::creates` and how features are ordered); `euc_renderer/src/graph.rs`
(`history_texture`, `BufferRead::Indirect`); `euc_rhi` `draw_indirect`. Callers:
`euc_terrain_render/src/foliage.rs` and `euc_world_render/src/proxies.rs`.

**Change.**
- `euc_geometry/src/impostor.rs`: the pool, the per-frame segment table, the cull pass, the
  pool-reading draw pipelines, the stats reader; the shader split so both paths share one
  vertex body and both fragment stages.
- `euc_geometry/src/culling.rs`: `uses` declares that the feature creates the HZB, so a
  feature that reads it builds after.
- `euc_geometry/src/lib.rs`: exports.
- `euc_geometry/tests/impostor.rs`: the tests below.

**API.**

```rust
// euc_geometry::impostor
/// Groups with at least this many placements are culled on the GPU by default.
pub const GPU_CULL_MIN_PLACEMENTS: u32 = 256;
pub const IMPOSTOR_CULL_PASS: &str = "geometry.impostors.cull";
impl ImpostorFeature {
    /// Groups of at least `placements` placements go to the GPU pool; 0 is every group,
    /// `u32::MAX` none (the CPU path alone).
    pub fn with_gpu_cull_min(self, placements: u32) -> Self;
    /// No HZB test in the GPU cull. For tests and tools.
    pub fn without_occlusion(self) -> Self;
    #[doc(hidden)] pub fn with_pool_entries(self, entries: u32) -> Self; // a lower bound, for tests
    pub fn gpu_stats(&self) -> ImpostorStatsReader;
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImpostorCullStats {
    pub tested: u32, pub frustum_culled: u32, pub distance_culled: u32,
    pub occlusion_culled: u32, pub drawn: u32,
}
#[derive(Clone, Default)]
pub struct ImpostorStatsReader;
impl ImpostorStatsReader {
    pub fn read(&self, device: &Device, view: ViewId) -> Option<ImpostorCullStats>;
}
pub struct ImpostorCounters { /* + */ pub gpu_placements: u64, pub gpu_group_uploads: u64,
    pub gpu_overflow: u64 }
```

**Steps.**
1. The table gives every group a version that `set_group` and `remove` (of an impostor it
   places) bump; opacity and range are not in the pool and need no upload.
2. `prepare`: a group of at least the minimum, whose impostors are all uploaded, is resident in
   the pool: its placements sorted by impostor into runs (segments), each placement 48 bytes
   (bounds' centre from the group's origin, world radius; rotation; scale and its segment's
   slot). A range of the pool is allocated first fit from a free list; a freed range is zeroed
   (segment 0, never drawn). A changed group is freed and allocated again. The pool grows by
   doubling and is written again whole when it grows; a group that would take it past the
   device's storage binding stays on the CPU path (`gpu_overflow`).
3. Each frame `prepare` writes the segment table, 32 bytes a segment slot: the group's origin
   from the scene origin (f64 on the CPU, then f32), its opacity, its range and flags (drawn
   in shadow views, in orthographic main views, distance tested), and the dense index of its
   impostor among those with resident placements; each such impostor gets a region of the
   per-view visible list as long as its resident placements. No CPU work per placement.
4. `build`, per view with resident placements: graph buffers `geometry.impostors.args` (16
   bytes an impostor: a non-indexed indirect draw) and `geometry.impostors.visible` (4 bytes a
   resident placement); `IMPOSTOR_CULL_PASS` at `PreDepth` sets each draw to 0 vertices from
   six times its region's start, then one thread a pool entry: its segment drawn at all in this
   view, the frustum, the range (main perspective views), last frame's HZB with last frame's
   view-projection (main views, with `geometry.hzb` from the culling feature, `OCCLUSION_WGSL`);
   a kept placement adds six vertices to its impostor's draw and writes its pool index at the
   place the old count gives. Dispatched in rows of at most 65,535 workgroups.
5. The draw: one vertex body for both paths, which reads the placement once (from the CPU
   path's per-frame records, or from the visible list, the pool and the segment table) and
   hands it to the fragment stages as flat values, so the G-buffer and shadow stages are the
   same for both. Each draw is non-instanced (six vertices a placement, the placement is
   `vertex_index / 6`), so an indirect draw needs no first instance. The CPU path's centre is
   worked out the same way (from the group's origin, then the offset in f32), so both give the
   same floats.
6. The culling feature declares `creates(HZB)`; the impostor feature reads it at `PreDepth`,
   so it builds after. Without the culling feature there is no HZB test.

**Tests** (`tests/impostor.rs`, lavapipe; numbers, no goldens).
- `gpu_and_cpu_paths_draw_the_same_image`: a 400-placement field of two impostors (sphere and
  hemisphere layouts), each placement turned and scaled its own way, and a 200-placement field
  ranged from 20 m to 45 m: the lit image of a main view, and a shadow view's depth, byte for
  byte equal on the GPU path and on the CPU path.
- `the_gpu_cull_keeps_what_the_cpu_cull_keeps`: the GPU stats of one frame against the CPU
  path's counters (drawn, frustum culled, distance culled) in a main view and a shadow view (the
  ranged group without shadows is not tested there); an orthographic main view tests no ranged
  group; a group faded to 0 is not tested and writes nothing.
- `occluded_placements_are_not_drawn`: with the culling feature, 60 placements behind a wall
  are all occlusion culled by frame 3 and the image is the wall's; `without_occlusion` draws
  all 60 (hidden by depth) and counts none.
- `the_pool_is_written_only_when_groups_change`: frames, fades and ranges write nothing; new
  placements write that group alone; a removed group leaves the pool, a group that grows past
  the minimum joins it, a group that falls below it leaves; removing an impostor rewrites the
  groups that place it.
- `a_group_past_the_pools_bound_stays_on_the_cpu_path` (`with_pool_entries`), and joins the
  pool once room is freed.
- `a_forest_of_placements_culls_on_the_gpu`: 100 groups of 1,000 placements, ranged as
  foliage's: the GPU's counts against the CPU path's.
- Unit tests: the pool's ranges are reused first fit and joined, and segment flags follow the
  CPU path's rules. The GEOM-16 and GEOM-22 tests pass unchanged on the reworked shader.

**Settings.** None. The GPU cull is always used for groups at or past the minimum.

**Done when.** `cargo test -p euc_geometry`, `cargo test -p euc_terrain_render`,
`cargo test -p euc_world_render`, `cargo run -p xtask -- ci`.

**Review.** No per-placement CPU work per frame on the GPU path; both paths give the same image;
shadow views keep the CPU path's rules (a ranged group without shadows casts nothing); the
draw contract works without `indirect_first_instance`; a group past the binding falls back.

**Built (review).** As the Steps above, in `euc_geometry::impostor`. Measured on lavapipe: the
GPU path's image of 600 placements over two impostors (7,172 pixels of impostors) and its shadow
depth (2,238 texels) are byte for byte the CPU path's; in that main view the GPU cull tests 600,
culls 349 by the frustum and 27 by range and draws 224, exactly the CPU path's counts; behind a
wall all 60 placements are occlusion culled from frame 3; 100,000 placements in 100 ranged
groups cull to 14,224 drawn with the CPU path's counts.
- Provisional on: GEOM-22 (done); GEOM-15 (done).
- **A pool written per group, not per frame.** A group's placements are written into the pool
  when it is set and only then; each frame the CPU writes one 32-byte segment per (group,
  impostor) run (the group's origin from the scene origin, opacity, range, flags) and nothing
  per placement. Fades and ranges are segment fields, so HLOD fades and foliage's range changes
  cost no upload. Freed ranges are zeroed and reused first fit; the pool grows by doubling and
  is written again whole only then.
- **Centres from the group's origin.** Pool entries hold centres in f32 from the group's first
  placement, and the segment adds the group's origin from the scene origin (worked out in f64);
  the CPU path now computes its centres the same way, which is why both paths give identical
  floats and images, and why an origin shift (WPART-07) needs no pool write.
- **Non-instanced indirect draws.** Each draw is six vertices a placement from six times its
  region's start, so the GPU path needs no `indirect_first_instance` (only compute); both paths
  use this form, and the placement is read once in the vertex stage and handed to the fragment
  stages as flat values, so the G-buffer and shadow stages are one code for both.
- **Regions sized exactly.** Each impostor's region of the per-view visible list is as long as
  its pooled placements (4 bytes each), so the cull cannot overflow and needs no count buffer;
  a draw's vertex count is the atomic it appends with.
- **The HZB is the culling feature's,** last frame's, tested with last frame's view-projection
  (`OCCLUSION_WGSL`); the culling feature now declares `creates(HZB)` and the impostor feature
  reads it, so it builds after. There is no second pass: a placement that comes out from behind
  an occluder is drawn a frame late (as the instance cull without `geo.two_pass_occlusion`).
  Impostors are far objects, where that frame is rarely seen.
- **The CPU path stays for groups under 256 placements** (`GPU_CULL_MIN_PLACEMENTS`), which
  keeps HLOD's groups as they were; a group past the device's storage binding stays on it too
  (`impostor.gpu_overflow`). On an adapter without compute every group stays on it.
- **Counts.** The CPU path's counters keep their meaning (CPU path only); the GPU cull's per
  view come back through `gpu_stats`, as `CullStatsReader` does for the instance cull.

Still open:
- The GPU cull runs a thread per pooled placement in every view, shadow views included; per-cell
  ranges of the pool (as GEOM-09 for instances) would make it follow the visible cells.
- No late pass for disoccluded placements (a frame late, above).
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch30-ruling.md P1. Run `tests/impostor.rs` on real GPU hardware (the byte-for-byte comparison
  assumes correctly rounded float adds, which Vulkan requires).
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 8; carry: the real-GPU run to VER-23 (P1); record `reviews/done-sweep/GEOM-23.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### GEOM-24 GPU scene instances drawn as their impostor past an impostor distance

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GEOM-23 | done |

**Goal.** A GPU scene instance whose geometry has an impostor (props, foliage instance batches)
is drawn as that impostor past its own impostor distance, decided per instance by the GPU
instance cull with no CPU work per instance per frame; shadow views switch at the same distance
from the frame's main camera, so a far instance casts its impostor's shadow. Persistent foliage
uses it in place of its CPU impostor groups.

**Split.** The outline held the switch and a cross-fade across a band (both drawn with
complementary screen-door thresholds). The impostor side of a fade is one line of this WP's
shader, but the mesh side needs a per-instance screen-door in every mesh path: the renderer's
G-buffer and shadow shaders, the materials' generated stages and the id raster. That is the
renderer's and the materials' code, a review of its own, so it is **GEOM-25** (outline, below).
This WP is the hard switch at one distance: no gap and no double draw.

**Read first.** Module spec: Imposters, the `InstanceCullData` sketch (`imposter_distance`,
`IMPOSTER_ALLOWED`), What to build items 11 and 19. GEOM-15 (the cull data and its per-slot
buffer), GEOM-19 (the meshlet cull's hand-over by LOD), GEOM-23 above (the impostor draw and its
fetches). TERR-18 (`docs/game-engine/build/world/terrain-foliage.md`) and its note under this WP.
`euc_geometry/src/culling.rs` (`CULL_WGSL`, the bindings, `VIS_CULL_STORAGE_BUFFERS`),
`instancing.rs` (`CullDataBuffer`), `meshlet.rs` (`MESHLET_CULL_WGSL`), `impostor.rs`;
`euc_renderer` `SCENE_WGSL` (the per-slot transforms); `euc_terrain_render/src/foliage.rs`.

**Change.**
- `euc_geometry/src/instancing.rs`: `InstanceCullData::imposter_distance` and its CPU twins; the
  per-slot buffer also holds each geometry's impostor and the hand-over layout.
- `euc_geometry/src/culling.rs`: `with_impostors`, the hand-over in the cull, the hand-over
  buffer binding, the shadow views' distance eye, `CullStats::impostors`.
- `euc_geometry/src/meshlet.rs`: the meshlet cull leaves handed-over instances.
- `euc_geometry/src/impostor.rs`: `Impostors::set_geometry_impostor`, the scene fetch and its
  pipelines, the draws of the hand-over buffer; `geo.imposters` shared with the cull.
- `euc_geometry/tests/impostor.rs`, `tests/visbuffer.rs`: the tests below.
- `euc_terrain_render/src/foliage.rs`, `tests/foliage.rs`: foliage switches per instance on the
  GPU; its impostor groups go.

**API.**

```rust
// euc_geometry::instancing
pub struct InstanceCullData { /* + */ pub imposter_distance: f32 } // 0: never
impl InstanceCullData {
    pub fn with_impostor(self, distance: f32) -> Self;
    pub fn draws_mesh(&self, distance: f32) -> bool;     // CPU twins, main perspective views:
    pub fn draws_impostor(&self, distance: f32) -> bool; // exactly one, or neither when out of range
}
// euc_geometry::culling
impl CullingFeature { pub fn with_impostors(self, impostors: Impostors) -> Self; }
pub struct CullStats { /* + */ pub impostors: u32 }
// euc_geometry::impostor
impl Impostors {
    pub fn set_geometry_impostor(&self, geometry: GeometryId, impostor: Option<ImpostorId>)
        -> Result<(), String>;
    pub fn geometry_impostor(&self, geometry: GeometryId) -> Option<ImpostorId>;
}
// euc_terrain_render
pub fn foliage_cull(draw: &FoliageTypeDraw, impostor_distance_m: f32) -> InstanceCullData;
pub struct FoliageCounters { /* - impostor_groups, impostor_placements, groups_skipped;
                                + */ pub impostor_instances: u64 }
```

**Steps.**
1. `InstanceCullData` takes its fourth float (the pad) as `imposter_distance`; the spec's
   `IMPOSTER_ALLOWED` is a distance above 0 and a geometry with an impostor.
2. `Impostors` maps geometries to impostors. When the scene's slots or geometries, the cull
   table or the map change, the cull data write (GEOM-15's, still only then) also: zeroes the
   impostor distance of instances whose geometry has none; counts, per impostor, the instances
   that can switch, which fixes each impostor's run in the hand-over buffer (one 4-word
   non-indexed indirect draw per impostor, then the runs); and appends one word per geometry
   after the slots: one more than its impostor's index, or 0. It hands the layout to the table,
   where the impostor feature reads it.
3. The cull, after the frustum and the distance range, in a main perspective view (measured from
   its camera) or a shadow view (from the frame's first main perspective view, set in
   `prepare`): an instance at or past its impostor distance whose geometry has an impostor is
   tested against last frame's HZB (main views) and appended to its impostor's run (six more
   vertices in its draw), counted in `CullStats::impostors`, and not drawn as a mesh, so it
   writes no draw entry and no visibility-buffer record. Orthographic main views, frozen views,
   `geo.imposters` off (the impostor feature tells the table) and a frame with no main
   perspective view (for shadow views) hand nothing over. The plain cull binds 16 storage
   buffers, the `visbuffer` variant 19 (`VIS_CULL_STORAGE_BUFFERS`).
4. The meshlet cull (GEOM-19) leaves an instance at or past its impostor distance, so it is
   drawn once, by the impostor path.
5. The impostor feature, after the culling feature (it reads `geometry.impostors.handover`),
   draws each impostor's run with a third fetch of GEOM-23's draw: the slot's transform rows,
   taken apart into rotation and scale (a mirroring transform flips x), the impostor's bounds
   centre moved by them; one indirect draw per impostor, in main and shadow views.
6. Foliage: `FoliageFeature::new` maps each type's geometry to its impostor; a batch's cull
   data is `foliage_cull` (its cull distance, and the impostor distance when the type has an
   impostor that starts before its cull distance); the CPU impostor groups, their keys and the
   per-frame group test go. A client gives the culling feature `with_impostors`.

**Tests** (lavapipe; numbers).
- `tests/impostor.rs` `instances_switch_to_their_impostor_at_one_distance`: a row of 24 turned,
  scaled slabs switching at 30 m: the cull keeps exactly the CPU twin's meshes
  (`draws_mesh`) and hands over exactly its impostors (`draws_impostor`), each instance once;
  the image matches meshes to 30 m plus the CPU path's ranged impostors from 30 m (IoU, mean
  difference); an orthographic view, `geo.imposters` off and an unmapped geometry hand nothing
  over; mapping it again switches again; an unknown impostor is refused.
- `a_far_instance_casts_its_impostors_shadow`: a shadow view with the main view: the near slab
  casts its mesh, the far its impostor, covering about the mesh's texels; alone, both meshes.
- `tests/visbuffer.rs` `a_meshlet_instance_past_its_impostor_distance_is_handed_over`: no
  records and no meshlet tests for it; one impostor in the stats.
- Unit: `draws_mesh` and `draws_impostor` never both; the cull data packs the distance;
  `foliage_cull` hands over at the distance (terrain render).
- `euc_terrain_render/tests/foliage.rs`: every instance in range drawn once as mesh or impostor
  against the CPU twin at three distances (`CullStats::visible` and `impostors`); far trees cast
  their impostors' shadows, near ones their meshes', measured from the main view.

**Settings.** None. `foliage.impostor_distance_m` keeps its meaning.

**Done when.** `cargo test -p euc_geometry`, `cargo test -p euc_terrain_render`,
`cargo test -p euc_world_render`, `cargo run -p xtask -- ci`.

**Review.** No instance drawn twice or dropped at the switch; no CPU work per instance per frame;
the binding counts stay within 16 for the plain cull; a frozen or orthographic view still draws
meshes; foliage needs no CPU groups.

**Built (review).** As the Steps above. Measured on lavapipe: a row of 24 turned, scaled slabs
switching at 30 m is drawn as 9 meshes and 15 impostors, exactly the CPU twin's split, and the
image is identical (IoU 1.0000, mean difference 0.000 over 5,479 pixels) to meshes to 30 m plus
the CPU path's ranged impostors from 30 m; in a shadow view with the main view the near slab
casts its mesh and the far its impostor (312 texels against 288 for both meshes alone). The
foliage block's views at 100 m, 200 m and 4,000 m draw every instance in range once, as mesh or
impostor, exactly as the twin says.
- Provisional on: GEOM-23 (done), and through it GEOM-22 (done).
- **Split.** The cross-fade is GEOM-25 (above): its mesh side is the renderer's and the
  materials' shaders.
- **The impostor distance is a cull data float** (the former pad), and the spec's
  `IMPOSTER_ALLOWED` is "the geometry has an impostor": no flag word, no larger per-slot entry.
- **The geometry's impostor rides in the cull data buffer** (one word per geometry after the
  slots), and the instances that can switch fix each impostor's run when the buffer is written
  (only when slots, geometries, the table or the map change), so the cull needs one more binding,
  not three, and nothing per frame on the CPU. The plain cull is at 16 storage buffers (still
  within D3D12 tiers 1 and 2), the `visbuffer` variant at 19.
- **Shadow views switch from the frame's first main perspective view.** A shadow view has no
  camera of its own to measure from; without a main view it keeps every caster's mesh. With
  several main views (split screen) the first decides.
- **Handed-over instances are tested against last frame's HZB but have no late pass**, as
  GEOM-23's placements; they write no draw entry and no visibility-buffer record, and the
  meshlet cull leaves them, so each instance is drawn once.
- **The impostor feature reads the slot's transform** and takes it apart into rotation and scale
  in the vertex stage, so the GPU scene stays the one source of where an instance stands.
- **Frozen and orthographic views draw meshes**, and `geo.imposters` off makes the cull hand
  nothing over (the impostor feature tells the shared table), so turning impostors off never
  leaves holes.
- **Foliage (TERR-18) switched**: no CPU impostor groups, keys, scope or per-frame group test;
  `foliage_ranges` is `foliage_cull`, and `FoliageCounters` counts `impostor_instances`.

Still open:
- GEOM-25, the cross-fade.
- A shadow view over the foliage block crashes lavapipe (a segmentation fault in its compiled
  shader code); it does on `main` before this WP too, with impostors off.
  `far_trees_cast_their_impostors_shadow` is ignored for it (GEOM-27: a lavapipe bug, worked around; the test runs).
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch30-ruling.md P1. Run `tests/impostor.rs` and `euc_terrain_render`'s ignored
  `far_trees_cast_their_impostors_shadow` on real GPU hardware.
- Person check (delegated, Decision Maker, 2026-11-28): decided, no carry, reviews/done-sweep/batch30-ruling.md P6: the constant is 17 on main (REND-34), and below it the cull falls back to the renderer's id raster, so an adapter at the boundary loses a fast path, not correctness. `VIS_CULL_STORAGE_BUFFERS` moves from 18 to 19 (the plain cull from 15 to 16);
  confirm no target adapter reports exactly 18 storage buffers per stage.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 11; the storage-buffer boundary decided (P6); carry: the real-GPU runs to VER-23 (P1); record `reviews/done-sweep/GEOM-24.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### GEOM-25 The mesh and impostor cross-fade

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GEOM-24 | done |

**Goal.** An instance that switches to its impostor (GEOM-24) does not pop: over a band of
`geo.imposter_fade_m` past its impostor distance, a main view draws both its mesh and its
impostor, each keeping the pixels the other drops, with the impostor's share growing across the
band. Coverage sums to exactly one on every pixel, nothing is drawn twice, and outside the band
nothing changes.

**Split.** The outline also named the shadow pipelines and the visibility buffer's id raster.
Both are left out here and filed as **GEOM-26** (outline, below): a fade in shadow views needs a
fragment stage in the renderer's depth-only shadow pipelines (today they have none, so every
caster would lose early depth), and the visibility buffer's records and id raster (renderer,
geometry and materials) are a second set of encodings. In both, the switch stays GEOM-24's hard
switch at the impostor distance. This WP is the deferred G-buffer path, which is what a player
sees fade.

**Read first.** Module spec: Imposters. GEOM-24 above (its Steps and Built paragraph).
`euc_geometry/src/culling.rs` (`CULL_MAIN_WGSL`, `hand_over`, `CullParams.eye`),
`impostor.rs` (`IMPOSTOR_FETCH_SCENE_WGSL`, `door`, `faded_out`), `instancing.rs` (the batch
sort's read of the visible list); `euc_renderer/src/shaders.rs` (`SCENE_WGSL`, `GBUFFER_WGSL`:
the visible list's `slot | lod << 28`); `euc_materials/src/shader.rs` (`MATERIAL_RASTER_WGSL`,
`MATERIAL_GBUFFER_WGSL`). Materials spec on module hashes and the PSO cache.

**Change.**
- `euc_renderer/src/shaders.rs`: the draw entry helpers and the screen door in `SCENE_WGSL`;
  `GBUFFER_WGSL` decodes entries through them and `fs_gbuffer` drops the impostor's pixels.
- `euc_materials/src/shader.rs`: the generated stages decode entries through the helpers and
  `mat_pixel` drops the impostor's pixels.
- `euc_geometry/src/culling.rs`: the band in the cull, `geo.imposter_fade_m`;
  `impostor.rs`: the fetch reads the share from the hand-over word, `door` is the shared one;
  `instancing.rs`: the sort reads slots through the helper.
- `euc_geometry/tests/impostor.rs`: the tests below. `geometry.settings.ron`: the setting.

**API.**

```rust
// euc_renderer::shaders (WGSL in SCENE_WGSL)
//   const DRAW_FADE: u32 = 0x80000000u;
//   fn draw_slot(entry: u32) -> u32;  fn draw_lod(entry: u32) -> u32;
//   fn draw_fade(entry: u32) -> u32;  // 0, or the impostor's share in sixteenths (1..=15)
//   fn screen_door(pixel: vec2<f32>) -> f32;
//   fn mesh_faded_out(pixel: vec2<f32>, fade: u32) -> bool;
pub const DRAW_FADE: u32 = 0x8000_0000;
pub const DRAW_FADE_MAX_SLOT: u32 = (1 << 24) - 1;
pub fn draw_entry(slot: u32, lod: u32, fade: u32) -> u32;
// euc_geometry::instancing
impl InstanceCullData { pub fn fade(&self, distance: f32, band_m: f32) -> u32; }
// euc_geometry::culling
pub const IMPOSTER_FADE_M: &str = "geo.imposter_fade_m";
```

**Steps.**
1. A draw entry is `slot | lod << 28`, or, for an instance in its fade band, `slot | fade << 24 |
   lod << 28 | DRAW_FADE` with a 24-bit slot and `fade` the impostor's share in sixteenths
   (1 to 15). Bit 31 was never set (LODs and the culled lists' `lod + 4` fit three bits), so
   every existing entry reads the same. An instance past slot 2^24 - 1 does not fade.
2. `SCENE_WGSL` gains the helpers and `screen_door` (the impostor's per-pixel threshold, moved
   here so both sides use one function). A mesh pixel is dropped when `screen_door < fade / 16`;
   the impostor's is dropped when `screen_door >= fade / 16`, its existing opacity test.
3. The cull, in a main perspective view without the visibility buffer and with the band above
   0 (`CullParams.eye.w`): an instance between its impostor distance `d` and `d + band` whose
   geometry has an impostor is tested against last frame's HZB once, handed over with its
   share in the hand-over word, and drawn as a mesh with the same share in its draw entry,
   counted in both `impostors` and `visible`. The share is `1 + floor(15 t)` at `t` of the way
   across the band. Shadow views and the `visbuffer` variant keep GEOM-24's switch at `d`.
4. The impostor fetch decodes the slot and turns the share into the placement's opacity
   (`fade / 16`, 1 for a plain hand-over); `fs_impostor` already drops by it.
5. The renderer's G-buffer vertex stages and the materials' generated stages read the slot,
   LOD and share through the helpers and pass the share to the fragment in the flat `ids.y`
   (`lod | fade << 8`); `fs_gbuffer` and `mat_pixel` drop the impostor's pixels, and the
   G-buffer id keeps writing `lod` alone. `CpuInstancing`'s sort reads slots with `draw_slot`.
6. `geo.imposter_fade_m` (new, live, default 8 m): the band's width; 0 is GEOM-24's hard switch.

**Tests** (lavapipe; numbers).
- `tests/impostor.rs` `instances_cross_fade_over_the_band`: GEOM-24's row of slabs with an 8 m
  band: the cull draws as meshes exactly the instances the CPU twin says (`draws_mesh`, or in
  the band) and hands over exactly its impostors, the band's counted in both;
  `geo.imposter_fade_m` 0 gives GEOM-24's counts. Then one large slab, its mesh red and its
  impostor grey, 1, 4 and 7 m into the band: every pixel both its mesh alone and its impostor
  alone cover is covered by the cross-fade (no gap), every red pixel is the mesh's, and the
  mesh's share of those pixels is `1 - fade / 16` within 0.08, falling across the band.
- GEOM-24's tests run with the band at 0 and keep their exact counts and images: the hard
  switch is unchanged. Foliage's twin (`euc_terrain_render`) counts the hard switch, so its
  test sets the band to 0.
- Unit: `draw_entry` round-trips through the WGSL helpers' Rust twins; `fade` is 0 outside the
  band and 1..=15 inside it, rising with distance.

**Settings.** `geo.imposter_fade_m` (new, live, default 8 m).

**Done when.** `cargo test -p euc_geometry -p euc_renderer -p euc_materials`,
`cargo test -p euc_terrain_render -p euc_world_render`, `cargo run -p xtask -- ci`.

**Review.** Every existing draw entry reads the same; no pixel of a fading instance is drawn by
both paths or by neither; no CPU work per instance per frame. `SCENE_WGSL` changes, so every
material module's hash changes: cooked PSO payloads must be cooked again.

**Built (review).** As the Steps above. Measured on lavapipe: the row with an 8 m band draws 12
meshes and 15 impostors with 3 in both, exactly the CPU twin. One slab 1, 4 and 7 m into the band
(fade 2, 8 and 14) leaves no gap on any of the 780 to 1,100 pixels both its mesh alone and its
impostor alone cover. The mesh keeps 0.875, 0.498 and 0.123 of those pixels, against 0.875, 0.500
and 0.125 wanted. Provisional on: GEOM-24 (done).
- **The fade rides in bit 31 of the draw entry**, with a 4-bit share in bits 24 to 27 and a 24-bit
  slot. No buffer, binding or varying is added: the share reaches the fragment in the flat
  `ids.y` above the LOD. No existing entry ever set bit 31, so every existing entry decodes the
  same. An instance past slot 16,777,215 does not fade: it keeps the hard switch.
- **One screen door for both sides.** The impostor's existing per-pixel threshold moved into
  `SCENE_WGSL` as `screen_door`. The mesh drops exactly the pixels the impostor keeps at the same
  share, so the two cover a pixel once between them, not "about once".
- **Sixteen steps.** Four bits give a share in sixteenths. Over an 8 m band that is a step every
  half metre, and a step changes only which pixels are kept.
- **One HZB test for both paths.** A band instance is tested once and handed over before the mesh
  is drawn, so it never reaches the late pass. The mesh and its impostor are kept or culled
  together.
- **Metres, not a share of the distance** (`geo.imposter_fade_m`, default 8 m, 0 for the hard
  switch), as the outline named it. A proportional band is a possible follow-up if far foliage
  wants a wider band.
- **Split: shadows and the visibility buffer keep the hard switch** (GEOM-26). Fading shadows
  needs a fragment stage in the depth-only shadow pipelines. Fading in `visbuffer` needs a second
  set of encodings in its records and id raster.
- **Foliage's test pins the band to 0**: its twin counts each instance exactly once. Its
  instances fade in play like any other.

Still open:
- **Every material module's hash changes** (`SCENE_WGSL`, `MATERIAL_RASTER_WGSL` and
  `MATERIAL_GBUFFER_WGSL` changed), so cooked PSO payloads must be cooked again.
- GEOM-26 (shadows and the visibility buffer).
- A shadow view over the foliage block still crashes lavapipe. The cause was not found here, and
  the ignored test stays ignored (GEOM-27 found and worked around it; the test runs).
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check:
- (Delegated, Decision Maker, 2026-11-28: carried to VER-23, reviews/done-sweep/batch30-ruling.md P1 (addendum).) Watch the cross-fade on real GPU hardware with TAA on: a fixed screen door can shimmer under
  TAA jitter. Check whether 8 m suits real content.
- (Delegated, Decision Maker, 2026-11-28: carried to VER-23, reviews/done-sweep/batch30-ruling.md P1 (addendum).) A run of `tests/impostor.rs` on real GPU hardware. No golden is added.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 19; carry: the cross-fade under TAA and the real-GPU run to VER-23 (P1, addendum); record `reviews/done-sweep/GEOM-25.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### GEOM-26 Cross-fade in shadow views and the visibility buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | GEOM-25 | done |

**Goal.** The mesh and impostor cross-fade (GEOM-25) wherever GEOM-25 kept the hard switch: an
instance in its fade band casts a shadow split between its mesh and its impostor by the same
screen door, and under the `visbuffer` pipeline its mesh's records leave the impostor's pixels,
so neither a shadow nor a `visbuffer` frame pops at the impostor distance. Casters outside the
band keep their depth-only pipelines and the id raster its records, so they keep early depth.

**Read first.** Module spec: Imposters. GEOM-24 and GEOM-25 above (Steps and Built paragraphs),
GEOM-13 and GEOM-19 (records, the meshlet cull's hand-over). `euc_geometry/src/culling.rs`
(`CULL_MAIN_WGSL`, `band_fade`, `write_clusters`, the bins and `DEBUG_DRAW_BINS`, `build`'s eye
and band), `meshlet.rs` (`MESHLET_CULL_WGSL`, its `CullParams`), `visbuffer.rs`
(`VIS_RASTER_WGSL`), `instancing.rs` (the batcher's bins and draw count), `impostor.rs`
(`faded_out`); `euc_renderer/src/deferred.rs` (`ScenePipelines::shadow`, `SceneDraw`, the shadow
branch of `build`), `shaders.rs` (`GBUFFER_WGSL`, `VIS_FETCH_WGSL`'s `vis_cluster`), `vis.rs`
(`VisCluster`), `graph.rs`. REND-32 and REND-34 (`docs/game-engine/build/rendering/renderer-core.md`):
`SCENE_WGSL`'s accessors and the scene's 7 storage buffers.

**Change.**
- `euc_renderer/src/shaders.rs`: `fs_shadow_fade` in `GBUFFER_WGSL`.
- `euc_renderer/src/deferred.rs`: `ScenePipelines::shadow_fade`, `SHADOW_FADE_BINS`,
  `SceneDraw::record_fading`; the shadow pass draws the fading bins after the rest.
- `euc_renderer/src/graph.rs`: `RenderGraph::buffer_desc` and `PassBuilder::buffer_desc`, so a
  pass sees how many bins culling made.
- `euc_renderer/src/vis.rs`: `VisCluster::fade` in bits 12 to 15 of word 3.
- `euc_geometry/src/culling.rs`: the band in shadow views and in the `visbuffer` variant, the
  fading bins of shadow views, the share in the records.
- `euc_geometry/src/meshlet.rs`: the band in the meshlet cull's parameters and records.
- `euc_geometry/src/visbuffer.rs`: the id raster drops the impostor's pixels.
- `euc_geometry/src/instancing.rs`: the batcher counts the draws of the bins it is told to.
- `euc_geometry/tests/impostor.rs`, `tests/visbuffer.rs`: the tests below.

**API.**

```rust
// euc_renderer::deferred
/// Bins after `DRAW_BINS` that a shadow view's cull fills with the draws of instances in their
/// cross-fade band: `DRAW_BINS` static, `DRAW_BINS + 1` skinned.
pub const SHADOW_FADE_BINS: u32 = 2;
pub struct ScenePipelines { /* + */ pub shadow_fade: BinPipelines }
impl SceneDraw { pub fn record_fading(&self, ctx: &mut PassContext<'_>, pipelines: BinPipelines); }
// euc_renderer::graph
impl RenderGraph { pub fn buffer_desc(&self, buffer: GraphBuffer) -> Option<GraphBufferDesc>; }
impl PassBuilder<'_> { pub fn buffer_desc(&self, buffer: GraphBuffer) -> Option<GraphBufferDesc>; }
// euc_renderer::vis
pub struct VisCluster { /* + */ pub fade: u32 } // word 3 bits 12..16; 0 outside a band
```

**Steps.**
1. Shadow views measure the band from the frame's first main perspective view (GEOM-24's eye)
   with `geo.imposter_fade_m`, so a shadow view gives an instance the share its main view gives.
   A fading instance is handed over with its share (as in GEOM-25) and its mesh's draw goes to
   bin `DRAW_BINS + skinned`, not its own bin: shadow pipelines neither cull nor read the
   winding, so two bins hold every fading draw. A shadow view sizes its lists for
   `DRAW_BINS + SHADOW_FADE_BINS` bins only when it hands over with a band above 0.
2. `fs_shadow_fade` drops the impostor's texels (`mesh_faded_out`) and writes nothing else;
   `ScenePipelines::shadow_fade` is the shadow pipelines (same bias) with it. The renderer's
   shadow pass draws bins 0 to 7 with `shadow`, as before, then the fading bins with
   `shadow_fade` when the lists hold them (`record_fading` reads the counts buffer's size
   through `buffer_desc`). The impostor's shadow stage already drops by the share.
3. `visbuffer`: the instance cull keeps GEOM-25's band in main views with records; a fading
   instance's records carry its share in bits 12 to 15 of word 3 (`VisCluster::fade`), which
   `vis_cluster` and `from_words` already mask out of the triangle count and source. The
   meshlet cull gets the band in its parameters: a meshlet instance in the band writes its
   records with the share, one past it none (GEOM-24). The late pass never sees a fading
   instance (it is tested once, GEOM-25).
4. The id raster reads the share from the record in its vertex stage and drops the impostor's
   pixels in `fs_vis`.
5. The batcher counts the draws of the bins it is given (`count_draws` becomes a bin count), so a
   shadow view's draw count includes its fading draws and the debug view's culled bins stay out.
6. No storage buffer is added: the visbuffer cull stays at 17, the plain cull at 14.

**Tests** (lavapipe; numbers, no goldens).
- `tests/impostor.rs` `shadows_cross_fade_over_the_band`: the row of slabs with an 8 m band in a
  shadow view with the main view: meshes and impostors exactly as the main view's twin says,
  the band's in both. Then GEOM-25's large slab 1, 4 and 7 m into the band, in a shadow view:
  every texel both its mesh's shadow alone and its impostor's alone cover is covered, each
  texel holds exactly one of the two depths, and the mesh's share of the texels where they
  differ is `1 - fade / 16` within 0.08, falling across the band. Outside the band the depth
  is bit for bit the mesh's alone (before it) or the impostor's alone (past it), and with the
  band at 0 one metre past the distance it is bit for bit the impostor's alone.
- `tests/impostor.rs` `the_visibility_buffer_cross_fades_over_the_band`: GEOM-25's slab test
  under `visbuffer`: no gap, the mesh's share within 0.08, the slab's records carry the share;
  with the band at 0 they carry none and the counts are GEOM-24's.
- `tests/visbuffer.rs` `a_meshlet_instance_in_the_band_writes_records_with_its_share`: in the
  band, records with the share and one impostor in the stats; past it, no records.
- Unit: `VisCluster` words round-trip with a share; the storage buffer counts stay 14 and 17.
- Every GEOM-22 to GEOM-25 test passes unchanged.

**Settings.** None new. `geo.imposter_fade_m` now also sets the band of shadow views and of
`visbuffer`.

**Done when.** `cargo test -p euc_geometry -p euc_renderer -p euc_materials`,
`cargo test -p euc_terrain_render -p euc_world_render`, `cargo run -p xtask -- ci`.

**Review.** Casters outside the band draw with the depth-only pipelines as before; no texel or
pixel of a fading instance is drawn by both paths or by neither; no storage buffer added; no
material module's text changes.

**Built (review).** As the Steps above. Measured on lavapipe: in a shadow view with the main
view, the row of slabs with an 8 m band draws 12 meshes and 15 impostors with 3 in both, exactly
the main view's twin, in 2 batched draws (the solid meshes and the fading ones); at band 0 it
draws 9, 15 and 1. GEOM-25's large slab under a slanted light, 1, 4 and 7 m into the band (fade
2, 8 and 14): no gap on any of the 2,682 texels both shadows alone cover, every texel holds
exactly the mesh's or the impostor's depth, and the mesh keeps 0.876, 0.500 and 0.125 of them
against 0.875, 0.500 and 0.125 wanted. Before the band the shadow is the mesh's bit for bit, past
it and at band 0 the impostor's. Under `visbuffer` the same slab leaves no gap on 782 to 1,106
pixels, the mesh keeps 0.875, 0.498 and 0.123, its records carry the share, and at band 0 the
image is the impostor's alone, byte for byte.
- Provisional on: GEOM-25 (done), and through it GEOM-24 (done).
- **Two fading bins, not eight, and only where needed.** Shadow pipelines neither cull nor read
  the winding, so a shadow view's fading draws need only static and skinned bins. They follow
  the eight in the same lists, which a shadow view sizes for ten bins only when it hands over
  with a band (a quarter more list memory then); the debug view's culled bins never meet them,
  since shadow views do not list culled instances. Only the fading draws use the pipeline with a
  fragment stage, so every other caster keeps early depth. The renderer learns that the lists hold
  the fading bins from the counts buffer's size (`buffer_desc`, new on the graph and the pass
  builder), so no flag crosses the crate boundary.
- **The share rides in word 3 of the record** (bits 12 to 15, reserved until now), which
  `VIS_FETCH_WGSL`'s `vis_cluster` and `VisCluster::from_words` already masked off the triangle
  count and source. The id raster reads it in its vertex stage. No storage buffer, no record
  size, no material module text and no material hash changes. `VIS_FETCH_WGSL` is not touched.
- **One band rule for both culls** (`BAND_WGSL`'s `band_share`), so the meshlet cull's records
  and the instance cull's hand-over give an instance the same share. The meshlet cull's uniform
  grew from 32 to 48 bytes for the band. Both culls read the band before any lane returns
  (GEOM-27's rule).
- **The batcher counts the bins it is told to** (`BatchRun::count_draws` is now a bin count), so
  a shadow view's draw count includes its fading draw.
- **Discard in the id raster.** The id raster's fragment stage now has a `discard` that only
  fading records take, as the G-buffer raster has had since GEOM-25. On hardware that turns off
  early depth writes for a shader that may discard, the whole id raster pays for it. Groups of
  their own for fading records would avoid that but need three more record groups and draws, a
  second set of regions and clamps. Measure first (person check).
- **The masked shadow stage is unchanged.** The materials' alpha-tested shadow stage draws only
  lighting's CPU caster lists, which never hand over to impostors, so no fading entry reaches it.
  Changing its text would change every masked material's hash for nothing a frame shows.
- **GEOM-24's meshlet test pins the band to 0**: it tests the hard switch, which `visbuffer` no
  longer uses by default. `a_meshlet_instance_in_the_band_writes_records_with_its_share` tests
  the band.
- **The storage buffer count stays.** The `visbuffer` cull binds 17 (7 scene, 10 its own), one
  over D3D12 tiers 1 and 2. No cheap way down was found: each of its ten has its own owner and
  lifetime (graph lists, per-view stats, the record space, the meshlet bits, the cull data, the
  hand-over); merging the meshlet bits into the cull data buffer is the likeliest, a change to
  two owners' write paths.

Still open:
- Lighting's own shadow maps (cascades, spot and point maps) cull casters on the CPU and draw
  every caster's mesh; they never switch to impostors, so neither the switch nor the fade
  reaches them. That is lighting's caster path, not this WP's (LGT-19: the same switch and
  fade on lighting's CPU caster path; review).
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check:
- (Delegated, Decision Maker, 2026-11-29: carried to VER-20, reviews/done-sweep/batch31-ruling.md P2.) Measure the id raster with and without the fade's `discard` on real GPU hardware; if it costs,
  fading records get groups of their own.
- (Delegated, Decision Maker, 2026-11-29: carried to VER-23, reviews/done-sweep/batch31-ruling.md P1.) Watch a fading caster's shadow on real GPU hardware with TAA and shadow filtering: the screen
  door is in shadow texels, so PCF blurs it into a partial shadow, which is the intent.
- (Delegated, Decision Maker, 2026-11-29: carried to VER-23, reviews/done-sweep/batch31-ruling.md P1.) A run of `tests/impostor.rs` and `tests/visbuffer.rs` on real GPU hardware. No golden is added.

**Spec.** [geometry.md](../../modules/rendering/geometry.md) (Imposters).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 2; carries: the `discard` cost to VER-20 (P2), the look and the real-GPU tests to VER-23 (P1); record `reviews/done-sweep/GEOM-26.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### GEOM-27 A shadow view over the foliage block no longer crashes lavapipe

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | GEOM-24 | done |

**Goal.** `euc_terrain_render`'s `far_trees_cast_their_impostors_shadow` runs in CI. GEOM-24
found that a shadow view over TERR-18's foliage block segfaults lavapipe inside its compiled
shader code, on `main`, with impostors off too, and ignored the test. Find whether the engine or
lavapipe is at fault, and fix or work around it.

**Read first.** Module spec: Culling. GEOM-24's Built paragraph. `euc_geometry/src/culling.rs`
(`CULL_MAIN_WGSL`); `euc_renderer/src/shaders.rs` (`ViewUniforms`).

**Evidence.** Under gdb on lavapipe (Mesa 25.2.8, llvmpipe with AVX-512, 8 lanes), four
compute threads stop at one instruction of a JIT-compiled shader: `cmpl $0x54, 0x8(%rax)` with
`rax = 0`, followed by a load of the float at byte `0x14c` of the descriptor's buffer and a test
`> 0.0`. Byte 332 of `ViewUniforms` is `camera_pos.w`, and the only compute read of it tested
`> 0.0` that a shadow view reaches is the instance cull's
`(params.flags & FLAG_SHADOW) == 0u && u_view.camera_pos.w > 0.0`. The code picks one lane's
descriptor pointer from an 8-entry array on the stack: the first active lane, or lane 0 when the
execution mask is empty. Here the mask was empty (`k0 = 0`: every lane failed `FLAG_SHADOW` or
had returned) and lanes 0 to 2 held null pointers (inactive when the array was filled), so it
dereferenced null. A WGSL program cannot do this: the load is in a branch no invocation takes,
of a uniform that is bound and in range. **The fault is lavapipe's**: llvmpipe runs a branch body
with an empty mask and scalarises a uniform load there without a guard. It needs a group with
lanes 0 to 2 inactive at the load of the descriptor and the rest inactive at the branch, which
the block's many hidden, non-casting and frustum-culled instances give and small scenes do not.

**Change.** `CULL_MAIN_WGSL`'s `cull` reads `u_view.camera_pos` once before any lane returns and
tests the main-view condition with `&` instead of `&&`, so no uniform load sits in a branch no
lane may take. Same results on every adapter. The ignored test is un-ignored.

**Tests.** `far_trees_cast_their_impostors_shadow` (lavapipe; numbers): passes, 2,792 meshes and
547 impostors from the shadow view, each exactly as the CPU twin says.

**Done when.** The test runs un-ignored and CI passes.

**Built.** As above.
- Provisional on: GEOM-24 (done).
- **A workaround in the engine, not a wait for Mesa**, as for the HZB's one-level-per-branch
  loads: CI renders on lavapipe, so a shader it cannot run is a test that never runs. The change
  costs one uniform read per invocation that the shader did anyway in main views.
- **Only the observed site.** Reverting the first attempt (a `select` in `pick_lod`) left the test
  passing, so `pick_lod` is unchanged. Other uniform loads under a branch every lane of a group
  can skip may meet the same lavapipe bug; each would show as a segfault in JIT code and take the
  same fix.

Still open:
- Report the llvmpipe bug upstream (Mesa) with a small reproducer; this WP did not build one.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check:
- (Carried to VER-23, batch39-ruling-a.md P1.) Run `far_trees_cast_their_impostors_shadow` on real GPU hardware.

**Spec.** [geometry.md](../../modules/rendering/geometry.md) (Culling).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-a.md` row 2; record `reviews/done-sweep/GEOM-27.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`. Carried to VER-23: see its Person-check lines.

### GEOM-34 Impostor shadows of thin casters keep their area

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | GEOM-22 | todo |

**Scope.** Filed by `reviews/p5/next-wp-after-char31-ruling.md` (R14) for CHAR-30. A crowd
impostor about 0.5 m wide in lighting's sun cascade (one cascade over 120 m, 60° camera) casts
a shadow smaller than its mesh's by a steady fraction, not by a fixed rim:

| Cascade texels | Body mean (texels) | Per-frame ratio | Impostor mean / body |
|---|---|---|---|
| 2048 | 35.3 | 0.708 to 1.133 | 0.738 |
| 4096 | 142.0 | 0.768 to 1.056 | 0.784 |

The only bounds that cover this case are lighting's IoU > 0.95 above 1,000 mesh texels and
CHAR-25's IoU ≥ 0.85, and neither rules out a shrink this size.

First locate it, with the same posed tube and bake (`local/char-30-wip`,
`euc_client/tests/crowd_impostor_shadows.rs`), in geometry's and lighting's own paths: a group
placement cast through `GroupCasters`, and a GPU scene instance past its impostor distance
through `CasterSwitch`, in a renderer shadow view and in lighting's cascade, at 2048 and 4096,
against the mesh. Then:
- **If geometry's paths reproduce it**, fix it in the shadow path only: the level choice in
  shadow views, the three-frame blend or the coverage test in `fs_impostor_shadow`. G-buffer
  frames stay bit-identical. A shadow golden that moves (HLOD, terrain, foliage) is Human
  review, so stop and report it.
- **If they do not**, the cause is the crowd's placement. Report it, and file a CHAR WP instead.

Gate: at 4096 texels a thin impostor's cascade coverage averages within [0.8, 1.25] of its
mesh's, the existing GEOM-22 and LGT-19 tests pass, and CHAR-30's walk can then pass its R3.

**Spec.** [geometry.md](../../modules/rendering/geometry.md) (Imposters).
