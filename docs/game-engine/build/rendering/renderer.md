# Renderer build spec (`euc_renderer`)

| | |
|---|---|
| Module spec | [rendering/renderer.md](../../modules/rendering/renderer.md) |
| Crates | `euc_renderer` (L3); `euc_renderer_vt` (L3, virtual texturing core, REND-04) |
| Level now | v1 partial: render graph, GPU scene, deferred path, pixel canvas |
| Next level | v1 complete (M1 and P3a), v2 for the streaming world (P4), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 9,958 lines, 48 tests. `graph.rs` (ordering, culling, hazards, transient aliasing, split barriers,
  heap limit), `view.rs` (reverse-Z, `ViewUniforms`), `scene.rs` (`GpuScene` with delta uploads),
  `mesh.rs` (`MeshPool`, discrete LODs), `feature.rs` (`RenderFeature` with `uses` and
  `order_features`), `deferred.rs`, `canvas/` (`Canvas2dFeature`, `BitmapFont`), `preview.rs`
  (CPU `draw_mesh` for the studio), `math.rs` (its own `Mat4` and quaternion helpers).
- Extraction copies into an owned `RenderWorld` (`render_world.rs`, REND-03); `prepare` and
  `build` read only that, so the `World` can move on or be dropped before the frame renders.
- `CompiledGraph::execute_parallel` (REND-02): runs of passes record into separate command lists
  on kernel jobs and submit in graph order; `r.graph.parallel_record` is live.
- `texture.rs` (`upload_cooked_texture`, APIPE-01): cooked BC7, BC5, RGBA16F and RGBA8 mips go to
  the GPU as they are, decoded on the CPU only without BC support.
- The visibility-buffer contract and the shared test scene (MAT-03).
- Mirrored instances (REND-13): `FLAG_MIRRORED` from the transform's determinant, four draw bins
  (static and skinned, each upright and mirrored) with clockwise-front pipeline variants, and the
  resolve's front-facing corrected for mirrored instances.
- Translucency (REND-07): `translucency.rs` with `TranslucencyFeature` at `Translucency`, a CPU
  cull and back-to-front sort per view, `MATERIAL_FLAG_TRANSLUCENT`, `TranslucentDraw` and the
  default translucent pipelines, and `ForwardLight`, the sun and sky forward passes are lit by.
- Forward lighting v2 (LGT-14, done): `forward_light.rs`, the forward-lighting contract
  (six `forward.*` graph names, `ForwardViewLight`, `ForwardLocalLight`, group 2 bindings 2..=9,
  `ForwardLightReads` with fallbacks from `GpuScene::forward_bindings`) and its CPU twin.
- GPU scene deltas fill the RHI staging ring in place (`Device::write_buffer_with`); `FrameReport::staging`
  carries the ring's stats (RHI-06).
- The `visbuffer` pipeline (REND-06, done): `visbuffer.rs` with `VisBufferFeature`, the id raster,
  GPU tile classification and the default material's resolve; `classify_tiles` is its CPU twin.
  A feature that creates `vis.ids` produces the ids instead, and the renderer classifies them;
  geometry's culling does, with culled instances and meshlets (GEOM-13, done).
- Two-sided default materials (REND-16, done): `DRAW_BINS` is 8, bins 4 to 7 cull nothing,
  and default translucent two-sided materials draw their back faces first.
- Compact static instances and origin moves (REND-10, done): `static_instance.rs` with the
  32-byte `StaticInstance` and `STATIC_EXPAND_WGSL`; `GpuScene` static cells, `spawn_static`,
  a per-cell offset table, `origin_revision` and `last_rebase`. A move of the origin rewrites
  one entry per cell and expands on the GPU.
- Translucency queue (REND-14, review): features submit per-object items to a per-view queue
  that `renderer.translucency` orders and records in one pass; glass is its first source.
- Virtual texturing core (REND-04, review): `euc_renderer_vt`, with a test material.
- Virtual textures in the render graph and materials (REND-39, review): `VirtualTextureFeature`,
  virtual texture parameters and `material.virtual_texture_sample` in group 3, and feedback
  from the visibility buffer's resolve into a storage buffer read in the frame's list.
- The `vt_residency` debug view and `vt.*` frame report rows (REND-45, review): virtual texture
  materials' debug variant classifies each sample, the feature draws the classes over the
  renderer's grey, and features that report counters have rows in `FrameReport::counters`.
- Anisotropic filtering of virtual textures (REND-41, review): `vt_footprint` and
  `vt_sample_footprint` take up to `r.vt.anisotropy` taps along the major axis, each through
  the page table, at the minor axis's level; feedback asks for that level.
- Runtime virtual textures and the stamp queue (REND-44, done): `create_runtime` with a
  `VtPageProducer` that draws missing pages into the slots the system assigns, in the frame's
  graph at `PreDepth`; `invalidate` redraws a region in place; `stamp` hands persistent marks
  to the producers whose area they land on.
- Compressed virtual texture pages (REND-40, review): pages cook to BC7, BC5, BC6H or RGBA16F
  (`MVTX` version 2) and stream into an atlas of that format, one per format in one feature; a
  device without BC transcodes each page as it lands.
- **Missing:** `forward3d`, particles in the translucency queue (VFX-26), async compute, shaders
  reading compact instances in place, the cluster IDs debug view, the `render.*` agent surface, tangents on skinned vertices, the game
  client handing the renderer the kernel's job pool and world partition's origin. Settings: 16 keys, 10 live.

## Work packages

### REND-01 Use `euc_math` matrices

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | MATH-01 | done |

**Goal.** The renderer, and every feature crate that uses `euc_renderer::math`, use `euc_math`'s
`Mat4` and quaternion functions; `src/math.rs` keeps only renderer-specific helpers
(`look_rotation`, reverse-Z projection).

**Read first.** `src/math.rs`; MATH-01's PR, which lists call sites.

**Steps.** Re-export `euc_math::Mat4` from `euc_renderer::math` for one release so game code keeps
compiling; switch every engine crate; delete the duplicate types.

**Tests.** Existing renderer, lighting, post and VFX GPU tests pass unchanged; a test that
`view_projection` matches the old implementation within 1e-6 on fixed inputs.

**Done when.** `cargo test --workspace`; `cargo run -p xtask -- ci`.

**Review.** No change in rendered goldens.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B4 (sample, passed); record `reviews/done-sweep/REND-01.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### REND-02 Record passes in parallel

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | KERN-03 | done |

**Goal.** Independent passes record into separate command lists on kernel jobs and submit in graph
order, cutting render-thread CPU time on scenes with many passes.

**Read first.** `src/graph.rs` execution; `euc_rhi::CommandList`; KERN-03 `scope`.

**Tests.** `parallel_record_matches_serial` (byte-identical capture of a 12-pass test graph);
`record_order_is_graph_order`.

**Settings.** A `r.graph.parallel_record` toggle (add it to `renderer.settings.ron`, live).

**Done when.** `cargo test -p euc_renderer`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Submission order never depends on job timing.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B7; record `reviews/done-sweep/REND-02.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### REND-03 Extract into an owned render world

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | ECS-03 | done |

**Goal.** Extraction copies what the frame needs out of the ECS into an owned `RenderWorld`, and
everything after extraction reads only that, so the kernel can simulate frame N+1 while frame N
renders (KERN-12).

**Read first.** `src/feature.rs` (`extract`, `prepare`, `build`); module spec Extraction section.

**API.** `pub struct RenderWorld { /* per-feature typed slots */ }` with
`insert<T: Send + 'static>` and `get<T>`; `RenderFeature::extract(&mut self, world: &World, out: &mut RenderWorld)`;
`prepare` and `build` lose access to `World`. Keep a deprecated adapter for one release.

**Tests.** `prepare_runs_without_world` (drop the `World` after extract, then render a frame);
deferred and canvas goldens unchanged.

**Done when.** `cargo test -p euc_renderer -p euc_lighting -p euc_char_render -p euc_vfx`;
`cargo run -p xtask -- ci`.

**Review.** Extraction is the only place a feature reads the ECS.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-b.md` B10 to B14 (doubled sample, passed); record `reviews/done-sweep/REND-03.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### REND-05 Tangents on skinned vertices

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Goal.** Skinned meshes carry tangents, skinned with the normal, so character normal maps use the
mesh frame instead of screen derivatives.

**Tests.** `skinned_tangent_follows_rotation`; a character golden with a normal map.

**Done when.** `cargo test -p euc_renderer -p euc_char_render -p euc_materials`; `cargo run -p xtask -- ci`.

**Note (2026-10-24).** `skinned_tangent_follows_rotation` is in euc_materials' GPU tests, and
geometry's compute skinning checks its skinned tangents against `skin_tangent` and
`skin_tangent_dq`. The character golden with a normal map is not added: goldens are protected,
so it waits on a person. Character rendering's own draw has no normal maps yet; its deformed
vertices carry the tangent for when it does.

**Review.** Old skinned mesh data without tangents still loads.

Still open:
- Carried to CHAR-16 (delegated review, Decision Maker, 2026-11-20): approval into `goldens` (a protected area; `qa-lead` owns it) of the character
  golden with a normal map that Tests asks for. The golden does not exist yet and cannot until
  character rendering's draw uses normal maps; making it is agent work, and approving it is this
  check. Under Ollie's delegation, a delegated reviewer can give the approval. Passing is a recorded
  approval naming the golden.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-b.md` B5, with its goldens check already carried to CHAR-16; record `reviews/done-sweep/REND-05.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### REND-06 Visibility buffer and material binning

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | XL | REND-03, GEOM-02, MAT-03, REND-13 | done |

**Goal.** The `visbuffer` pipeline: geometry writes instance and triangle ids, a classify pass bins
pixels by material, and each bin resolves into the G-buffer; `r.pipeline = visbuffer` stops falling
back to `deferred`.

**Read first.** Module spec visibility-buffer section; geometry and materials specs' sections on
binning.

**Steps.** 1. Id target and the classify pass with one material. 2. Bins with indirect draws over 8×8
tiles (`euc_renderer::vis`). 3. Derivatives for texture sampling from barycentrics. 4. Deferred stays a fallback.

**Tests.** Goldens match the deferred path within FLIP ≤ 0.01 on the test scenes; a 64-material
binning test.

**Done when.** `cargo test -p euc_renderer -p euc_geometry -p euc_materials`; `cargo run -p xtask -- ci`.

**Review.** Co-developed with GEOM-02 and MAT-03 against one shared test scene.

**Built.** `visbuffer.rs`: `PipelineKind::VisBuffer` adds `VisBufferFeature` to the deferred
features. The id raster (`renderer.vis_raster`, at `MaterialClassify`, after characters' G-buffer
passes) draws every visible instance an id raster draws at LOD 0 in one-sided, mirrored and
two-sided groups; `renderer.vis_classify` bins 8 × 8 tiles per material in three compute dispatches,
with an extra bin of the tiles that hold a default material; `renderer.vis_resolve` writes the
default material's G-buffer from that bin with the raster's own `GBUFFER_PIXEL_WGSL`. Materials
resolve their bins (MAT-03) and turn the resolve on while the pipeline runs; their resolve already
takes texture derivatives from the barycentrics (step 3), and default materials sample no
textures. The deferred G-buffer pass only clears under `visbuffer`; without `gpu_driven` it draws
as before (step 4). Tests: `tests/visbuffer.rs` matches the deferred frame on the shared test scene
(ids, depth, albedo, normals and motion within rounding, FLIP mean ≤ 0.01; lavapipe measures 0
differing ids and FLIP 6e-6) and bins 64 materials exactly as `classify_tiles`;
`euc_materials/tests/visbuffer.rs` runs graph and default materials through the real pipeline
against the raster G-buffer, with the shading-model word bit for bit. Bins are indexed up to
`GpuScene::material_slots`, so removed materials keep the others in place. When another feature
declares it creates `vis.ids` (geometry's meshlet raster), `visbuffer_active` is false for every
feature (`BuildContext::creates`) and the deferred raster draws; GEOM-13 replaced that with the
producer contract, where such a feature draws the ids and this one classifies them. Follow-ups from the review
(`reviews/rend06-pr222-review.md`): GEOM-13 (culled and meshlet clusters into the visibility
buffer) and REND-16 (two-sided default materials on deferred).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch9-ruling-b.md` B6 (doubled sample, passed), with the module spec's `material_slots` name corrected; the removed `visbuffer_turns_off_for_every_feature_when_another_makes_the_ids` is succeeded by `visbuffer_classifies_the_ids_another_feature_produces` and `a_feature_that_declares_the_ids_but_makes_none_leaves_the_raster_on` (`tests/visbuffer.rs`:248, :275); record `reviews/done-sweep/REND-06.md`, on `main` 144e6e2c (`ci-logs/kern03-unwind-ci-cff5ffe.log`, #513's merged head cff5ffed, whose engine and verify trees equal main's, "ci ok"). Every dependency is `done`.

### REND-07 Translucency and the forward pass

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | REND-13 | done |

**Goal.** A forward pass at the translucent insertion point draws translucent materials sorted back to
front after lighting, so glass and the translucent domain draw, plus a small euc_lighting change:
lighting writes its sun and sky into `ForwardLight` and skips translucent shadow casters.

**Tests.** `translucent_sorted_back_to_front`; a golden with glass over a lit scene.

**Done when.** `cargo test -p euc_renderer -p euc_materials -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** Opaque passes unchanged. Design in `reviews/rend07-translucency-forward.md`, scope in
`reviews/rend07-scope-decisions.md`.

**Built.** `TranslucencyFeature` (`renderer.translucency`, `src/translucency.rs`) modifies
`scene.hdr` at `Translucency` after the deferred path: per view it culls and sorts the translucent
instances on the CPU by distance, then `InstanceId` (`order`), merges adjacent one-sided draws of
one mesh and pipeline (`runs`), draws two-sided ones back faces first, and blends premultiplied
with a read-only depth test against `gbuffer.depth`. `MATERIAL_FLAG_TRANSLUCENT` (32) drops an
instance from the G-buffer, depth and shadow pipelines (`vs_*_opaque`, `drop_feature_drawn`).
Materials register `TranslucentDraw`s on the `GpuScene`; an instance without one draws with the
default translucent pipelines from its `MaterialParams`. `ForwardLight` (directional lights and the
sky's two radiances, `FORWARD_LIGHT_WGSL`, group 2 binding 2 of `translucent_layout_desc`, bindings
3 and up reserved) is written by the deferred feature and then by lighting; `TRANSLUCENT_WGSL` and
its CPU twin `translucency::twin` shade it. Glass draws before particles, by feature order. Limits:
sun and sky only, unshadowed; no fog, motion or reactive mask; translucent instances cast no
shadows; LOD 0; a CPU scan per view. Tests in `tests/translucency.rs`, materials'
`tests/translucent.rs`, and lighting's `forward_light_follows_the_lighting_sun_and_sky`,
`forward_brdf_matches_brdf_cos` and `translucent_casters_leave_shadow_maps_unchanged`.

Accepted deviations (delegated review, `reviews/done-sweep/conformance-ruling-3.md` C2 to C5):
- `translucent_sorted_back_to_front` puts its cameras at z = 0.8 and −2.8, not 2.0 and −4.0. This was not reported in #156. The floor, threshold and tolerance are the design's.
- `two_sided_translucent_draws_back_faces_first` turns its cube 45° about y.
- `translucent_options_add_no_permutations` compares counts with the plain translucent material's.
- The feature-order test in `tests/deferred.rs` lists `renderer.translucency`.
- `order_is_far_to_near_with_id_ties` takes its ids from a GPU scene, so it runs only with an adapter.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/conformance-ruling-3.md` C1 to C7, with REND-30 filed; conformance record `reviews/done-sweep/REND-07.md` against `reviews/rend07-translucency-forward.md` and `reviews/rend07-scope-decisions.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### REND-08 Debug views, graph dump and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | DIAG-05 | done |

**Goal.** Remaining debug views (wireframe, mip level, GPU timings overlay), a graph dump, and
`render.*` tools (capture a view, list passes and timings, set a debug view) with contract tests.

**Done when.** `cargo test -p euc_renderer -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Tools are read-only except debug view selection.

**Implementer notes.** Non-blocking timings needed `Device::read_timestamps_async` in `euc_rhi`, a protected path. The graph dump lists barriers per pass, not as one top-level list. `r.debug_view` stays without `live: true`: the renderer takes `DebugView` from code and the agent tool, not from settings. While pass timing is on, frames record on one encoder and parallel recording is skipped. After review: `read_timestamps_async` takes `(pool, first, count)` like the blocking read and returns nanoseconds through `TimestampReadback`, with one tick decoder in `euc_rhi`; the renderer keeps one timestamp pool across frames and frees it on drop; the `render_*` tools cache the adapter's caps for the debug view tools and make a device per rendering call, since `Renderer` and `GpuScene` do not free their GPU resources on drop (a follow-up for a later WP).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-rhi.md` (MARK WITH FILING): `euc_rhi` signed off in `reviews/rend08-async-timestamps-review.md` (:35; recheck APPROVED :44); filing: REND-52 (F1; REND-50 was taken on main); record `reviews/done-sweep/REND-08.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### REND-04 Virtual texturing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | REND-06, IO-02 | done |

**Goal.** The core of virtual texturing in a new crate, `euc_renderer_vt`. A large texture is
cooked into 128-texel pages with 4-texel borders. The GPU draws from a physical page atlas
through a mip-chained indirection texture (the page table). A low-resolution feedback pass
writes the pages and mips each pixel wants, and the CPU reads it back a few frames later
without waiting. It ranks the missing pages and streams them through `euc_io`. As pages
arrive they go into atlas slots, evicting the least recently used. A page that is not resident
samples from its nearest resident ancestor mip, so a miss is never a stall and never more than
a mip change. One consumer is wired: a test material that draws a plane with the virtual
texture, with its own colour and feedback passes. The rest of the outline (render graph and
material binding, compressed pages, runtime-composed pages, gameplay prefetch, the gate on
reference hardware) is split into REND-39 to REND-44.

**Read first.** Module spec: What to build item 15, "Virtual texturing", "Frame flow"
(feedback from frame N−2), "Memory" (VT physical caches ≤ 1.5 GB), the `VirtualTexture` API
sketch, the cooked format row, the `r.vt.*` cvars, the three VT budget rows, invariants 4
(no main-thread waits on the GPU) and 5 (rendering never blocks on streaming). Io-streaming:
`IoRequest`, `IoSource::AssetRange`, `IoPriority`, `Deadline`, `StreamCategory::Textures`,
`RequestHandle` (`status`, `take_bytes`, `cancel`), `Io::inline` (IO-16) and the
`SimulatedDevice` model (IO-07's read queue sits behind `Io` and needs nothing here). RHI:
`Device::write_texture`, `CommandEncoder::copy_texture_to_buffer` and `read_buffer` (a
readback in the frame's own list), `Readback::try_take`, `Format::R32Uint` and `Rg32Uint`,
`BindingType::TEXTURE_2D_UINT`. Renderer: `texture.rs` (how cooked textures bind today) and
REND-06 (materials resolve with derivatives from barycentrics, which is where REND-39 will
call the sampling function). Terrain: `euc_terrain_render/src/layers.rs` (terrain samples its
layer textures directly; it is not changed here, its virtual texture is TERR-06).

**Change.** New crate `crates/rendering/euc_renderer_vt` (L3, client side, `unsafe` forbidden),
its row in `engine/layers.ron` (protected: a Person check), its member and workspace entries in
`engine/Cargo.toml`. It depends on `euc_rhi`, `euc_io`, `euc_asset_db` and `euc_kernel`, all
lower layers, so it needs no same-layer peer edge. No other crate changes: no existing shader,
pipeline or material hash changes. Settings: `r.vt.feedback_scale` and `r.vt.atlas_size` become
live; `r.vt.page_size`, `r.vt.max_uploads_per_frame` and `r.vt.max_requests_in_flight` are
new and live.

**API.**

```rust
// Layout and keys
pub const VT_BORDER: u32 = 4;
pub const VT_MAX_MIPS: u8 = 15;
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct VirtualTextureId(pub u32);
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PageKey { pub vt: VirtualTextureId, pub mip: u8, pub y: u16, pub x: u16 }
pub struct VtLayout { pub width: u32, pub height: u32, pub page_texels: u32, pub border: u32 }
impl VtLayout {
    pub fn new(width: u32, height: u32, page_texels: u32, border: u32) -> Result<Self, VtError>;
    pub fn mips(&self) -> u8;
    pub fn mip_size(&self, mip: u8) -> (u32, u32);
    pub fn pages(&self, mip: u8) -> (u32, u32);
    pub fn page_count(&self) -> u32;
    pub fn slot_texels(&self) -> u32;
}

// Cooked format (`MVTX`) and the cook
pub enum VtPageFormat { Rgba8Unorm, Rgba8Srgb }
pub enum VtAddress { Clamp, Wrap }
pub struct VtHeader { pub layout: VtLayout, pub format: VtPageFormat, pub address: VtAddress,
    pub fallback: [u8; 4], pub total_bytes: u64 }
pub struct VtIndex { pub header: VtHeader, /* page ranges */ }
impl VtIndex {
    pub const HEADER_BYTES: usize = 40;
    pub fn prefix_len(header: &[u8]) -> Result<u64, VtError>;   // header + index
    pub fn decode(prefix: &[u8]) -> Result<Self, VtError>;      // never panics
    pub fn page_range(&self, mip: u8, x: u32, y: u32) -> Option<(u64, u32)>;
}
pub struct VtCookDesc { pub page_texels: u32, pub format: VtPageFormat, pub address: VtAddress }
pub fn cook_virtual_texture(width: u32, height: u32, rgba: &[u8], desc: &VtCookDesc,
    jobs: &JobSystem) -> Result<Vec<u8>, VtError>;

// Residency (CPU, no GPU)
pub struct PageTable { /* one packed u32 per page per mip */ }
pub struct PageCache { /* atlas slots, LRU */ }
pub fn pack_feedback(vt: VirtualTextureId, mip: u8, x: u32, y: u32) -> [u32; 2];
pub fn analyse_feedback(words: &[u32], scratch: &mut Vec<u64>, out: &mut Vec<(PageKey, u32)>);
pub fn feedback_jitter(frame: u64, scale: u32) -> [f32; 2];
pub trait PageSource {
    fn request(&mut self, key: PageKey, priority: IoPriority, deadline_frames: u32);
    fn cancel(&mut self, key: PageKey);
    fn poll(&mut self, out: &mut Vec<PageArrival>);
}
pub struct VtSettings { pub feedback_scale: u32, pub atlas_size: u32, pub page_size: u32,
    pub max_uploads_per_frame: u32, pub max_requests_in_flight: u32 }
pub struct VirtualTextureSystem { /* tables, cache, request queue, stats */ }
impl VirtualTextureSystem {
    pub fn new(settings: VtSettings, format: VtPageFormat) -> Self;   // one atlas, one format
    pub fn add(&mut self, header: &VtHeader) -> Result<VirtualTextureId, VtError>;
    pub fn remove(&mut self, id: VirtualTextureId);
    pub fn submit_feedback(&mut self, frame: u64, words: &[u32]);
    pub fn update(&mut self, frame: u64, source: &mut dyn PageSource) -> &VtFrame;
    pub fn table(&self, id: VirtualTextureId) -> Option<&PageTable>;
    pub fn stats(&self) -> &VtStats;
    pub fn residency_hash(&self) -> u64;
}
pub struct IoPageSource { /* Arc<Io>, open VTs, handles in flight */ }
pub struct VtOpen { /* the two reads that fetch a cooked VT's header and index */ }

// GPU
pub const VT_WGSL: &str;   // vt_lod, vt_sample_mip, vt_sample_lod, vt_sample, vt_feedback
pub struct VtGpu { /* atlas, sampler, per-VT indirection texture and params */ }
pub struct FeedbackTarget { /* Rg32Uint target at 1/scale, readbacks in flight */ }
pub struct VtTestMaterial { /* the consumer: colour and feedback pipelines over a plane */ }
// CPU twin of the sampling function
pub fn sample_lod(system: &VirtualTextureSystem, atlas: &CpuAtlas, id: VirtualTextureId,
    uv: [f32; 2], lod: f32) -> [f32; 4];
```

**Steps.**
1. Layout. Width and height are powers of two and the larger is at least a page. Mip `m` is
   `max(1, side >> m)` texels, its pages `ceil(size / 128)`; the top mip is the first whose
   sides fit one page, so a page table mip chain is exactly the indirection texture's.
2. Cooked format `MVTX` v1: a 40-byte header (magic, version, format, address mode, page
   size, border, mips, size, page count, fallback colour, total bytes), an index of
   `(offset u64, len u32)` per page (mip 0 first, rows in order), then the pages, each
   136 × 136 RGBA8 texels with its border taken from its neighbours (clamped or wrapped at the
   edges). `decode` refuses a wrong magic or version, a layout that does not hold, a count or
   length that does not match, an offset outside the file, and never panics.
3. Cook. Mips by 2 × 2 box filter (in linear light for sRGB, through a table, with fixed
   rounding). Pages are cut on kernel jobs, one job per page into its own slot, and joined in
   index order, so the bytes do not depend on the worker count. The fallback colour is the top
   mip's mean.
4. Page table. One `u32` per page per mip: atlas slot (16 bits), resolved mip (8 bits), valid
   (bit 24). A non-resident page holds its nearest resident ancestor's slot and mip. When a page
   comes or goes, its subtree is resolved again; changed rows are marked for upload.
5. Page cache. Slots are `(atlas_size / 136)²`. Free slots go lowest first; when none is free,
   the page used longest ago (by frame, then by key) that no feedback touched this frame is
   evicted. The top mip's pages are pinned. Nothing depends on a hash map's order.
6. Feedback analysis. Words are `(vt + 1, mip << 28 | y << 14 | x)`, 0 for none; analysis
   sorts, deduplicates and counts them. Every requested page touches its resident ancestors,
   so the fallback chain stays. Each missing page on a requested chain becomes a candidate with
   its error (resolved mip minus its mip) and its coverage.
7. Requests. Candidates not in flight are issued up to `r.vt.max_requests_in_flight`, coarse
   first: a top-mip page, then coarser mips, then coverage, then key (ranking by error first
   starved the top mip and the ancestors when many fine pages were asked for). `Visible` for
   mips 0 and 1 or an error of 3 or more, else `Near`, with a deadline of 2 frames for near mips
   and 8 for the rest; the top mip is `Critical`. Requests no feedback has wanted for 30 frames
   are cancelled.
8. Arrivals are applied by the same rank, at most `r.vt.max_uploads_per_frame` a frame (the
   rest wait); a failed read is counted and may be asked for again after 60 frames.
   Each upload is a page's bytes into its slot and the table rows that changed. So for a fixed
   feedback stream and arrival stream, every decision is the same (`residency_hash`).
9. Streaming through `euc_io`. `VtOpen` reads the header, then the index, of a cooked VT stored
   as an asset. `IoPageSource` reads each page as an `IoSource::AssetRange` with
   `StreamCategory::Textures`, its priority and a deadline from the frame period, and polls the
   handles; it never waits.
10. GPU. One atlas per page format (`Rgba8Unorm` or `Rgba8UnormSrgb`, `atlas_size` square), one
    `R32Uint` indirection texture per VT with the table's mips, a uniform of its parameters,
    and a linear clamping sampler. `VtGpu::apply` writes a frame's uploads and dirty rows.
11. Sampling (`VT_WGSL`). The level of detail from the UV derivatives; two bilinear samples
    from the two nearest mips (the hardware filters inside a page through its border) blended
    by the fraction: trilinear across pages. A page that is not resident resolves through its
    entry to an ancestor's slot; before even the top mip is resident it returns the fallback
    colour. `sample_lod` is its CPU twin.
12. Feedback. `FeedbackTarget` is `Rg32Uint` at `1/r.vt.feedback_scale` of the view; the pass
    biases the level by `-log2(scale)` so it asks for what the full-resolution pass samples,
    and moves its sample spot through the scale × scale block each frame along a Halton (2, 3)
    sequence (`feedback_jitter`), so pages only part of a block sees are asked for too. The
    target is copied and read in the frame's own command list; `collect` takes whatever has
    landed and never waits, so feedback is a few frames old.
13. The consumer. `VtTestMaterial` draws a textured plane with a view-projection into a colour
    target, and the same plane into the feedback target.

**Tests.** In `euc_renderer_vt`:
- `layout` units: mip and page counts, refused layouts.
- `tests/cook.rs`: `cooked_bytes_are_the_same_on_any_worker_count` (0, 1, 3 and 8 workers),
  `borders_hold_their_neighbours_texels` (clamp and wrap), `index_round_trips`,
  `hostile_headers_are_refused`, `bad_input_is_refused_by_the_cook`.
- `tests/fuzz.rs`: `VtIndex::decode` under `euc_verify_harness::fuzz`.
- `tests/residency.rs`: `a_missing_page_samples_its_nearest_resident_mip` (the CPU twin over a
  stream with misses: every sample equals the reference texture at its resolved mip, before
  and after each arrival, and no point ever gets coarser), `the_page_table_points_at_ancestors_until_pages_arrive`,
  `lru_evicts_the_oldest_page_no_frame_used`, `when_every_slot_is_in_use_this_frame_arrivals_wait`
  (the pinned top mip stays), `uploads_per_frame_are_capped`,
  `requests_in_flight_are_capped_and_stale_ones_cancelled`, `a_failed_read_is_asked_for_again_later`,
  `residency_replays_the_same_for_a_fixed_feedback_stream` (arrivals in reversed order give the
  same hash), `nothing_blocks_when_no_page_arrives`,
  `a_texture_of_another_format_or_page_size_is_refused`,
  `removing_a_texture_frees_its_slots_and_cancels_its_reads`; unit tests in each module.
- `tests/io.rs`: `pages_stream_through_euc_io` (a cooked VT in a memory mount read through
  `Io::inline`; uploaded bytes equal the cooked pages), `a_failed_read_is_counted_not_fatal`.
- `tests/drive.rs`: `drive_300_streams_near_mips_in_time` — a CPU twin of the feedback pass
  (rays from a camera 2 m over a 4 km ground plane at 300 km/h, 8 texels a metre, 1/16 of
  1080p) against a page source that models the `console_baseline` device in frames. It checks
  `vt.page_latency_frames` p95 for near mips against the hard limit (4 frames) and frames with
  fallback past 2 mips against the hard limit (1%), and prints both with the target.
- `tests/gpu.rs` (lavapipe, returns early with no adapter): `gpu_sampling_matches_the_twin`
  (a compute probe calls `vt_sample_lod`; within 2/255 of `sample_lod`, with pages missing),
  `feedback_reads_back_without_waiting` (the plane's feedback lands frames later and asks for
  finer mips nearer the camera), `the_test_material_converges_to_the_resident_image` (streamed
  through `Io::inline` frame by frame, the image matches the all-resident image).
- `bench_vt_feedback_analysis` (takes `bench::exclusive()`): analysis and update of one 1/16
  1440p feedback frame, printed against the 0.2 ms row.

**Settings.** `r.vt.feedback_scale` and `r.vt.atlas_size` live; new and live:
`r.vt.page_size` (128, restart), `r.vt.max_uploads_per_frame` (32),
`r.vt.max_requests_in_flight` (64).

**Done when.** `cargo test -p euc_renderer_vt`; `cargo run -p xtask -- check-settings`,
`check-deps`, `check-server`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.**
- No existing shader, pipeline, material or golden changes; the crate is new and nothing
  links it yet.
- The cook's bytes do not depend on the worker count; `decode` refuses hostile input.
- No path waits on the GPU or on IO; a miss shows an ancestor mip, never garbage or black.
- Residency is a function of the feedback and arrival streams only.
- The `layers.ron` row is a Person check.

**Built.** As the steps above, in `crates/rendering/euc_renderer_vt` (`layout`,
`format`, `cook`, `table`, `cache`, `feedback`, `system`, `io`, `gpu`, `shader`, `twin`,
`material`). Provisional on: none (REND-06 and IO-02 are done). No existing crate's code changed:
no shader, pipeline, material hash or golden; `engine/layers.ron` gains the crate's row and
`Cargo.toml` its member. Choices made here:
- **Its own crate on lower layers only.** The core needs `euc_rhi` and `euc_io`, not the render
  graph, so it takes no same-layer edge to `euc_renderer`; REND-39 adds that edge when the
  graph feature comes.
- **One system per page format.** An atlas holds one format, so `VirtualTextureSystem` and
  `VtGpu` each hold one; a renderer with sRGB colour and linear data keeps two. RGBA8 pages for
  now (73,984 bytes each); BC pages are REND-40.
- **Pages are byte ranges of one asset.** A cooked texture is an asset whose level 0 is the
  `MVTX` file, so pages read through the package's blocks (zstd and verification included)
  with `IoSource::AssetRange`, and no IO change was needed. A page's place comes from the
  index, so a later format can reorder pages for locality.
- **Coarse-first requests and a pinned top mip.** Measured on the residency tests: ranking by
  error first left the top mip unread behind a thousand mip 0 candidates. The top mip is asked
  for at once and never evicted, so a sample is never black, only the fallback colour (the top
  mip's mean, in the header) until it lands.
- **LRU by feedback frame.** Pages are touched only by feedback, with their ancestors; a page
  touched this frame is never evicted, so when the atlas is too small arrivals wait
  (`atlas_full_total`) rather than evict what is on screen.
- **Feedback jitter.** The test material's streamed view asked for 7 pages without it and 18 with
  it, and then matched the all-resident image. The jitter is a clip-space offset in the feedback
  pass's vertex shader.
- **The drive test is a CPU twin.** The feedback is a ray per feedback pixel (a full-resolution
  pixel's footprint gives the level), read back 2 frames late, against `console_baseline`
  modelled in frames, so the result is the same on every machine: near-page latency p95 1 frame
  (target 2, hard 4), 0.17% of frames with fallback past 2 mips (target 0.1%, hard 1%), no
  evictions in a 3,600-slot atlas. The test asserts the hard limits.
- **Budgets measured.** `bench_vt_feedback_analysis` (ignored, release): one update over a 1/16
  1440p frame 66 µs mean, 317 µs p99 on the cloud VM, against the 0.2 ms row. Upload rate:
  at most 32 pages (2.4 MB) a frame by default. Memory: an 8,192 atlas is 256 MiB of RGBA8, plus
  4 bytes a page for each indirection texture (`VtGpu::memory_bytes`); the spec's 1.5 GB VT row
  is not approached.
- **GPU tests on lavapipe**: the sampler within 0.0033 of its twin (unorm; 0.0012 sRGB), feedback
  landing one or two frames later, and the streamed image within mean 0.001 of 255 of the
  all-resident one.

Still open:
- The fallback-frame share is above the 0.1% target on the modelled drive (0.17%): the 2-frame
  readback and a coarse mip landing a frame after its child is asked for. REND-43 measures it in
  the real renderer; prefetching ancestors one mip coarser than asked is one remedy.
- The p99 update cost (317 µs) is from resolving a coarse page's whole subtree in the page table
  and copying its dirty rectangle; stopping at resident subtrees would cut it.
- Pages are uploaded with `Device::write_texture` one at a time; a staging copy batch per frame
  would cut the calls.
- The feedback dither and the `vt_residency` debug view need the graph feature (REND-39).
- Person check (delegated, Decision Maker, 2026-12-08, architect): met; the `euc_renderer_vt` row at layer 3 (batch48-ruling-a A4).
- The drive test on reference hardware is REND-43's (filed).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-a.md` A4: MARK; record `reviews/done-sweep/REND-04.md`, built in #865 (`f99f2c5c`), merged tree = #865's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### REND-39 Virtual textures in the render graph and the material system

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REND-04 | done |

**Goal.** Virtual textures in a real frame. A `VirtualTextureFeature` runs REND-04's system
and atlas each frame; a material graph samples a virtual texture with one node, bound through
the instance's own group 3; and the visibility buffer's resolve writes the feedback (one pixel
of each `r.vt.feedback_scale`² block, dithered from frame to frame) into a storage buffer that
the frame's own command list reads back, so no separate feedback raster pass runs. Materials
that sample no virtual texture keep their modules, hashes and pipelines.

**Read first.** Module spec: "Virtual texturing", "Frame flow" (feedback from frame N−2), the
render graph and features, the visibility buffer and its resolve (REND-06), invariants 4 and 5.
REND-04's Built paragraph and `euc_renderer_vt` (`system`, `gpu`, `shader`, `feedback`,
`material`). Materials spec: the material graph, group 3 and the parameter layout, the
resolve variant (MAT-03) and its derivatives, the PSO cache and module hashes
(`other_modules_hash_as_before`). `euc_materials`: `compile.rs`, `params.rs`, `shader.rs`
(`material_layout_desc`), `runtime.rs` (`make_group`, instance rebinding), `feature.rs`
(`build_surfaces`).

**Change.**
- `euc_renderer_vt` gains `feature` (`VirtualTextureFeature`, `VirtualTextures`, `VtPages`,
  `VtBinding`, `VtBindingTable`), `VT_FEEDBACK_WGSL` and `VtFeedbackHeader` in `shader`, and
  `resolve_feedback_phase` in `feedback`. It now depends on `euc_renderer`.
- `euc_materials` gains `ParamType::VirtualTexture`, `ParameterValue::VirtualTexture`,
  `ValueType::VirtualTexture`, `NodeOp::VirtualTextureSample`, the group 3 entries of a layout
  with virtual textures, and `MaterialRuntime::set_virtual_textures`. It depends on
  `euc_renderer_vt`.
- `engine/layers.ron` (protected): peer edges `("euc_renderer_vt", "euc_renderer")` and
  `("euc_materials", "euc_renderer_vt")`.
- No setting is new. `r.vt.feedback_scale` (already live) is the block a feedback pixel
  stands for, and the feature takes it from the next frame.

**API.**

```rust
// euc_renderer_vt
pub const VT_FEATURE: &str = "vt";               // counters: vt.*
pub const VT_FEEDBACK: &str = "vt.feedback";     // graph name of the resolve's feedback buffer
pub const VT_FEEDBACK_PASS: &str = "vt.feedback_readback";
pub enum VtPages { Io(IoPageSource), Custom(Box<dyn PageSource + Send>) }
pub struct VirtualTextureFeature { /* system, VtGpu, feedback buffer, reads in flight */ }
impl VirtualTextureFeature {
    pub fn new(settings: VtSettings, format: VtPageFormat, pages: VtPages) -> Self;
    pub fn handle(&self) -> VirtualTextures;
}
impl RenderFeature for VirtualTextureFeature { /* prepare: feedback in, update, uploads */ }
#[derive(Clone)] pub struct VirtualTextures { /* the game's handle */ }
impl VirtualTextures {
    pub fn add(&self, name: &str, header: &VtHeader) -> Result<VirtualTextureId, VtError>;
    pub fn add_streamed(&self, name: &str, asset: AssetId, index: VtIndex)
        -> Result<VirtualTextureId, VtError>;
    pub fn remove(&self, name: &str);
    pub fn bindings(&self) -> SharedVtBindings;
    pub fn stats(&self) -> VtStats;
    pub fn set_feedback_enabled(&self, on: bool);
    pub fn set_keep_feedback(&self, on: bool);
    pub fn take_feedback(&self) -> Vec<(u64, Vec<u32>)>;
}
pub struct VtBinding { pub id: VirtualTextureId, pub params: Buffer, pub table: Texture,
    pub atlas: Texture }
pub struct VtBindingTable { pub revision: u64, pub sampler: Option<Sampler>,
    pub feedback: Option<Buffer>, pub textures: BTreeMap<String, VtBinding> }
pub type SharedVtBindings = Arc<Mutex<VtBindingTable>>;
pub const VT_FEEDBACK_WGSL: &str;  // VtFeedbackHeader, VtFeedbackBuffer, vt_feedback_slot,
                                   // vt_feedback_lod
pub struct VtFeedbackHeader { pub size: [u32; 2], pub phase: [u32; 2], pub scale: u32,
    pub frame: u32, pub enabled: u32 }   // 32 bytes; `slot` is the CPU twin
pub fn resolve_feedback_phase(frame: u64, scale: u32) -> [u32; 2];

// euc_materials
pub enum ParamType { /* … */ VirtualTexture }
pub enum ParameterValue { /* … */ VirtualTexture(String) }
pub enum NodeOp { /* … */ VirtualTextureSample }   // "material.virtual_texture_sample"
impl ParameterDecl { pub fn virtual_texture(name, texture) -> Self; }
impl MaterialRuntime { pub fn set_virtual_textures(&mut self, bindings: SharedVtBindings); }
```

**Steps.**
1. The feature. `prepare` makes `VtGpu` on the first frame, takes the feedback reads that have
   landed (never waiting), makes the GPU side of textures added or removed through the handle,
   runs `update` against its page source and writes the frame's uploads, then sizes the
   feedback buffer for the first main view's allocation over `r.vt.feedback_scale` and writes
   this frame's header. It publishes the binding table; the revision changes when a handle in
   it does (a texture added or removed, the buffer grown, the sampler made). A replaced buffer
   is destroyed 4 frames later.
2. The feedback buffer. `vt.feedback` is a 32-byte header (cells across and down, the phase,
   the scale, the frame, enabled) and two words a cell, the same words and order as a read of
   REND-04's `Rg32Uint` target. Each view imports it; in the frame's first main view
   `vt.feedback_readback`, at `PostOpaque` (after the resolve and translucency), reads the
   words with `read_buffer` in the frame's list and clears them. Other views' words add to
   the next read.
3. The dither. One pixel of each block writes: the pixel under REND-04's feedback pass's sample
   spot that frame (`resolve_feedback_phase`; the pass's clip-space jitter moves the geometry,
   so its spot is `0.5 − x` across and `0.5 + y` down the block). The resolve runs at full
   resolution, so the level takes no feedback bias.
4. Materials. A virtual texture parameter gets bindings after the samplers in group 3: the
   atlas sampler, the feedback buffer (fragment-only `read_write` storage), then per parameter
   its `VtParams`, indirection texture and atlas. Only a module with such a parameter includes
   `VT_WGSL`, `VT_FEEDBACK_WGSL` and its bindings, so other modules' text and hash are as they
   were. The node computes the level from the uv's gradients (implicit in the raster variant,
   the chain rule's in the resolve), writes feedback from the pixel the fragment entry names in
   `mat_vt_px` (G-buffer, resolve and forward entries; shadow entries name none), and samples
   with `vt_sample_lod`. A module with several virtual textures writes one a frame, in turn.
5. Binding. `MaterialRuntime::make_group` binds each parameter's texture by name from the
   table; a missing name, or no table, binds a mid-grey placeholder whose feedback is off.
   When the revision changes, instances with a virtual texture parameter are rebound.
6. Ordering. The feature declares it creates `vt.feedback`; `MaterialFeature` declares a write
   of it at `MaterialResolve` and its pass writes it when a draw samples a virtual texture.
7. Counters (`vt.*`): textures, resident, in flight, waiting, pages asked, feedback frames,
   age, skipped and cells, requested, uploaded, evicted, cancelled, failed, dropped, atlas
   full, near-page latency p95, fallback frames, worst fallback, memory, error.

**Tests.**
- `euc_materials` units: `standard_modules_hash_as_before_virtual_textures` (every standard
  module's hash in both variants, recorded on `main` before the change),
  `virtual_texture_graphs_bind_after_the_samplers_and_write_feedback_from_the_entry`,
  `only_the_entries_of_virtual_texture_modules_name_a_pixel`,
  `virtual_textures_are_refused_outside_the_surface_domains`.
- `euc_renderer_vt` unit: `the_resolve_phase_is_the_pixel_under_the_feedback_spot`.
- `euc_materials/tests/vt.rs` (lavapipe; returns early without an adapter or the visibility
  buffer): `the_resolve_asks_for_the_pages_the_feedback_pass_does` (24 resolved frames against
  REND-04's pass over the same plane, view and jitter), `a_streamed_ground_converges_to_what_it_asks_for`,
  `a_material_naming_a_missing_texture_samples_the_placeholder_until_it_is_added`, and
  `measure_vt_resolve_feedback_cost` (ignored; takes `bench::exclusive()`).
- `euc_renderer_vt/tests/drive.rs`: `drive_300_with_resolve_feedback` (the drive with a CPU
  twin of the resolve's dithered feedback, against the hard limits, printed beside REND-04's).

**Settings.** None new. `r.vt.feedback_scale` is read by the feature (from the next frame).

**Done when.** `cargo test -p euc_renderer_vt -p euc_materials`; `cargo run -p xtask --
check-settings`, `check-deps`, `check-server`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.**
- No existing material's module text, hash or pipeline changes; only graphs with a virtual
  texture parameter get new modules.
- The resolve's feedback asks for the pages REND-04's pass does, within the dither.
- Nothing waits on the GPU or on IO; a missing texture shows the placeholder, never garbage.
- The two `layers.ron` edges are a Person check.

**Built.** As the steps above. Provisional on: REND-04 (done). New and changed
pipelines, said loudly: **no existing pipeline or module hash changes** (the hash goldens of
every standard module in both variants pass unchanged, and `VT_WGSL` and `VtTestMaterial`'s
pipelines are untouched). New: each material graph with a virtual texture parameter gets its
own module, with a group 3 layout that has the virtual texture entries; the feature adds one
copy pass (`vt.feedback_readback`) and no pipeline. Choices made here:
- **Group 3, not a group of its own.** WebGPU allows 4 bind groups and materials use all four,
  so the textures the feature publishes bind in the instance's group 3, which the material
  system declares, after its samplers. A texture's indirection texture is per texture, so a
  material instance names the texture it samples (a parameter, set per instance), and its
  group is rebuilt when the table's handles change. Bindless page tables (one buffer for every
  texture's table) would let any material sample any texture without a rebind; that is a
  later choice for many textures per material.
- **The dither follows `r.vt.feedback_scale`.** The WP's "1 pixel in 16" is the spec's 1/16,
  which REND-04 built as 1/16 a side (`feedback_scale` 16, one pixel of each 16 × 16 block).
  The resolve writes one pixel of each `scale²` block, so the default keeps REND-04's
  feedback size (160 × 90 at 1440p) and its measured analysis cost (66 µs mean); a 4 × 4
  block would read 16 times the words and pass the 0.2 ms row. The scale can be set to 4.
- **The pixel under the pass's spot.** The resolve's pixel each frame is the one the feedback
  pass would have sampled, so the two give the same pages frame by frame, not only over a
  cycle; the pixel centre is at most half a pixel from the spot.
- **Every surface path writes it.** Raster-drawn surfaces (before their resolve pipeline is
  ready, or on devices without the visibility buffer) and translucent ones write feedback from
  their fragment entries the same way, so streaming does not depend on the resolve being on.
- **Measured on lavapipe** (256 × 160, scale 4, a 16 m plane at 128 texels a metre): over 24
  resolved frames, 94.45% of the 39,706 cells both cover name the same page as REND-04's pass
  and 100% are within a mip and a page; 0.07% of cells are covered by one only (the screen's
  edge); the pages asked are the same but for 2 the pass asks for at the screen's bottom
  corners. The streamed ground converges with every asked page resident and no pixel falling
  back. The modelled drive (`console_baseline`) with the resolve's feedback: near-page latency
  p95 1 frame, **0.00%** of frames past 2 mips of fallback (worst 1 mip), against 0.17% with
  REND-04's unjittered block centres: the moving spot sees pages at a block's edge before its
  centre does. The added resolve cost on lavapipe is within its noise: the material pass's GPU
  time with feedback on against off was +2.9% at scale 4 and +13.3% at scale 16 (the scale that
  writes 16 times fewer pixels measured more), and the frame +3.5% and +4.5% including the
  readback and analysis; lavapipe times are not budget figures (REND-43 measures the drive on
  reference hardware).

Still open:
- `VtTestMaterial` and `FeedbackTarget` stay as REND-04's standalone consumer and the
  reference the parity test draws; nothing in the frame uses them.
- A material with several virtual textures asks for one a frame, in turn; a pixel holds one
  request.
- The binding table is one page format's; a renderer with sRGB colour and linear data adds two
  features, and their names must differ (a second feature would need its own `VT_FEATURE`
  name and graph names: REND-40 adds formats).
- A virtual texture material writes feedback through a `read_write` storage buffer in its
  fragment stage, which WebGL2 and WebGPU's compatibility mode do not have: there its pipeline
  fails to build and the default material draws the instance.
- Person check (delegated, Decision Maker, 2026-12-08, architect): met; the two peer edges (batch49-ruling-a A1).
- The parity and cost figures on reference hardware: REND-43.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-a.md` A1: MARK; record `reviews/done-sweep/REND-39.md`, built in #867 (`079ef701`), merged tree = #867's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### REND-45 The `vt_residency` debug view and the `vt.*` frame report rows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-39 | done |

**Scope.** Filed by REND-39, which built the feature and its `vt.*` counters (read through
`Renderer::feature_counters("vt")`). A `vt_residency` debug view: each pixel that samples a
virtual texture coloured by how many mips coarser than asked it samples (resident, one, two,
more, the fallback colour), from the resolve; and the `vt.*` counters as rows of the frame
report and the `render_*` tools, with `vt.page_latency_frames` and `vt.fallback_frames` as the
budget rows name them.

**Spec.** Debug views; the frame report; the three VT budget rows.

**Goal.** Someone looking at a streamed world can see where virtual texturing is behind: one
debug view shows, per pixel, how far the page table falls short of the mip the pixel asks for,
in colours anyone can tell apart, computed by the same sample that draws the pixel. Selecting it
changes nothing about normal frames. The `vt.*` counters, REND-42's included, are rows of every
frame report under the names the budget rows use, so a soak or a tool reads
`vt.page_latency_frames` and `vt.fallback_frames` without knowing the feature.

**Read first.** Module spec: "Debug views" (What to build item 18), the frame report and
`FrameReport`, the three VT budget rows, "Agent surface" and its as-built note, REND-08's
paragraph (how debug views are drawn and selected, `DEBUG_WGSL`, `UNBUILT_DEBUG_VIEWS`).
REND-04's, REND-39's and REND-42's Built paragraphs. Materials spec: REND-39's paragraph (group 3,
`mat_vt_sample_k`, `mat_vt_px`), the PSO cache and module hashes. Code:
`euc_renderer/src/deferred.rs` (`DebugView`, the debug pass), `shaders.rs` (`DEBUG_WGSL`),
`renderer.rs` (`FrameReport`, the prepare loop), `feature.rs` (`PrepareContext`,
`RenderFeature::counters`), `agent_surface.rs`; `euc_renderer_vt/src/feature.rs`, `shader.rs`,
`twin.rs`, `table.rs`; `euc_materials/src/compile.rs` (`vt_decls`), `runtime.rs`
(`add_resolve`, the instance's `MaterialDraw`), `feature.rs`; `euc_materials/tests/vt.rs`;
`euc_engine_mcp/tests/render.rs` and `euc_engine_mcp_client/catalogue.json`.

**Change.**
- `euc_renderer`: `DebugView::VtResidency` (`vt_residency`, code 16) with
  `VT_RESIDENCY_LEGEND` and `DebugView::legend`; `DEBUG_WGSL` case 16 (the albedo's dimmed
  grey); `PrepareContext::debug_view`; `FrameReport::counters` (`CounterRow`,
  `FrameReport::counter`) filled from features that answer `RenderFeature::reports_counters`;
  `UNBUILT_DEBUG_VIEWS` loses `vt_residency`; `render_debug_views` adds a view's legend and
  `render_graph_dump` the report's counter rows.
- `euc_renderer_vt`: `VT_RESIDENCY_WGSL` (`vt_residency_class`, `vt_residency_slot`),
  `VtFeedbackHeader::residency` (the header's eighth word), `residency_bytes`,
  `residency_slot`, `with_residency`; `twin::VtResidency` and `twin::residency_class`; the
  feature sizes the residency words while the view is on, adds `vt.residency_clear` and
  `vt.residency`, clears only the feedback words at readback, reports its counters, and
  names the latency counter `page_latency_frames`.
- `euc_materials`: `CompileOptions::vt_residency`; `MaterialRuntime::set_vt_residency`,
  `vt_residency`, `residency_wgsl`; the material feature follows the debug view.
- `euc_engine_mcp_client/catalogue.json` regenerated (the `render_set_debug_view` enum gains
  `vt_residency`); no MCP code changes.
- No setting is new: `r.debug_view` already lists `vt_residency`. No `layers.ron` edge.

**API.**

```rust
// euc_renderer
pub enum DebugView { /* … */ VtResidency }
pub const VT_RESIDENCY_LEGEND: [(&str, [u8; 3]); 5];   // resident … fallback colour, sRGB
impl DebugView { pub fn legend(self) -> Option<&'static [(&'static str, [u8; 3])]>; }
pub struct PrepareContext<'a> { /* … */ pub debug_view: DebugView }
pub struct CounterRow { pub feature: &'static str, pub counter: &'static str, pub value: u64 }
impl CounterRow { pub fn name(&self) -> String; pub fn is(&self, name: &str) -> bool; }
pub struct FrameReport { /* … */ pub counters: Vec<CounterRow> }
impl FrameReport { pub fn counter(&self, name: &str) -> Option<u64>; }
trait RenderFeature { fn reports_counters(&self) -> bool { false } }

// euc_renderer_vt
pub const VT_RESIDENCY_WGSL: &str;            // vt_residency_class, vt_residency_slot
pub const VT_RESIDENCY_CLEAR_PASS: &str = "vt.residency_clear";
pub const VT_RESIDENCY_PASS: &str = "vt.residency";
impl VtFeedbackHeader { pub residency: u32; pub fn with_residency(self, on: bool) -> Self;
    pub fn residency_bytes(&self) -> u64; pub fn residency_slot(&self, px: [u32; 2]) -> Option<usize>; }
pub enum twin::VtResidency { Resident, OneCoarser, TwoCoarser, Coarser, Fallback }
pub fn twin::residency_class(table: &PageTable, address: VtAddress, uv: [f32; 2], lod: f32) -> VtResidency;

// euc_materials
pub struct CompileOptions { /* … */ pub vt_residency: bool }
impl MaterialRuntime { pub fn set_vt_residency(&mut self, on: bool); pub fn vt_residency(&self) -> bool;
    pub fn residency_wgsl(&self, material: &str) -> Option<String>; }
```

**Steps.**
1. The class. `vt_residency_class(p, table, uv, lod)` reads the table entry of the page at the
   finer trilinear level (the page feedback asks for): not valid is the fallback (4), else the
   resolved mip's distance from the level, capped at 3. The CPU twin computes the same.
2. The variant. `CompileOptions::vt_residency` adds `VT_RESIDENCY_WGSL` and, in each
   `mat_vt_sample_k`, a call that keeps the worst class of the pixel so far and writes it plus
   one into the pixel's residency word (`vt_residency_slot`: after the feedback words, one a
   pixel, when the header's eighth word is set). Without the flag the text is REND-39's.
3. The runtime. While `set_vt_residency(true)`, every Surface and Masked module with a virtual
   texture compiles the variant and its G-buffer pipelines for each cull state the module has,
   and its resolve pipeline when resolve is on (also when resolve turns on later); an instance
   draws them in place of its own once ready. Nothing compiles while the view is off.
4. The feature. While the debug view is `vt_residency`, the feedback buffer holds the residency
   words for the first main view and its header says so; in each main view `vt.residency_clear`
   zeroes them at `PreDepth`, and `vt.residency` draws each word's legend colour over the
   output at `Debug`, discarding pixels without one. The readback clears only feedback words.
5. The renderer. `DEBUG_WGSL` draws the view's grey; `PrepareContext` carries the debug view;
   `FrameReport::counters` collects reporting features' counters after `prepare`.
6. The tools. `render_debug_views` marks `vt_residency` built and adds its legend;
   `render_graph_dump` adds the report's rows. Regenerate `catalogue.json`.

**Tests.**
- `euc_materials/tests/vt.rs` (lavapipe): `the_residency_view_matches_its_cpu_twin` (pages finer
  than the top mip never arrive; for every feedback pixel of the captured frame the drawn colour
  is the twin's class of the page it asked for; every class but the fallback appears; normal
  frames compile no variant), `with_nothing_resident_the_residency_view_shows_the_fallback`,
  `the_vt_counters_are_frame_report_rows`.
- `euc_materials` unit: `the_residency_variant_changes_only_virtual_texture_modules` (standard
  modules' hashes either way; virtual texture modules' hashes as on `main`).
- `euc_renderer_vt` unit: `residency_classes_count_mips_from_the_one_asked_for`,
  `residency_words_follow_the_feedback_words_one_a_pixel`.
- `euc_renderer` unit: `debug_views_round_trip_and_the_vt_residency_view_has_a_legend`,
  `counter_rows_are_named_feature_dot_counter`.
- `euc_engine_mcp`'s `tests/render.rs` and `euc_engine_mcp_client`'s `tests/catalogue.rs`
  unchanged and passing.

**Settings.** None new. `r.debug_view`'s `vt_residency` choice is drawn now.

**Done when.** `cargo test -p euc_renderer -p euc_renderer_vt -p euc_materials`;
`cargo test -p euc_engine_mcp --test render`; `cargo test -p euc_engine_mcp_client`;
`cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`;
`cargo run -p xtask -- ci`.

**Review.**
- The view's colours match the twin and the legend, and read without colour vision.
- No normal module, hash or pipeline changes; the variant compiles only while the view is on.
- The row names match the budget rows exactly.

**Built.** As the steps above. Provisional on: REND-04 (done), REND-39 (done), REND-42 (done). Choices made here:
- **The class comes from the material's own sample.** Only the material knows a pixel's uv and
  level of detail, so the classification is a debug-only variant of virtual texture materials,
  compiled only while the view is on (`CompileOptions::vt_residency`), rather than a branch in
  every module (which would change every virtual texture module's hash) or a separate pass
  re-deriving uv. It classifies the level feedback asks for, so the view and the feedback agree
  pixel for pixel, which is what the twin test checks.
- **The words ride in the feedback buffer.** The variant writes into `vt.feedback`, which every
  virtual texture material already binds read-write, so its bind group layout is the module's
  own and nothing is rebound; the header's spare eighth word turns the region on (its WGSL name
  stays `pad`, so REND-39's text and hashes stay). It costs 4 bytes a pixel of the first main
  view, only while the view is on.
- **The renderer draws the grey, the feature the colours.** The renderer knows no virtual
  texture, so its debug pass draws the albedo's dimmed grey and the feature colours the pixels
  that sample one at `Debug`, as the geometry debug views draw over the output.
- **Okabe–Ito colours.** Blue, sky blue, yellow, orange and vermillion: ordered from fine to
  worst and distinct for every common colour vision deficiency; the grey underneath is never one
  of them.
- **Opt-in report rows.** `FrameReport::counters` holds the counters only of features that ask
  (`reports_counters`), so frames do not pay for every feature's counters; rows are
  `<feature>.<counter>` with no allocation per row. The latency counter was renamed from
  `page_latency_frames.p95` to `page_latency_frames` so the row is the budget row's name; its
  value is still the p95.
- **The tools.** The `render_*` tools render the shared test scene, which has no virtual
  texture feature, so `render_graph_dump`'s `counters` is empty there; the rows reach a tool
  through the report whenever a renderer has the feature. The only MCP-side change is the
  regenerated catalogue, whose `render_set_debug_view` enum gains `vt_residency`.

Still open:
- Translucent virtual texture materials keep their own pipelines in the view (their pixels show
  what is under them).
- The words cover the first main view; a second main view writes into the same words, so in
  split screen the view is right only for the first.
- The GPU test drives the resolve path; the raster variant (instances the resolve does not take)
  uses the same text and is compiled, but only lavapipe's resolve path is checked against the
  twin.
- `render_graph_dump`'s rows show the `vt.*` counters only once the tools render a session's
  own world (sessions do not extract to a renderer yet).
- Person check (delegated renderer, Decision Maker, 2026-12-08): the palette and the legend approved; the look on screen is carried to VER-23 (batch50-ruling.md B2).
- Person check (delegated renderer, Decision Maker, 2026-12-08): met; the counter rename (`page_latency_frames.p95` to `page_latency_frames`) approved (batch50-ruling.md B2).
- Person check (delegated MCP owner, Decision Maker, 2026-12-08): met; the regenerated `euc_engine_mcp_client/catalogue.json` (the enum only) approved (batch50-ruling.md B2).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch50-ruling.md` B2: MARK WITH CARRY (VER-23); record `reviews/done-sweep/REND-45.md`, built in #873 (`3a40c7ed`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`. The palette on screen is carried to VER-23. It releases REND-40 and REND-41 (batch49-ruling-b B5 and B6).

### REND-40 Compressed physical pages and GPU transcode

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REND-04, APIPE-14 | done |

**Scope.** Filed by REND-04, whose pages are RGBA8. Pages cook to BC7 (colour), BC5 (normals)
and BC6H (HDR) with the asset pipeline's encoders, one atlas per format as the spec says, a
quarter of the memory and of the bytes read. A compact transfer format that the GPU transcodes
into BC as pages land, if the cook-side BC pages are too large on disk. Cooked bytes stay the
same on any worker count.

**Spec.** "Virtual texturing" (BC7/BC5/BC6H physical pages); the cooked format row.

**Goal.** A virtual texture cooks to BC7 (sRGB or linear colour), BC5 (two-channel data such
as normal maps) or BC6H (HDR), each page encoded with its border by the encoders the texture
cook already uses, and streams into an atlas of that block format: a quarter of RGBA8's GPU
memory and bytes read (an eighth of RGBA16F's for HDR), so under the same budget the atlas
holds four times the pages. One feature holds one atlas per page format, so a terrain samples
BC7 albedo and BC5 normals side by side through the same feedback, request queue and page
source. A device without BC (`DeviceCaps::texture_compression_bc` false, or the RHI asked for
none) keeps working: its atlas holds the uncompressed format and each page is transcoded as it
lands, to exactly the texels the GPU's own decoder gives. Cooked bytes are the same on any
worker count; the sampling functions do not change, so no material module or hash moves.

**Read first.** Module spec: "Virtual texturing", the cooked format row, "Memory" (VT physical
caches), the VT budget rows. REND-04's, REND-39's, REND-42's, REND-45's and REND-41's Built
paragraphs. Asset pipeline spec: APIPE-06, APIPE-14, APIPE-39 and LGT-33's paragraphs (the BC7,
BC5 and BC6H encoders and their decoders in `euc_asset_format::bc`, checked bit for bit against
the GPU). `euc_renderer_vt`: `src/format.rs`, `src/cook.rs`, `src/system.rs` (arrivals, the
atlas's bytes), `src/budget.rs`, `src/gpu.rs`, `src/twin.rs`, `src/shader.rs` (`VtParams::new`'s
fallback), `src/feature.rs`, `tests/cook.rs`, `tests/gpu.rs`, `tests/fuzz.rs`. `euc_renderer`:
`texture.rs` (`upload_cooked_texture`'s CPU decode without BC). `euc_rhi`: `DeviceDesc::
compressed_textures`, `Format::block_size`.

**Change.** `euc_renderer_vt`: `src/format.rs` (`MVTX` version 2: five page formats more, an
8-byte fallback, page lengths by format; `decode_page`), `src/cook.rs` (block encoding of each
page, `VtCookDesc::bc7_quality`, `cook_virtual_texture_hdr`), `src/system.rs` (page lengths and
the atlas's bytes by format, the format the atlas holds, `add_as`), `src/budget.rs` (slots by
the format's bytes), `src/gpu.rs` (the atlas's format from the device, the transcode on upload,
memory by format), `src/twin.rs` (`CpuAtlas` holds the transcoded texels), `src/shader.rs`
(`VtParams::new` decodes every format's fallback), `src/feature.rs` (an atlas per format),
`src/lib.rs`; `tests/cook.rs`, `tests/gpu.rs`, `tests/fuzz.rs` gain cases, new
`tests/compressed.rs`. `euc_materials/tests/vt.rs`: a feature with two formats. New
dependencies of `euc_renderer_vt`: `euc_asset_pipeline` (L1, `default-features = false`: the
encoders) and `euc_asset_format` (L0: the decoders), both below it, so no `layers.ron` edge. No
new third-party crate, no new setting.

**API.**

```rust
pub enum VtPageFormat { Rgba8Unorm, Rgba8Srgb, Rgba16Float, Bc7Unorm, Bc7Srgb, Bc5Unorm, Bc6hUfloat }
impl VtPageFormat {
    pub fn is_block(self) -> bool;
    pub fn is_hdr(self) -> bool;
    /// What a device without BC holds this format's pages as.
    pub fn uncompressed(self) -> VtPageFormat;
    pub fn image_bytes(self, width: u32, height: u32) -> u64;
}
pub struct VtHeader { pub layout, pub format, pub address, pub fallback: [u8; 8], pub total_bytes }
impl VtHeader { pub fn page_bytes(&self) -> usize; }
/// A cooked page in `format` as `format.uncompressed()` texels; refuses a page of the wrong length.
pub fn decode_page(format: VtPageFormat, slot_texels: u32, bytes: &[u8]) -> Result<Vec<u8>, VtError>;
pub struct VtCookDesc { pub page_texels, pub format, pub address, pub bc7_quality: Bc7Quality }
pub fn cook_virtual_texture(width, height, rgba: &[u8], desc, jobs) -> Result<Vec<u8>, VtError>;
pub fn cook_virtual_texture_hdr(width, height, rgba_f16: &[u16], desc, jobs) -> Result<Vec<u8>, VtError>;
impl VirtualTextureSystem {
    pub fn add_as(&mut self, id: VirtualTextureId, header: &VtHeader) -> Result<(), VtError>;
    pub fn set_atlas_format(&mut self, format: VtPageFormat);   // the format slots hold
    pub fn atlas_format(&self) -> VtPageFormat;
}
impl VtGpu { pub fn atlas_page_format(&self) -> VtPageFormat; pub fn transcodes(&self) -> bool; }
impl VirtualTextures {
    pub fn formats(&self) -> Vec<VtPageFormat>;
    pub fn with_format<R>(&self, format: VtPageFormat, f: impl FnOnce(&VirtualTextureSystem) -> R) -> Option<R>;
}
```

**Steps.**
1. The formats. BC7 unorm and sRGB, BC5 unorm and BC6H unsigned float are block formats of 16
   bytes a 4 × 4 block; a slot (`page + 2 × border`, a multiple of 8 for every legal page size)
   is whole blocks, so a page encodes on its own with its border and lands in its slot with a
   block-aligned copy, and a resize copies slots between block atlases as before. RGBA16F is the
   uncompressed HDR format: the cook's intermediate for BC6H and the atlas a device without BC
   holds BC6H pages in. A block atlas's side is rounded down to whole blocks.
2. `MVTX` version 2. The header is 44 bytes: version 1's fields with the fallback widened to 8
   bytes (four halves for RGBA16F and BC6H, four bytes and zeros otherwise). A page's length is
   its format's: 18,496 bytes for any block format at 128-texel pages (73,984 RGBA8, 147,968
   RGBA16F). Version 1 files are refused with the version in the message: they re-cook.
3. The cook. Mips are filtered as REND-04 does (RGBA8; sRGB in linear light) or, for HDR, in
   f32 from halves rounded back to halves (`cook_virtual_texture_hdr`), one band a job; each page
   is cut with its border and encoded by its own job: BC7 with `bc7_encode_block_with` at
   `bc7_quality` (the texture cook's `cook.bc7_quality`, `balanced` by default), BC5 as two BC4
   blocks of red and green, BC6H with `bc6h_encode_block` (negative and NaN values become 0, as
   in the texture cook; alpha is dropped). Each job writes only its own page, so the bytes are
   the same on any worker count. The fallback is the top mip's mean in the page format.
4. The transcode. `decode_page` turns a block page into the uncompressed format's texels with
   `euc_asset_format`'s decoders (BC5 decodes to red, green, 0, 255, what the GPU samples), the
   decoders the asset pipeline holds to the GPU bit for bit. `VtGpu` picks its atlas's format
   from the device: the block format when the adapter has BC, else `uncompressed()`, and then
   decodes each upload before it writes it (`transcodes()`). The system charges the atlas at the
   bytes of the format it holds (`set_atlas_format`), so a budget buys four times the slots of
   a block atlas and the transcoding device's atlas is charged as what it is.
5. The twin. `CpuAtlas` holds texels of the format the atlas holds (4 or 8 bytes a texel) and
   decodes block uploads through `decode_page`, so the twin samples what the GPU samples either
   way. `VtParams::new` decodes the header's fallback for every format.
6. An atlas per format. `VirtualTextureFeature` holds one `VirtualTextureSystem` and one `VtGpu`
   per page format: the one it is made with up front, any other when a texture of that format is
   added. Ids come from the feature (`add_as`), so the feedback words name a texture in exactly
   one system; every system reads the same landed feedback and ignores ids it does not hold. The
   page source is shared: the feature polls it once a frame and hands each system its own
   arrivals. Each texture's binding carries its own format's atlas. A budget (set directly or a
   share of `ResidencyManager`'s texture budget) is split evenly between the atlases, each
   charged under its own `atlas_asset_id`. The `vt.*` counters sum over the atlases, plus
   `vt.formats` and `vt.transcoded` (pages decoded on upload).
7. The transfer format. The scope's compact transfer format is built only if block pages are too
   large on disk. They are not: a block page is a quarter of an RGBA8 page, and pages already
   read through the package's zstd blocks (REND-04). The measurement reports what zstd makes of
   block pages, as the evidence for leaving a GPU transcode from a smaller format undone.
8. The cost. A measurement reports, per format, a page's bytes and the atlas's bytes at the
   default size against RGBA8 or RGBA16F, slots under a fixed budget, the cook's encode time a
   page and the transcode time a page on a device without BC.

**Tests.** In `euc_renderer_vt`:
- `format` units: `every_format_round_trips_in_the_header`, `block_pages_are_a_quarter`,
  `version_one_is_refused`; `cook` units on the HDR mips.
- `tests/cook.rs`: `block_cooks_are_the_same_on_any_worker_count` (BC7, BC5, BC6H at 0, 1, 3
  and 8 workers), `block_pages_decode_close_to_their_rgba8_pages` (each page's decode against the
  RGBA8 cook's page: PSNR bounds per format), `hdr_cook_keeps_hdr` (RGBA16F mips are box filters
  of halves; BC6H pages decode within the encoder's log-space bound).
- `tests/compressed.rs` (CPU): `a_block_atlas_holds_four_times_the_slots_under_a_budget`,
  `the_twin_samples_block_pages_as_decoded`, `arrivals_of_the_wrong_length_fail`,
  `measure_vt_compressed_pages` (takes `bench::exclusive()`: the numbers of step 8 and the zstd
  ratio of step 7).
- `tests/gpu.rs` (lavapipe): `gpu_block_pages_match_the_twin` (BC7 sRGB, BC5 and BC6H atlases
  sampled through `vt_sample_lod` with pages missing, within 2/255 of the twin, half-float
  tolerance for BC6H), `gpu_without_bc_transcodes_to_the_same_image` (a device made with
  `compressed_textures: false`: the atlas is uncompressed, the samples equal the BC device's and
  the twin's to within 2/255).
- `tests/fuzz.rs`: a VER-07 target `vt_page_decode` (`decode_page` on hostile bytes and lengths,
  every format) and the version 2 seeds for `vt_index_mvtx`.
- `euc_materials/tests/vt.rs`: `one_feature_streams_two_formats` (BC7 sRGB colour and BC5 in
  one feature: two atlases, each binding's atlas its own, both converge).

**Settings.** None new. The cook takes the texture cook's `cook.bc7_quality` through
`VtCookDesc`; a device without BC is the RHI's (`DeviceDesc::compressed_textures`).

**Done when.** `cargo test -p euc_renderer_vt -p euc_materials`; `cargo run -p xtask --
check-settings`, `check-deps`, `check-server`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.**
- Block cooks are the same bytes on any worker count, and decode close to the RGBA8 pages.
- The GPU samples block atlases as the twin does, and a device without BC samples the same.
- Two formats stream through one feature, each into its own atlas.
- No material module or hash changed; no `layers.ron` edge or third-party crate is new.

**Built.** As the steps above. Provisional on: REND-04, REND-39, REND-42, REND-45 and REND-41 (all done); APIPE-14 is done. Changed: `euc_renderer_vt` (`format`, `cook`, `system`,
`budget`, `gpu`, `twin`, `shader`, `feature`, `lib`; new `tests/compressed.rs`; cases in
`tests/cook.rs`, `tests/gpu.rs`, `tests/fuzz.rs`; `tests/drive.rs`'s header), `euc_materials`
(`tests/vt.rs` only). New dependencies of `euc_renderer_vt`: `euc_asset_pipeline` (L1, no default
features) and `euc_asset_format` (L0), downward, so `layers.ron` is unchanged; `euc_compress` as
a dev-dependency for the measurement. No third-party crate, no setting, no shader text: **no
material module or hash changes**, and `VT_HASHES_REND_41` stays as it is. Choices made here:
- **Encode each page with its border.** A slot is a multiple of 8 texels for every legal page
  size, so a page is whole BC blocks and lands in its slot by a block-aligned copy; the atlas's
  resize copies slots as before. Pages are cut from RGBA8 (or half-float) mips filtered as
  REND-04 does and then encoded by the texture cook's own encoders (`bc7_encode_block_with`,
  `bc4_encode_block` twice for BC5, `bc6h_encode_block`), one job a page: the same bytes on any
  worker count, and the encoders the asset pipeline already holds to the GPU bit for bit. Block
  formats filter their mips as the RGBA8 format they decode to, so a BC7 cook's pages are the
  RGBA8 cook's pages encoded.
- **RGBA16F is a page format too.** It is BC6H's intermediate and the atlas a device without BC
  holds BC6H in (BC6H decoded to RGBA8 would clamp HDR, as `upload_cooked_texture` also avoids).
  HDR mips average halves in f32 in a fixed order; `cook_virtual_texture_hdr` takes halves so
  the input is the same bits on every platform.
- **`MVTX` version 2 refuses version 1.** The fallback grew to 8 bytes (four halves for HDR),
  which moved the header to 44 bytes; nothing cooks virtual textures into a package yet (the
  asset-pipeline processor is still to come), so there is nothing to migrate, and a version 1
  file is refused with its version in the message.
- **The transcode is the CPU's, on upload.** A device without BC (no adapter feature, or the RHI
  asked for none) holds the uncompressed format and `VtGpu::apply` decodes each page through
  `euc_asset_format`'s decoders before writing it: the texels the GPU's own decoder gives (the
  test compares a BC device and a transcoding one), no shader variant, no new code path in
  materials. Its cost is up to `r.vt.max_uploads_per_frame` decodes a frame on the render
  thread (below). The system charges its atlas at the bytes of what it holds
  (`set_atlas_format`), so a budget buys four times the slots of a block atlas, and a
  transcoding device's atlas is charged as the RGBA8 it is.
- **An atlas per format inside one feature, not a feature per format.** Materials bind one
  binding table and write one feedback buffer, and a binding already carries its texture's
  atlas, so the feature keeps a system and a `VtGpu` per format and the ids, feedback and page
  source are shared: ids are the feature's (`add_as`); each system is handed only its own
  textures' feedback cells and its own arrivals from one poll of the source. Systems are left
  as they were (one atlas each), so REND-42's budget, pressure and resize logic runs per atlas
  unchanged; the feature's budget, direct or `r.vt.texture_budget_pct` of the manager's, is
  split evenly between its atlases, each its own `ResidencyManager` entry. The format the
  feature is made with keeps its atlas from the first frame (as before); another format's atlas
  is made when its first texture is added. `with_system` is that first format's; `with_format`
  and `formats` reach the others; `stats` sums them (`VtStats::merge`); hints keep one handle
  across formats.
- **No compact transfer format.** Block pages are a quarter of RGBA8's bytes before the package
  compresses them, and pages already read through the package's zstd blocks. Measured at
  `io.zstd_level`'s default (9) on the generated test images: RGBA8 pages pack to 40%, BC7 to
  50%, BC5 to 10% and BC6H to 64%, so a BC7 page costs about 9.3 KB on disk against RGBA8's
  30 KB. A GPU transcode from a smaller format (into BC as pages land) would trade a new image
  codec and its encoder for perhaps another half of that; it is not built.
- Measured (release, this container's 4 cores): a page is 18,496 bytes in every block format
  (73,984 RGBA8, 147,968 RGBA16F); the default 8192² atlas is 64 MiB as BC against 256 MiB
  (512 MiB RGBA16F); under a 64 MiB budget an atlas holds 3,600 slots as BC against 900 RGBA8
  and 441 RGBA16F. Cook encode, wall time a page on 4 workers (512² smooth image, `balanced`):
  BC7 1.4 to 1.9 ms, BC5 0.33 ms, BC6H 36 ms (RGBA8 0.3 ms). Transcode on one thread a page:
  BC7 220 to 230 µs, BC5 160 µs, BC6H 320 µs. Quality against the RGBA8 cook's pages on the
  smooth test image: BC7 50.5 dB (`fast` 50.3), BC5 60.5 dB on red and green; BC6H against the
  RGBA16F pages a mean of 0.018 stops and a worst of 0.35. On lavapipe the GPU samples block
  atlases within 1/255 of the twin (BC6H and RGBA16F within 2e-7 relative), and the transcoding
  device within 1/255 of the BC device. In the materials test one feature streams a BC7 ground
  beside an RGBA8 texture: 41 pages resident in a 4 MiB atlas beside the RGBA8 atlas's 16 MiB,
  the drawn ground a mean of 0.31 and a worst of 11 of 255 from the RGBA8 ground's.

Still open:
- The transcode runs on the render thread in `prepare`: at the default 32 uploads a frame it can
  take about 7 ms of BC7 (10 ms of BC6H) on a device without BC. Decoding in the IO completion
  or a kernel job as pages land, or lowering the upload cap on such devices, is the fix if a
  real device needs it; desktop and console GPUs all have BC.
- The cook is a function: the asset-pipeline processor that cooks a texture asset to `MVTX` (and
  takes `cook.bc7_quality` from the settings) is still to come, as the cooked format row says.
  (Since built: APIPE-43.)
- Mobile formats (ASTC, ETC2) are not page formats; a mobile target would add them as formats
  with their own atlas, or transcode BC on upload as here.
- The budget is split evenly between a feature's atlases, whatever each holds; weighting by the
  pages each format's feedback asks for would serve a scene that is mostly one format better.
- BC6H's encode is slow (about 36 ms a page on 4 workers), so large HDR virtual textures cook
  slowly; HDR virtual textures are rare (skies and probes are ordinary textures).
- A format's atlas, once made, stays allocated after its last texture is removed, until the
  feature is dropped; freeing it would need the bindings rebuilt.
- Person check (delegated renderer, Decision Maker, 2026-12-08): met; BC5 virtual textures sampling as red, green, 0, 1, with the material rebuilding Z, approved (batch49-ruling-b B5).
- Person check (delegated architect, Decision Maker, 2026-12-08): met; the `MVTX` version 2 header refusing version 1 approved (batch49-ruling-b B5).
- Person check: the measured quality and costs above on reference hardware: REND-43 (batch49-ruling-b).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-b.md` B5: MARK, released by `reviews/done-sweep/batch50-ruling.md` B2 (REND-45 done); record `reviews/done-sweep/REND-40.md`, built in #880 (`6c31a9e7`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). The quality and costs on reference hardware are REND-43's. Every dependency is `done`.

### REND-41 Anisotropic filtering of virtual textures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-04 | done |

**Scope.** Filed by REND-04, whose sampling is trilinear. Sample along the major axis of the
footprint (up to 8 taps within the 4-texel border, more with a wider border), pick the level
from the minor axis, and ask for that level in feedback, so a road seen at a grazing angle is
not blurred. Measure the cost on the test scene.

**Spec.** "Virtual texturing".

**Goal.** A virtual texture seen at a grazing angle is as sharp as an ordinary texture under
the material sampler's anisotropy (`r.mat.anisotropy`, MAT-22). The sampling functions take
the pixel's footprint, choose the level from its minor axis and average taps along its major
axis; feedback asks for the level the taps read, so the pages a grazing road needs are
streamed. No tap reads outside its own page's slot. `r.vt.anisotropy` 1 is REND-04's trilinear
sampling exactly, which is the fallback for the low tier and for any device where the taps cost
too much. Materials that sample no virtual texture keep their modules, hashes and pipelines.

**Read first.** Module spec: "Virtual texturing", "Frame flow", the VT budget rows, invariant
5. REND-04's, REND-39's and REND-45's Built paragraphs. `euc_renderer_vt`: `src/shader.rs`
(`VT_WGSL`, `VtParams`), `src/twin.rs`, `src/gpu.rs` (`VtGpu::add`, `resize`), `src/feature.rs`
(`apply_setting`, `run_prepare`), `src/material.rs`, `src/system.rs` (`VtSettings`),
`tests/gpu.rs`, `tests/residency.rs`, `tests/drive.rs`. `euc_materials`: `compile.rs`
(`vt_decls`, the hash goldens `VT_HASHES_REND_39`, `STANDARD_HASHES_BEFORE_VT`). Materials
spec: MAT-22 (`r.mat.anisotropy`) and MAT-23 (lavapipe does not filter `textureSampleGrad`
anisotropically, which is one reason to do the taps in the shader).

**Change.** `euc_renderer_vt`: `src/shader.rs` (new WGSL functions, `VtParams` grows to 80
bytes with `anisotropy`), `src/twin.rs` (their twins), `src/system.rs` (`VtSettings::anisotropy`,
the `ANISOTROPY` key), `src/gpu.rs` (`VtGpu::set_anisotropy`), `src/feature.rs` (the live key),
`src/lib.rs`; new `tests/aniso.rs`; `tests/gpu.rs` and `tests/drive.rs` gain cases.
`euc_materials`: `vt_decls` samples through the footprint, so **every module that samples a
virtual texture changes hash** (a PSO re-cook of those modules only; the goldens of the
standard materials stay). `renderer.settings.ron`: `r.vt.anisotropy`, new and live. No new
crate or layer edge.

**API.**

```rust
// euc_renderer_vt
pub const ANISOTROPY: &str = "r.vt.anisotropy";
pub struct VtSettings { /* .., */ pub anisotropy: u32 }          // 1..=16, default 8
pub struct VtParams { /* .., */ pub anisotropy: u32 }            // BYTES 64 -> 80
impl VtParams { pub fn with_anisotropy(self, n: u32) -> Self; }
impl VtGpu { pub fn set_anisotropy(&mut self, device: &Device, n: u32) -> Result<(), VtError>;
    pub fn anisotropy(&self) -> u32; }
// VT_WGSL gains:
//   struct VtFootprint { axis: vec2<f32>, lod: f32, taps: u32 }
//   vt_footprint(p, ddx, ddy) -> VtFootprint
//   vt_sample_footprint(p, table, atlas, samp, uv, f) -> vec4<f32>
// and vt_sample and vt_feedback take the footprint's level. vt_lod and vt_sample_lod stay.
pub mod twin {
    pub struct Footprint { pub axis: [f32; 2], pub lod: f32, pub taps: u32 }
    pub fn footprint(layout: &VtLayout, ddx: [f32; 2], ddy: [f32; 2], bias: f32,
        anisotropy: u32) -> Footprint;
    pub fn sample_footprint(system, atlas, id, uv: [f32; 2], f: &Footprint) -> [f32; 4];
    pub fn sample_grad(system, atlas, id, uv, ddx, ddy, anisotropy: u32) -> [f32; 4];
}
```

**Steps.**
1. The footprint. In texels, the derivatives are `a = ddx · size` and `b = ddy · size`. The
   major axis is the longer of the two (its texture-space vector is the tap axis); the
   footprint's width across it is the parallelogram's area over the major length, so a sheared
   footprint is not mistaken for a round one. The ratio `major² / area`, clamped to
   `1..=r.vt.anisotropy`, gives the level: `lod = vt_lod − log2(ratio)`, continuous, so mips
   do not band as the ratio crosses an integer. Taps are `ceil(ratio − 1/16)`: one tap a texel
   of the chosen level along the axis, with a sixteenth of slack so a ratio a hair over an
   integer does not add a tap and the GPU and twin agree at integers. At anisotropy 1 the ratio
   is 1, `log2(1)` is 0 and there is one tap: exactly `vt_sample_lod` at `vt_lod`.
2. The taps. `vt_sample_footprint` averages `taps` trilinear samples (`vt_sample_lod`) at
   `uv + axis · ((i + ½) / taps − ½)`, all at the footprint's level. Each tap goes through the
   page table for its own uv, so a footprint that spans pages reads each page from its own slot
   (or its own resident ancestor) and never the texels of a neighbouring slot: the 4-texel border
   only has to cover the bilinear half texel, whatever the tap count. That is why there is no
   cap at 8 taps from the border; the cap is the setting. One tap skips the loop.
3. Feedback. `vt_feedback` (the feedback target) and the materials' `mat_vt_write` ask for the
   finer trilinear level of the footprint's level at the pixel's uv: the level the taps read.
   The taps of one pixel can reach the next page along the axis; the neighbouring pixels and the
   moving feedback phase ask for it.
4. Materials. `mat_vt_sample_{k}` computes the footprint once, writes feedback and (in the
   `vt_residency` variant) the class at its level, and returns `vt_sample_footprint`. Its text
   changes, so virtual texture module hashes change; `VT_HASHES_REND_39` becomes
   `VT_HASHES_REND_41`, and the standard materials' goldens must not move.
5. The setting. `VtParams` carries `anisotropy` (a uniform, so the tier or a player can change
   it without a pipeline): `r.vt.anisotropy` is live, and the feature rewrites every texture's
   parameters in the next prepare. `tiers`: low 1 (trilinear, the fallback), medium 4, high 8,
   ultra 16. The taps need no device feature (no hardware anisotropy, no `textureSampleGrad`),
   so every backend and tier takes the same path, and lavapipe, which does not filter gradient
   samples anisotropically (MAT-23), runs the real thing.
6. The cost. Each tap is two table loads and two bilinear samples. The test scene (the test
   material's plane at a grazing angle) reports mean taps a pixel and the GPU time of the colour
   pass at anisotropy 1 and 8 on the adapter the tests run on; the drive test reports how many
   more pages a grazing ground asks for and its latency and fallback rows at anisotropy 8.

**Tests.** In `euc_renderer_vt`:
- `twin` units: `footprint_of_a_round_pixel_is_trilinear`, `footprint_of_a_grazing_pixel`
  (ratio, taps, level from the minor axis, the cap), `a_sheared_footprint_uses_its_width`,
  `taps_are_spread_evenly_across_the_axis`; `feature` unit `anisotropy_is_a_live_setting`.
- `tests/aniso.rs`: `anisotropy_one_is_trilinear_exactly` (bit for bit against `sample_lod` at
  `lod_from_derivatives`); `taps_never_read_past_a_page_border` (every slot not holding a page
  is filled with a sentinel colour, all pages resident: every anisotropic sample equals the same
  taps taken on the reference mips, so no tap read a neighbouring slot);
  `a_grazing_sample_is_sharper_than_trilinear` (a stripe texture seen at 8:1 keeps its contrast
  under anisotropy 8 and loses it under 1); `missing_pages_fall_back_per_tap` (with pages
  missing, each tap equals the reference at its own resolved mip).
- `tests/gpu.rs` (lavapipe): `gpu_anisotropic_sampling_matches_the_twin` (a probe calls
  `vt_sample_footprint` through `vt_footprint`; within 2/255 of `sample_grad`, with pages
  missing, at anisotropy 1, 4 and 16), `gpu_feedback_asks_for_the_minor_axis_level`
  (the test material's grazing plane asks for finer mips at anisotropy 8 than at 1),
  `measure_vt_anisotropy_cost` (takes `bench::exclusive()`; prints mean taps a pixel and the
  colour pass's time at 1 and 8).
- `tests/drive.rs`: `drive_300_with_anisotropy` (the twin feedback at the footprint's level
  under anisotropy 8: prints pages asked and the two rows, asserts the hard limits).
- `euc_materials`: `virtual_texture_modules_sample_through_the_footprint`; the goldens as in
  step 4.

**Settings.** `r.vt.anisotropy` (Int 1..16, default 8, tiers low 1, medium 4, high 8, ultra
16, live).

**Done when.** `cargo test -p euc_renderer_vt -p euc_materials`; `cargo run -p xtask --
check-settings`, `check-deps`, `check-server`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.**
- At anisotropy 1 the sampling is REND-04's bit for bit.
- No tap reads another slot's texels; a miss falls back per tap.
- Only virtual texture modules change hash, and the PR says so.
- The setting is live and tiered, and needs no device feature.

**Built.** As the steps above. Provisional on: REND-04 (done), REND-39 (done), REND-45 (done). Changed: `euc_renderer_vt` (`shader`, `twin`, `system`, `gpu`, `feature`,
`lib`; new `tests/aniso.rs`; cases in `tests/gpu.rs` and `tests/drive.rs`), `euc_materials`
(`compile.rs`'s `vt_decls` and golden, `runtime.rs`'s placeholder), `renderer.settings.ron`.
No crate, dependency or `layers.ron` edge is new. **Virtual texture material modules change
hash** (a PSO re-cook of every module that samples a virtual texture); the standard materials'
goldens (`STANDARD_HASHES_BEFORE_VT`, `STANDARD_OPAQUE_HASH`) do not move. Choices made here:
- **Taps in the shader, one page lookup each, rather than the hardware's anisotropy.** The
  atlas has no mips (each mip is a page), so a hardware anisotropic sample would need explicit
  gradients scaled to the atlas, would read along the axis past the page into its neighbour's
  slot for any footprint longer than the border, and would filter differently on every driver
  (lavapipe does not filter gradient samples anisotropically at all, MAT-23), so it could not
  be held to a twin. Taps that each go through the page table read only their own page, which
  makes the border's width irrelevant to the tap count (the scope's "up to 8 within the 4-texel
  border" does not apply) and makes a miss fall back per tap; the cost is a table load per tap
  per mip.
- **Width from the area.** The minor axis is the parallelogram's area over the major length,
  not the shorter derivative: for a sheared footprint (two long, nearly parallel derivatives)
  the shorter derivative would call a sliver round and blur it.
- **Continuous level, tap count with slack.** The level falls by `log2(ratio)` without rounding,
  so mips do not band where the tap count steps; `ceil(ratio − 1/16)` keeps a ratio a hair over
  an integer from adding a tap and keeps the GPU and twin on the same count at integer ratios
  (the GPU test's footprints include exact 2:1 and capped ones).
- **The setting in the uniform.** `anisotropy` rides in `VtParams`, so a preset or a player
  changes it without a new module or pipeline; growing the uniform to 80 bytes (rather than
  packing it into a used word) keeps the layout plain. Tiers low 1 (the fallback, REND-04's
  trilinear bit for bit), medium 4, high 8 (as `r.mat.anisotropy`'s default), ultra 16.
- **Feedback at the pixel's uv.** Feedback asks for the footprint's level at the centre; the
  taps of one pixel reach at most one page further along the axis, which the neighbouring
  pixels and the moving feedback phase ask for. The drive test shows no frame past 2 mips.
- **The drive's older tests stay trilinear.** `drive_300_*` keep REND-04's level so their
  printed numbers stay comparable; `drive_300_with_anisotropy` runs 1 and 8 side by side.
- Measured (lavapipe, cloud VM): GPU against twin 0.0032 (unorm) and 0.0012 (sRGB) at 1, 4 and
  16 with pages missing; the test plane at 1 m over 64 m: mean feedback mip 1.81 at 1 and 0.44
  at 8 (pages asked in one frame 9 and 12), 4.85 taps a pixel at 8 (every plane pixel more than
  one), colour pass 2.93 ms at 1 and 8.94 ms at 8 at 512² (`measure_vt_anisotropy_cost`; a
  CPU rasteriser's ratio, not a GPU's); the drive: 569 pages at 1 and 1,113 at 8, near-page
  latency p95 1 frame and 0.00% of frames past 2 mips for both.

Still open:
- The cost on a real GPU: taps are up to 16 × 2 bilinear samples and table loads a virtual
  texture sample, against the material sampler's hardware anisotropy. REND-43's gate on
  reference hardware should time a grazing view at each tier; caching the page lookup when
  consecutive taps share a page is the obvious saving if it is too slow.
- Anisotropy doubles the pages a grazing ground streams in the modelled drive (1,113 against
  569); the atlas held them with no eviction at 3,600 slots, but a smaller atlas or a lower
  budget (REND-42) will evict sooner at high and ultra.
- Feedback asks for one page a pixel; a footprint that spans two pages relies on its neighbours
  and the phase for the second.
- Person check (delegated renderer, Decision Maker, 2026-12-08): met; the four virtual texture module hashes in `VT_HASHES_REND_41` approved (batch49-ruling-b B6).
- Person check (delegated design, Decision Maker, 2026-12-08): met; `r.vt.anisotropy`'s tier values (1, 4, 8, 16) and its help approved (batch49-ruling-b B6).
- Person check: a grazing virtual texture on screen at each tier on reference hardware: REND-43 (batch49-ruling-b).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-b.md` B6: MARK, released by `reviews/done-sweep/batch50-ruling.md` B2 (REND-45 done); record `reviews/done-sweep/REND-41.md`, built in #875 (`b6afbb1a`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). The grazing look on reference hardware is REND-43's. Every dependency is `done`.

### REND-42 Streaming priorities from gameplay and residency budgets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-04 | done |

**Scope.** Filed by REND-04. `VirtualTexture::prefetch(region, mip, deadline)` for gameplay
hints (a fast-travel destination, a cutscene's camera path), with requests ranked against
feedback; the atlas charged to `ResidencyManager`'s texture budget and shrunk under memory
pressure (`on_memory_pressure`); per-VT priority weights.

**Spec.** API sketch (`prefetch`); "Memory".

**Goal.** Gameplay can ask for a place's texture pages before the camera gets there, and they
are resident by the time it does, without ever making what is on screen wait. A texture can be
weighted so it keeps finer mips than another when the atlas is short. The page atlas counts
against the streaming texture budget, gives memory back under pressure, without holes on screen
and without a stall, and takes it again when the pressure has eased. For a fixed feedback
stream and a fixed stream of hints and pressure levels, residency is the same every run.

**Read first.** Module spec: "Virtual texturing", the API sketch (`VirtualTexture::prefetch`),
"Memory" (VT physical caches), the three VT budget rows, Risks ("VT feedback latency during fast
travel"). REND-04's and REND-39's Built paragraphs. `euc_renderer_vt`: `src/system.rs` (ranks,
the request queue, the update's steps), `src/cache.rs`, `src/gpu.rs`, `src/twin.rs`,
`src/feature.rs`, `tests/residency.rs`, `tests/drive.rs`. `euc_io`: `src/residency.rs`
(`ResidencyManager`: budgets, `admit`, `acquire`, `on_memory_pressure`), `src/sched.rs`
(`IoPriority`, `Deadline`). `euc_memory`: `PressureLevel`, `MemorySystem::on_pressure` (runs on
any thread, possibly inside a `Drop`).

**Change.** `euc_renderer_vt` only, plus one test helper in `euc_materials/tests/vt.rs` (the
settings struct gained fields). New `src/prefetch.rs` (hints), `src/budget.rs` (the atlas's size
under a budget and pressure, and the `ResidencyManager` charge), `tests/prefetch.rs`,
`tests/budget.rs`; changed `src/system.rs`, `src/cache.rs`, `src/gpu.rs`, `src/shader.rs`
(`VtParams::with_atlas`), `src/twin.rs`, `src/feature.rs`, `src/lib.rs`, `tests/gpu.rs`,
`tests/drive.rs`. `euc_memory` moves from a dev-dependency to a dependency (L0, below the
crate: no new `layers.ron` edge). `renderer.settings.ron`: seven `r.vt.*` keys.

**API.**

```rust
pub struct VtRegion { pub min: [f32; 2], pub max: [f32; 2] }      // texture coordinates
impl VtRegion { pub const WHOLE: Self; pub fn new(..) -> Self; pub fn around(center, radius) -> Self;
    pub fn pages(&self, layout: &VtLayout, mip: u8) -> Option<(u32, u32, u32, u32)>; }
pub struct PrefetchId(pub u64);
pub struct VtPrefetch { pub vt: VirtualTextureId, pub region: VtRegion, pub mip: u8, pub due_frame: u64 }
pub struct PrefetchStatus { pub pages: u32, pub resident: u32, pub due_frame: u64 }  // ready()

impl VirtualTextureSystem {
    pub fn prefetch(&mut self, hint: VtPrefetch) -> Result<PrefetchId, VtError>;
    pub fn replace_prefetch(&mut self, id: PrefetchId, hint: VtPrefetch) -> Result<bool, VtError>;
    pub fn cancel_prefetch(&mut self, id: PrefetchId) -> bool;
    pub fn prefetch_status(&self, id: PrefetchId) -> Option<PrefetchStatus>;
    pub fn set_weight(&mut self, id: VirtualTextureId, weight: f32);   // 1 by default
    pub fn weight(&self, id: VirtualTextureId) -> Option<f32>;
    pub fn set_budget_bytes(&mut self, bytes: Option<u64>);
    pub fn on_memory_pressure(&mut self, level: PressureLevel);
    pub fn applied_pressure(&self) -> PressureLevel;
    pub fn slots_per_side(&self) -> u32; pub fn atlas_side(&self) -> u32; pub fn atlas_bytes(&self) -> u64;
}
pub struct AtlasResize { pub slots_per_side: u32, pub side: u32, pub moves: Vec<(u16, u16)> }
// VtFrame gains `resize: Option<AtlasResize>`, applied before its uploads.
impl VtGpu { pub fn apply(&mut self, ..) -> Result<bool, VtError>;   // true: the atlas changed
    pub fn resize(&mut self, device: &Device, resize: &AtlasResize) -> Result<(), VtError>;
    pub fn with_slots(..); pub fn slots_per_side(&self) -> u32; pub fn atlas_side(&self) -> u32; }
pub struct VtBudget { /* budget bytes, wanted and applied pressure, the recovery clock */ }
pub struct AtlasCharge { /* Arc<ResidencyManager>, the atlas's entry */ }
impl AtlasCharge { pub fn new(manager, format) -> Self; pub fn before_update(&self, &mut VirtualTextureSystem);
    pub fn after_update(&mut self, &VirtualTextureSystem); pub fn detach(self, &mut VirtualTextureSystem); }
pub fn atlas_asset_id(format: VtPageFormat) -> AssetId;
impl VirtualTextures {   // the feature's handle, by texture name
    pub fn prefetch(&self, name: &str, region: VtRegion, mip: u8, deadline_frames: u32) -> Result<PrefetchId, VtError>;
    pub fn replace_prefetch(..); pub fn cancel_prefetch(..); pub fn prefetch_status(..);
    pub fn set_weight(&self, name: &str, weight: f32);
    pub fn set_memory_pressure(&self, level: PressureLevel);          // lock-free
    pub fn follow_memory_pressure(&self) -> SubscriptionId;
    pub fn set_budget_bytes(&self, bytes: Option<u64>);
    pub fn charge_to(&self, manager: Option<Arc<ResidencyManager>>);
}
```

**Steps.**
1. Ranks. A request's rank is a top-mip page first, then every page feedback asks for (coarser
   mips first, in sixteenths of a mip with the weight added, then pixel count, then key), then
   hints' pages (by due frame, then coarse first, then key). With no weights and no hints the
   order is REND-04's exactly.
2. Hints. Each update walks the live hints by due frame, each from the top mip down to its
   own over its region, stopping at half the atlas's slots. A resident page is touched as
   used in the frame before; a missing one is a candidate behind feedback. Hint reads have
   their own allowance (`r.vt.prefetch_max_in_flight`) at `IoPriority::Prefetch` with the
   frames left to the due frame as the deadline; their arrivals are placed after the frame's
   feedback arrivals, into a free slot or one no feedback used in the last 8 frames. A page
   feedback also asks for becomes feedback's (in flight or waiting). A hint ends
   `r.vt.prefetch_hold_frames` after its due frame, or when cancelled; its reads nothing else
   wants are cancelled at the next update. Replacing keeps the handle.
3. Weights. `16 log2(weight)`, rounded, at most 4 mips either way, added to a page's rank and to
   its eviction order (ties among pages last used in the same frame go lowest first: finest
   and lightest), and re-keyed in the cache when the weight changes.
4. The atlas's size. `VtBudget` turns the budget bytes and the applied pressure (soft, hard,
   critical: a share of the budget each) into slots a side, floored at what the pinned top
   mips need. Rising pressure applies at the next update; a lower level applies once it has
   held for `r.vt.pressure_recover_frames`. On a change of side the update evicts least
   recently used pages (never pinned, whenever they were last used) down to the new count,
   moves pages from slots past the end into the lowest free slots, rewrites their table
   entries and reports an `AtlasResize` listing every resident page's old and new slot.
5. The GPU. `VtGpu::apply` resizes first: a new atlas, the pending uploads submitted, one list
   of slot-to-slot copies from the old atlas, the old one destroyed once the GPU is done with
   it; every texture's `VtParams` takes the new slots a side and atlas size and its group the
   new atlas. Nothing waits. The feature sets the bindings' atlas and bumps the revision, so
   materials rebind in the same frame (the feature prepares before them). The CPU twin does
   the same copies.
6. The charge. `AtlasCharge` sets the atlas's budget to `r.vt.texture_budget_pct` of the
   manager's texture budget before each update, and after it admits the atlas's bytes as one
   held `Textures` entry, so other textures are evicted to make room and the manager never
   evicts the atlas.
7. The feature: the handle's calls by name, deadlines counted from the last prepared frame;
   pressure kept in an atomic so a pressure callback takes no lock; counters for hints,
   slots, atlas bytes, resizes and pressure.

**Tests.**
- Units: cache (`shrinking_moves_pages_past_the_end_into_low_free_slots`,
  `a_prefetch_insert_spares_recently_used_pages_and_order_breaks_ties`), budget
  (`pressure_rises_at_once_and_falls_after_the_recovery_frames`,
  `a_budget_caps_the_side_and_pinned_pages_floor_it`).
- `tests/prefetch.rs`: `prefetch_makes_a_destination_resident_before_its_deadline`,
  `a_prefetch_never_starves_feedback` (per frame, no pixel falls back further with a
  whole-texture hint than without), `hints_can_be_replaced_and_cancelled`,
  `residency_replays_the_same_for_a_fixed_feedback_and_hint_stream`,
  `weights_shift_residency_as_expected`.
- `tests/budget.rs`: `pressure_shrinks_the_atlas_without_holes_and_grows_back_after_it_eases`
  (every sample point checked against the reference at the mip it resolves to),
  `resizes_replay_the_same_for_a_fixed_feedback_and_pressure_stream`,
  `the_atlas_is_charged_to_the_residency_manager_texture_budget`.
- `tests/gpu.rs` (lavapipe): `gpu_atlas_resizes_match_the_twin`.
- `tests/drive.rs`: `drive_300_with_hints_and_pressure` (`console_baseline`, the resolve's
  feedback, with hints ahead and under soft then hard pressure, against REND-39's numbers).

**Settings.** `r.vt.prefetch_max_in_flight` (16), `r.vt.prefetch_hold_frames` (120),
`r.vt.texture_budget_pct` (50), `r.vt.pressure_soft_pct` (75), `r.vt.pressure_hard_pct` (50),
`r.vt.pressure_critical_pct` (25), `r.vt.pressure_recover_frames` (120), all read when the
feature is made, like the other caps.

**Done when.** `cargo test -p euc_renderer_vt -p euc_materials`; `cargo run -p xtask --
check-settings`, `check-deps`, `check-server`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.**
- The starvation rule holds as stated, and the drive is no worse than REND-39's.
- No hole on screen under pressure; the top mips stay; the GPU resize never waits.
- Residency replays for fixed feedback, hints and pressure.
- With no hints, weights or pressure, behaviour is REND-04's and REND-39's.

**Built.** As the steps above. Provisional on: REND-04 (done), REND-39 (done).
Choices made here:
- **Deadlines in frames.** The sketch's `prefetch(region, mip, deadline: Deadline)` takes an
  `Instant`-based `Deadline`; the system takes a due frame (the handle a deadline in frames from
  the last prepared frame), because residency must replay for a fixed hint stream and a wall
  clock does not. The IO request still gets a deadline: the frames left.
- **The starvation rule.** A hint never delays a page feedback asks for: its reads have their
  own allowance at a lower IO priority, its arrivals are placed after feedback's, it never
  takes a slot feedback used in the last 8 frames, its resident pages yield to any page
  feedback asks for (they count as used in the frame before), and hints hold at most half the
  atlas. What a hint does take is room from pages feedback has stopped asking for; a view that
  turns back to them reads them again (measured: a pan that wraps round in a 225-slot atlas
  fell back more with a whole-texture hint, so the test runs in an atlas that holds both).
- **Weights are mip offsets.** A weight shifts a texture's pages by `log2(weight)` mips in the
  rank and in eviction order, capped at 4 mips, so it never puts a page ahead of a top mip or
  a hint's page ahead of feedback, and it is deterministic (sixteenths of a mip, an integer).
  Measured: two textures each asking for 1,365 pages of a 225-slot atlas, weights 1:1 keep mips
  1 to 5 against 2 to 5 (ties by key), 4:1 keep mips 1 to 5 against 3 to 5, 1:4 the mirror.
- **The atlas really shrinks.** Under pressure the GPU atlas is reallocated as a smaller square
  of the same slot size, by slot-to-slot copies after the pending uploads, so memory is given
  back; slots keep their indices where they can and only pages past the new end move. Nothing
  waits on the GPU; the old atlas is destroyed once its copies are done. Growing back is the
  same. The default shares give back 25%, 50% and 75% at soft, hard and critical; the
  manager's own pressure handling cannot evict the atlas (its entry is held), so the atlas
  follows pressure itself.
- **Hysteresis by time at a level.** Pressure rising applies at the next update; falling
  applies only once the lower level has held for `r.vt.pressure_recover_frames` (2 s), and the
  clock restarts if the level changes, so a flicker does not reallocate the atlas.
- **The charge is one held entry.** The atlas's bytes are admitted to `ResidencyManager` as one
  `Textures` entry at `Critical` and acquired, so other streamed textures are evicted to fit it
  and the manager never evicts it; the atlas's budget is `r.vt.texture_budget_pct` (50%) of the
  texture budget. A game opts in with `VirtualTextures::charge_to`.
- **Measured.** The drive (`console_baseline`, resolve feedback): near-page latency p95 1 frame,
  0.00% of frames past 2 mips, worst 1 mip, the same with hints ahead (156 hint reads) and under
  soft then hard pressure (3 resizes); REND-39's numbers. Under hard pressure the 225-slot test
  atlas kept every sample within one mip of what it asked; a destination 12 frames away was
  resident in 7; the GPU sampled within 0.0044 of its twin after each resize on lavapipe.

Still open:
- The `vt_residency` view and frame report rows for the new counters are REND-45's.
- Hints are per texture and per rectangle; a camera path is hinted as a stretch at a time and
  replaced as it goes (the drive test does this). Hints over several textures, or a frustum,
  are the caller's to split.
- A page in flight for a hint that feedback then asks for keeps its `Prefetch` IO priority (it
  is placed as feedback's); the read is not re-issued.
- The atlas's budget follows the texture budget's total, not what other textures leave free,
  so the two can together exceed it while other textures are held; the report shows it.
- Person check (delegated, Decision Maker, 2026-12-08, renderer): met; the starvation rule, the default shares (25, 50 and 75% back at soft, hard and critical) and the 120-frame recovery (batch49-ruling-b B7).
- Person check: the resize on hardware other than lavapipe (a 256 MB atlas copied on a
  pressure change): REND-43 (batch49-ruling-b).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-b.md` B7: MARK, with REND-39; record `reviews/done-sweep/REND-42.md`, built in #869 (`74503c14`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). The hardware resize is REND-43's. Every dependency is `done`.

### REND-43 The virtual texturing drive gate on reference hardware

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-39, TERR-06 | todo |

**Scope.** Filed by REND-04, whose drive test is a CPU twin against a modelled device. Run
`drive_300` with the real renderer, terrain's virtual texture and real IO on the console-baseline
reference machine: `vt.page_latency_frames` p95 for near mips, `vt.fallback_frames` and the
feedback and analysis CPU against the budget rows, and add the gate (a protected file). It also records REND-39's resolve-feedback parity against the feedback pass and the material pass's feedback cost on that machine (batch49-ruling-a A1). It also records, on that machine: REND-40's block-page quality and its encode and transcode costs per format; REND-41's grazing virtual texture at each `r.vt.anisotropy` tier, with the colour pass's time at 1 and 8; and REND-42's atlas resize under a pressure change at the default atlas size (batch49-ruling-b B5 to B7).
Person check: the run on the reference hardware.

**Spec.** Performance budgets (the three VT rows); task slicing step 12's gate.

### REND-44 Runtime virtual textures and the stamp queue

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REND-39 | done |

**Scope.** Filed by REND-04. `VirtualTextureSystem::create_runtime` with a `VtPageProducer`
that composes missing pages on the GPU into the slots the system assigns (at most 64 a frame
per producer), `invalidate` for edited regions, and the stamp queue (`stamp`,
`accept_stamps`) for persistent marks from vfx. Terrain's composer (TERR-06) is the first
producer.

**Spec.** "Virtual texturing" (runtime-produced VTs, persistent marks); API sketch.

**Goal.** A crate that owns a texture's content (terrain first, decals later) can have it
streamed like a cooked virtual texture without cooking it: the system decides which pages are
wanted exactly as for a cooked texture, and the owner draws each one on the GPU into the atlas
slot the system gives it, in the frame it is wanted, with no gap on screen. An edit (paint, a
road, a decal) marks a region stale and the region is drawn again in place; a persistent mark
from vfx reaches the textures it lands on, and only a producer that stores marks has its pages
redrawn. For a fixed feedback, hint, invalidate and stamp stream, the decisions replay.

**Read first.** Module spec: "Virtual texturing" (runtime-produced VTs, persistent marks), the
API sketch (`create_runtime`, `invalidate`, `stamp`, `VtPageProducer`, `VtStamp`), the
terrain-foliage row of Integration points and the interface request it answers. REND-04's,
REND-39's and REND-42's Built paragraphs. `euc_renderer_vt`: `src/system.rs` (the update's
steps, ranks, `PageCache` placement), `src/cache.rs`, `src/feature.rs` (`prepare`, `build`),
`src/gpu.rs` (`make_atlas`), `src/prefetch.rs` (`VtRegion`). `euc_renderer/src/graph.rs`
(insertion-point order, `import_texture`, `export_texture`, `PassBuilder::texture`).

**Change.** `euc_renderer_vt` only. New `src/runtime.rs`, `tests/runtime.rs`,
`tests/runtime_gpu.rs`; changed `src/system.rs`, `src/feature.rs`, `src/gpu.rs` (an
uncompressed atlas is also a colour target), `src/lib.rs`, `Cargo.toml` (`euc_math`, L0, for
`WorldPos` and the stamp's vectors: no new `layers.ron` edge). `renderer.settings.ron`: one
`r.vt.*` key.

**API.**

```rust
pub struct VirtualTextureDesc { pub width: u32, pub height: u32, pub format: VtPageFormat,
    pub address: VtAddress, pub fallback: [u8; 8], pub area: Option<VtWorldArea> }
pub struct VtWorldArea { pub min: WorldPos, pub size_m: [f64; 2] }   // ground plane: u along +x, v along +z
pub struct VtStamp { pub decal: AssetId, pub pos: WorldPos, pub normal: Vec3, pub rotation: f32,
    pub size_m: Vec2, pub seed: u32 }                                  // Reflect
pub enum VtCompose { Missing, Stale }
pub struct VtPageRequest { pub key: PageKey, pub why: VtCompose, pub slot: u16,
    pub atlas_origin: [u32; 2], pub slot_texels: u32, pub texel_origin: [i64; 2], pub mip_size: [u32; 2] }
impl VtPageRequest { pub fn texel_uv(&self, i: u32, j: u32, address: VtAddress) -> [f32; 2];
    pub fn uv_rect(&self) -> ([f32; 2], [f32; 2]); }
pub struct VtComposeContext<'a> { pub device: &'a Device, pub shaders: &'a ShaderLibrary, pub frame: u64,
    pub atlas: &'static str, pub atlas_format: Format, pub atlas_side: u32 }
pub trait VtPageProducer: Send + 'static {
    fn compose_pages(&mut self, pages: &[VtPageRequest], graph: &mut RenderGraph, ctx: &VtComposeContext<'_>);
    fn accept_stamps(&mut self, _stamps: &[VtStamp]) -> bool { false }
}
impl VirtualTextureSystem {
    pub fn create_runtime(&mut self, desc: &VirtualTextureDesc, producer: Box<dyn VtPageProducer>) -> Result<VirtualTextureId, VtError>;
    pub fn create_runtime_as(&mut self, id: VirtualTextureId, ..) -> Result<(), VtError>;
    pub fn is_runtime(&self, id: VirtualTextureId) -> bool;
    pub fn invalidate(&mut self, id: VirtualTextureId, region: VtRegion);
    pub fn stamp(&mut self, stamp: VtStamp);
    pub fn compose(&mut self, graph: &mut RenderGraph, ctx: &VtComposeContext<'_>) -> usize;
    pub fn pending_compose(&self) -> usize; pub fn mark_composed(&mut self);
}
// VtFrame gains `composed: Vec<VtPageRequest>`; VtStats gains runtime_textures, composed_total,
// recomposed_total, stale, compose_deferred, compose_dropped_total, stamps_total, stamps_taken_total.
impl VirtualTextures {   // the feature's handle, by name
    pub fn add_runtime(&self, name: &str, desc: &VirtualTextureDesc, producer: Box<dyn VtPageProducer>) -> Result<VirtualTextureId, VtError>;
    pub fn invalidate(&self, name: &str, region: VtRegion);
    pub fn stamp(&self, stamp: VtStamp);
}
pub const VT_ATLAS_NAMES: [&str; 7];   // "vt.atlas0".. in format order
```

**Steps.**
1. Runtime textures. `create_runtime` builds a header from the desc (no file, the layout at
   `r.vt.page_size`) and adds it like a cooked texture, so the page table, hints, weights and
   the atlas's budget all apply unchanged; the producer and the area are kept beside it.
   Block formats are refused: producers draw, and a block atlas is not a render target.
2. Placement. The update ranks a runtime texture's wanted pages (the top mip, feedback's chains,
   hints' pages) with the same `Rank` as a read, but takes them out of the read queue: no page
   source sees them. After the frame's arrivals are placed, each runtime texture's missing pages
   get a slot by rank (`insert_with`, the same eviction rules, hints never taking a slot
   feedback used in the last 8 frames), the table entry is set in the same update, and the
   page goes on the producer's list, at most `r.vt.max_composed_per_frame` (64) a texture.
3. Stale pages. `invalidate` marks every resident page of every mip the region touches; a
   stale page is drawn again in its own slot, after the texture's missing pages and under the
   same cap, those a view samples now first, then coarse first, then key. An evicted page
   stops being stale.
4. Stamps. `stamp` queues; the next update hands the frame's stamps, in order, to each runtime
   texture with an area that a stamp's footprint touches (the square that holds the footprint
   at any rotation), in texture order. A producer that takes them has the footprints'
   regions invalidated; one that refuses changes nothing.
5. The graph. In the frame's first non-shadow view, the feature imports each format's atlas
   that has pages to compose (`vt.atlas<i>`, `ShaderRead`), hands the pages to the producers
   (`VirtualTextureSystem::compose`), and exports it back to `ShaderRead`, so the producers'
   passes are never culled. Producers add passes at `PreDepth`; the graph orders insertion
   points before views, so they run before any material samples the atlas. Uploads written in
   `prepare` land before them.
6. Take-back. Pages a frame handed out but no graph drew (no view built) are taken back at the
   next update: a missing page leaves its slot and the table, a stale page stays stale.
7. The GPU. An uncompressed atlas is made with `COLOR_TARGET` as well. Counters: `vt.runtime_textures`,
   `vt.composed`, `vt.recomposed`, `vt.stale`, `vt.compose_deferred`, `vt.compose_dropped`,
   `vt.stamps`, `vt.stamps_taken`.

**Tests.**
- Units (`src/runtime.rs`): block formats and empty areas refused, a request's slot, texel
  origin, address and texture-coordinate rectangle, a stamp's region.
- `tests/runtime.rs`: `the_top_mip_is_composed_at_once_and_stays`,
  `block_formats_and_foreign_formats_are_refused`,
  `missing_pages_compose_coarse_first_up_to_the_cap`,
  `invalidate_composes_a_region_again_in_its_own_slots`,
  `stale_pages_wait_behind_missing_ones_and_the_cap`,
  `hints_compose_runtime_pages_ahead_of_feedback`,
  `stamps_reach_the_textures_they_land_on_and_stale_their_pages`,
  `pages_no_frame_drew_are_taken_back`, `runtime_and_cooked_textures_share_the_atlas`,
  `runtime_decisions_replay`.
- `tests/runtime_gpu.rs` (lavapipe): `a_producer_composes_every_page_where_the_table_says`: a
  renderer with the feature and a producer that draws each page's texture coordinates; every
  texel of every page's slot, border included, is what a cook of the same picture holds
  (within one code), the table names the slot, an invalidated half is drawn again in the same
  slots and the other half is untouched, and a stamp's pages are drawn again.

**Settings.** `r.vt.max_composed_per_frame` (64, 1 to 256), read when the feature is made, like
the other caps.

**Done when.** `cargo test -p euc_renderer_vt -p euc_materials`; `cargo run -p xtask --
check-settings`, `check-deps`, `check-server`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.**
- No page source ever sees a runtime page; cooked textures behave as before (REND-04, REND-39,
  REND-42 tests unchanged).
- A page's table entry and its composing pass are in the same frame, and the pass runs before
  any material samples the atlas; a frame that drew nothing hands nothing out for good.
- The cap holds per producer, and stale pages never delay missing ones.
- A refused stamp invalidates nothing; decisions replay.

**Built.** As the steps above. Provisional on: REND-39 (done).
Choices made here:
- **Compose in the frame it is wanted.** A missing runtime page gets its slot and its table
  entry in the update and is drawn by the frame's own graph at `PreDepth`, before any
  material samples, so it is shown in the frame it is placed, where a read takes at least a
  frame. The cost is the take-back rule (step 6) for a frame no view built.
- **Stale pages are drawn in place.** Recomposing into the slot the page already has means no
  spare slot and no table change; the old content shows until the new is drawn, and the
  passes run before any sample in the frame, so a frame never mixes the two.
- **Stale after missing.** A missing page shows a coarser mip; a stale one shows the right mip
  with old content, so missing pages go first under the cap.
- **Producers find the atlas by name.** The context carries the graph name (`vt.atlas<i>`), not
  a handle, so the passes of several producers sharing a format's atlas chain in the order
  they were added.
- **Uncompressed only.** Runtime textures must be RGBA8 (linear or sRGB) or RGBA16F; they share
  that format's atlas with cooked textures. Composing to BC on the GPU is not built.
- **Departures from the sketch.** `create_runtime` returns `VtError` like the rest of the
  system (the sketch's `RenderError`); the producer is `Send + 'static`, not `Sync` (the
  feature keeps it behind its lock); the compose context is `VtComposeContext` (device,
  shaders, frame, the atlas's graph name, format and side), not the renderer's
  `FrameContext`, which a feature never has at build time; the stamp's seed is a `u32`,
  because reflection has no 64-bit integers; and `VirtualTextureDesc` names the world
  rectangle a texture covers (`VtWorldArea`), which the sketch leaves unsaid and stamps need.
- **Measured** on lavapipe: 85 pages composed over two frames (64 then 21), every texel of every
  slot within one code of the cook's texture coordinates; the invalidated half redrawn in
  place in one frame.

Still open:
- Terrain's composer (TERR-06) is the first real producer; until then only the tests'.
- A stamp's footprint is taken as the square that holds it at any rotation, so a long thin
  stamp invalidates more pages than it covers.
- The atlas is imported into the graph only in frames with pages to compose; a producer whose
  passes need other graph resources (a height map, say) looks them up by name itself.
- No GPU-side BC compression of composed pages.
- Person check: none.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 12: MARK; built in #1002 (`4a6d80cb`); retro read and its code-pin rows approved in this ruling; the web-storage cover it left stale regenerated in #1034; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

### REND-09 Async compute scheduling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-11b | todo |

**Scope.** The graph assigns compute passes to the async queue on native backends with cross-queue
barriers. Gate: GPU time at least 8% lower on the benchmark.

**Spec.** Task slicing step 9.

### REND-10 Compact static instances and origin rebasing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MATH-06 | done |

**Goal.** A streaming world's static instances (most of what is resident) cost 32 bytes each
to keep and to upload, where the full layout costs 160, and a move of the scene origin costs
one small table entry per streaming cell, not a re-upload of every instance. On the frame the
origin moves nothing jumps and nothing ghosts: the picture is the one a renderer that had the
new origin all along draws.

**Read first.** Module spec: GPU scene, Data formats and schemas (the compact layout), What to
build items 8 and 9, RENDER-D5, the Precision row of Testing. `src/scene.rs` (slots, deltas,
`rebase`), `src/renderer.rs` (`set_origin`, the previous camera), `src/shaders.rs`
(`SCENE_WGSL`: the columns every feature crate's shaders read), `tests/external_origin.rs`.
`euc_math/src/world_quant.rs` (`CellFrame`, `QuantizedWorldPos`), `quant.rs`
(`QuantizedQuat`). World partition: `euc_world/src/origin.rs`, `OriginShift` in `types.rs`,
the invariant "`OriginShift` is applied by every consumer in the same tick it is published".
`engine/layers.ron`: `euc_renderer` and `euc_world` are both layer 3 with no peer edge, so the
renderer takes the origin as a `WorldPos` and never names `OriginShift`.

**Change.** `euc_renderer`: `src/static_instance.rs` (new), `src/scene.rs`, `src/renderer.rs`,
`src/settings.rs`, `src/lib.rs`, `tests/static_instances.rs` (new). `renderer.settings.ron`:
`r.scene.compact_static`. No other crate changes: the columns shaders read keep their layout.

**API.**

```rust
pub const STATIC_INSTANCE_BYTES: u64 = 32;
pub const STATIC_CELL_STRIDE: u64 = 32;
pub const MAX_STATIC_CELLS: u32 = (1 << 20) - 1;
pub const STATIC_FLAG_MASK: u32 = (1 << 12) - 1;

pub struct StaticInstance(pub [u32; 8]);
pub enum NotCompact { Scale, OutsideCell, Flags }
impl StaticInstance {
    pub fn encode(desc: &InstanceDesc, frame: &CellFrame, cell: u32) -> Result<Self, NotCompact>;
    pub fn desc(self, frame: &CellFrame) -> InstanceDesc;
    pub fn position(self, frame: &CellFrame) -> WorldPos;
    pub fn quantized_position(self) -> QuantizedWorldPos;
    pub fn rotation(self) -> Quat;
    pub fn scale(self) -> f32;
    pub fn geometry(self) -> GeometryId;
    pub fn material(self) -> MaterialId;
    pub fn cell(self) -> u32;
    pub fn flags(self) -> u32;
    pub fn max_position_error_m(frame: &CellFrame) -> DVec3;
    pub const MAX_ROTATION_ERROR_DEGREES: f32;
}
pub const STATIC_EXPAND_WGSL: &str;

pub struct StaticCellId { /* index, generation */ }
pub struct SceneRebase { pub from: WorldPos, pub to: WorldPos, pub revision: u64 }
impl SceneRebase { pub fn delta(&self) -> Vec3; }

impl GpuScene {
    pub fn add_static_cell(&mut self, frame: CellFrame) -> Result<StaticCellId, RenderError>;
    pub fn remove_static_cell(&mut self, cell: StaticCellId) -> u32;
    pub fn static_cell_frame(&self, cell: StaticCellId) -> Option<CellFrame>;
    pub fn static_cell_len(&self, cell: StaticCellId) -> Option<u32>;
    pub fn static_cell_count(&self) -> u32;
    pub fn spawn_static(&mut self, cell: StaticCellId, desc: InstanceDesc)
        -> Result<InstanceId, RenderError>;
    pub fn is_compact(&self, id: InstanceId) -> Option<bool>;
    pub fn static_instance(&self, id: InstanceId) -> Option<StaticInstance>;
    pub fn compact_len(&self) -> u32;
    pub fn set_compact_static(&mut self, on: bool);
    pub fn origin_revision(&self) -> u64;
    pub fn last_rebase(&self) -> Option<SceneRebase>;
}
// SceneStats gains compact_instances, static_cells and expanded_slots.
// RendererSettings gains compact_static (`r.scene.compact_static`).
```

**Steps.**
1. `StaticInstance`: eight words. The position is `QuantizedWorldPos` at `QuantBits::U24` in
   the cell's `CellFrame` (24 bits across the cell on X and Z, 30 bits over the frame's
   vertical range), the rotation a 47-bit `QuantizedQuat`, then one `f32` scale, geometry,
   material, a 20-bit cell index and 12 flag bits. `encode` refuses what does not fit.
2. `GpuScene` keeps a slot as either a compact record or the index of a full instance, and a
   table of static cells (frame and members). `spawn_static` stores compact when the record
   fits and `r.scene.compact_static` is on, full otherwise; either way the id, the slot and
   every `GpuScene` call behave as before. A change a record cannot hold (`set_transform`,
   `teleport`, `set_skin`, overrides other than the default, a skinned geometry, flags past 12
   bits) moves the instance to the full layout in its slot. `remove_static_cell` despawns the
   cell's instances, as when its streaming cell unloads.
3. Upload: a changed compact slot sends its 32-byte record and its slot number; a slot a full
   instance took over from a compact one gets the empty record. The GPU keeps the cell table
   (per cell: the frame's origin from the scene origin, and the two step sizes).
   `STATIC_EXPAND_WGSL` (one compute dispatch, straight after the uploads) writes the
   transform, previous transform, bounds, info and default overrides of each listed slot, so
   every shader keeps reading the columns it reads today. Without compute, or with fewer than
   nine storage buffers a stage, the CPU expands the same records into the same columns.
4. `rebase`: the cell table is written again and the expansion runs over every slot; full
   instances are re-uploaded from their `f64` poses as before. Previous transforms move with
   the current ones. `origin_revision` and `last_rebase` tell a feature that keeps
   origin-relative state across frames that the origin moved.
5. `Renderer`: `set_origin` and the renderer's own 2,048 m rule both go through `rebase`; the
   previous camera is kept in `f64` and its matrix is built against the new origin, so motion
   vectors see no motion from the move.

**Tests.** `src/static_instance.rs`: a record is 32 bytes and round-trips every field, 100 km
out, within half a step and the quaternion's bound; what does not fit is refused; the empty
record; a cell entry. `tests/static_instances.rs` (lavapipe; they return early with no
adapter): 2,000 compact instances 100 km from the world origin read back from the GPU against
their `f64` positions and against the full layout; bytes uploaded per instance; an origin
move uploads one entry per cell plus the full instances, changes no instance's world
position by more than an `f32` step, and moving back restores the same bits; changes a
record cannot hold; sixty random steps of spawns, despawns, moves, cell removals, buffer
growth and origin moves with every column checked against the CPU after each upload, on the
GPU expansion, the CPU expansion and with the setting off; the frame of an origin move and
the frame after it are byte-equal to the frames of a renderer that never moved; the compact
and full layouts draw the same picture.

**Settings.** `r.scene.compact_static` (new, live, default on): off stores every static
instance in the full layout, for comparing the two.

**Done when.** `cargo test -p euc_renderer` and `cargo run -p xtask -- ci` pass.

**Review.** No shader outside `euc_renderer` changes and `SCENE_WGSL` is untouched. A move of
the origin does no CPU work per static instance on the GPU path. The expansion never writes a
slot that holds a full instance.

**Built (review).** As above. Provisional on: MATH-06 (review), WPART-07 and WPART-14
(review). Measured on lavapipe: 100 km from the world origin, within 700 m of the scene
origin, the worst distance between a compact instance on the GPU and its `f64` position is
28 µm (43 µm against the full layout), where an `f32` world position steps by 7.8 mm; a
1.1 km origin move changes no instance's world position by more than 34 µm, uploads 192
bytes of cell table for 3,000 static instances, and the frames after it are byte-equal to a
renderer's that never moved. Choices made here:
- **One WP, not two.** The outline suggested the layout and the shift handling might be two
  pieces. They are one mechanism: the cell table that makes a record small is what makes a
  shift cheap, and neither is testable without the other.
- **Expanded into the existing columns, not read in place.** Twenty-seven shader sites in six
  crates index `transforms`, `bounds` and `instance_info` directly, and three other sessions
  are changing those crates now. A compute pass that fills the same columns changes none of
  them. The cost is that the GPU holds 32 + 160 bytes for a static instance until shaders
  read through accessors (see Still open); the CPU copy, the upload and the rebase are at
  their final cost today.
- **24/24/30 position bits, not 16.** The module spec said 16 bits a horizontal axis (2 mm in
  a 128 m cell). `QuantBits::U24` fits the same 32 bytes and gives 4 µm across a 128 m cell
  and 31 µm across a 1 km one, so static props placed against each other do not show
  millimetre gaps and the cell size is not tied to the precision.
- **An exact `f32` scale and 12 flag bits**, where the spec said `f16` and 16. A half-float
  scale moves the far corner of a 10 m mesh by 2.4 mm; the instance flags use 4 bits today,
  and flags past 12 put the instance in the full layout.
- **A 20-bit cell index**: about a million static cells, against `world.max_resident_cells`
  of 6,000.
- **What does not fit is stored full, not refused.** Non-uniform, zero or negative scale, a
  position outside the cell's frame, and a skinned geometry spawn in the full layout through
  the same call and stay members of the cell. A level designer's stretched rock works; it
  just costs more.
- **Full instances are re-uploaded on a move, not shifted on the GPU.** Subtracting a delta
  from `f32` translations rounds and the error adds up over shifts. Their `f64` poses are on
  the CPU, and there are few of them.
- **The scene's state is a function of the origin.** Moving the origin away and back gives
  the same bits (tested), so no error builds up over a long session.
- **The renderer keeps its own 2,048 m rule when nobody sets the origin.** The module spec
  says the renderer never rebases on its own; that holds once `set_origin` has an owner. A
  game without world partition, the studio's previews and tests have none, and without the
  rule they would lose precision far from the world origin.
- **The cell is the renderer's own handle (`StaticCellId` over a `CellFrame`)**, since the
  layer map gives the renderer no edge to `euc_world`. A game's client maps a streaming
  cell to it when the cell activates.
- **Vertical precision follows the frame.** A step number is centred on the frame's
  reference height before it becomes a float, so heights near it keep every bit; 2 km above
  or below it the `f32` sum is good to 0.12 mm. `CellFrame::with_vertical_half_range` and a
  reference height near the cell's content keep it far below that.
- **CPU reads decode in `f64`.** `transform`, `bounds` and `slot_bounds` of a compact
  instance come from its record and frame on the CPU and agree with the GPU within an `f32`
  step. CPU culls that walk every slot (lighting's shadow casters, translucency) pay a
  decode per static instance; GPU culling reads the columns.
- CPU memory for a compact instance is 40 bytes for its slot, 8 for its id and 8 in its
  cell's member list, against about 200 for a full one.

Still open:
- **Nothing in the engine feeds `set_origin` or `spawn_static` yet.** `euc_client` does not
  link `euc_world`. The game client, or a later client WP, passes
  `WorldPartition::local_origin()` to `Renderer::set_origin` before `render` in the tick the
  `OriginShift` is published, and spawns a cell's static meshes with `spawn_static` when it
  activates. Terrain, foliage and geometry's instanced draws (other sessions) do not use
  compact instances.
- **GPU memory.** Shaders reading a static instance's record in place (accessor functions in
  `SCENE_WGSL` and every site moved to them) would drop the 160 expanded bytes. That is a
  change across all feature crates and wants its own WP once the P4 work in them lands.
- **Features with origin-relative history.** Every feature crate rebuilds its origin-relative
  data from `f64` each frame today (checked by reading; VFX keeps its own origin), and
  screen-space history is reprojected through the previous camera. A feature that later keeps
  world-space history must watch `origin_revision`. No test here draws lighting, post or VFX
  across a shift.
- `bench_rebase` (16M instances in 1.5 ms of GPU time) is not built: it needs real hardware.
- The module spec's precision row (a 1 mm checker, FLIP, 600 frames of camera motion) is not
  built as written; the tests here measure positions and compare frames byte for byte.
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-22): a run on real GPU hardware (the tests ran on lavapipe only), including a backend where the expansion's nine storage buffers a stage are not available.
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-22): a look at a streaming world across an origin shift with TAA, shadows and GI on.
- Person check (delegated, Decision Maker, 2026-11-22): the choices above that depart from the module spec's Data formats text (bit
  widths, the scale, the renderer's own rule): accepted, each reasoned and no less precise; the module
  spec matches (`renderer.md`:564; `reviews/done-sweep/batch23-ruling-b.md` B5).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-b.md` B5, marked with WPART-07, with REND-31 filed, one Person check made (delegated) and one carried to VER-20 and VER-23; record `reviews/done-sweep/REND-10.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### REND-11 Topology cache

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-06 | done |

**Goal.** A frame whose graph has the same shape as the last one reuses the last compile: the
order, culling, lifetimes, aliasing, barriers and the graph dump are worked out once per
topology, and a steady frame only runs the passes' setups, checks the shape and hands this
frame's executors and imported handles to the kept schedule. A changed shape (a pass, a
resource, a size, a view, an option) compiles cold, exactly as today. Gate: the compile rows
of the Performance budgets (300 passes: a hit ≤ 50 µs, cold ≤ 0.8 ms).

**Read first.** Module spec: How it works ("Topology cache", "Barrier placement",
"Aliasing"), Performance budgets (the two compile rows), RENDER-D1, task slicing step 13.
`src/graph.rs`: `RenderGraph::compile`, `CompiledGraph` and every reader of its fields
(`to_json`, `resolve`, `record_items`, `close_splits_across`, `finish_execution`),
`ResourcePool`. `src/renderer.rs` (`render`: build, compile, `to_json`, `FrameReport`).
`tests/bench_rebase.rs` for the bench shape (VER-26's `bench::exclusive`),
`verify/baselines/reference/euc_renderer.json` (the two rows already have entries, with no
samples).

**Change.** `euc_renderer`: `src/graph.rs` (the schedule split out of `CompiledGraph`, the key,
`GraphCache`, `compile_cached`), `src/renderer.rs` (a `GraphCache` per renderer), `src/lib.rs`
(exports), `tests/graph_cache.rs` (new), `tests/bench_graph_compile.rs` (new). No feature,
shader or RHI change; `compile` keeps its signature and result.

**API.**

```rust
/// Compiled schedules kept across frames, keyed by the graph's topology.
#[derive(Default)]
pub struct GraphCache { /* the last key and its schedule */ }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GraphCacheStats { pub hits: u64, pub misses: u64 }
impl GraphCache {
    pub fn new() -> Self;
    pub fn stats(&self) -> GraphCacheStats;
    pub fn clear(&mut self);
}
impl RenderGraph {
    /// As `compile`, reusing `cache`'s schedule when the topology is the one it holds.
    pub fn compile_cached(self, options: &CompileOptions, cache: &mut GraphCache)
        -> Result<CompiledGraph, RenderError>;
}
impl CompiledGraph {
    /// Whether this graph's schedule came from the cache.
    pub fn cache_hit(&self) -> bool;
}
```

**Steps.**
1. Split `compile` in two: running the setups (per frame: they make the executors and declare
   the accesses) and working out the schedule from the declarations (order, culling,
   lifetimes, usage, slots, barriers, hazards, the passes' and resources' compiled records,
   the alias report). `CompiledGraph` holds the schedule behind an `Arc`, beside what is this
   frame's alone: the executors, the attachments and each resource's origin (the imported
   handles). `close_splits_across` copies the schedule on write.
2. The key is the exact byte stream of everything the schedule reads, not a hash of it, so two
   topologies never share a schedule: the options; the views; per resource its name, view,
   kind and description, origin kind and imported state or access (not the handle), final
   version and export; per pass its name, insertion point, kind, view, order, side effect,
   cost hint and accesses (resource, version, usage), and its targets' textures and
   read-only flag. A graph with declaration errors is never cached.
3. `compile_cached`: run the setups, write the key into the cache's kept buffer, and on a match
   assemble the result from the kept schedule; otherwise work the schedule out, keep it with
   its key and count a miss. One schedule is kept (the last); a renderer alternating between
   two shapes misses each time, which the stats show.
4. `to_json` builds the dump's body once per schedule and adds the frame number.
5. `Renderer::render` compiles through its cache.

**Tests.** `tests/graph_cache.rs`: a deferred-like graph of several views compiled through a
cache twice gives the same execution order, culled set, barriers, slots, final barriers and
dump (apart from the frame) as compiling it cold, and the second is a hit; a hit's executors
are this frame's (each records a marker) and its imported handles are this frame's (a new
imported texture of the same description resolves to the new one); each of a resized
texture, an added pass, a changed access, an imported texture's new state, another view and
other options misses; an invalid graph is not cached; validation hazards still fail on a hit.
The renderer's frame tests keep passing with the cache on. `tests/bench_graph_compile.rs`:
`bench_graph_compile_cached` and `bench_graph_compile_cold`, 300 passes over 4 views (75
each: chains of transient textures, imported buffers, history pairs and an exported output),
timing `compile` alone, ignored, run by hand in release.

**Settings.** None: the cache costs one key's bytes and one schedule, and a cold compile is
the same code as today.

**Done when.** `cargo test -p euc_renderer`; the two benches run in release under their hard
limits on the container; `cargo run -p xtask -- ci`.

**Review.** A hit and a cold compile of the same graph agree in every field a reader uses;
nothing per frame (executors, handles, attachments' load ops and clear values) leaks from the
frame that filled the cache.

**Spec.** Task slicing step 13.

**Built (review).** As the Steps say, in `src/graph.rs`: `Schedule` (private) holds what a
compile works out from the declarations, `CompiledGraph` holds it in an `Arc` beside this
frame's executors, attachments and resource origins, and `compile` and `compile_cached` share
one path (`compile_with`). `Renderer` keeps one `GraphCache` and reports it through
`Renderer::graph_cache_stats`. Two more changes the hit needed: the graph's name table is a map
per scope (the graph's own, then one per view), so `PassBuilder::texture` and `buffer` look a
name up by `&str` without building a scoped `String`; and the setup loop lends each pass its
name instead of cloning it and sorts the declaration order with an unstable sort made total by
the index.

Measured on the 4-vCPU cloud VM, release, `bench_graph_compile` (300 passes over 4 views, 75
each: chains of transient textures of two sizes that alias, an imported buffer, a history pair
and an exported output), 15 samples, compile alone:

| | Median | Target | Hard limit |
|---|---|---|---|
| `bench_graph_compile_cached` (a hit) | 0.12 ms | 0.05 ms | 0.15 ms |
| `bench_graph_compile_cold` | 1.04 ms | 0.8 ms | 2 ms |

Both are within their hard limits and over their targets, on a machine that is not the
reference class, so no baseline is written. Of a hit's 0.12 ms, about 0.05 ms is dropping the
frame's `RenderGraph` (its names and closures), measured alone; the setups make up most of the
rest. In the renderer's steady frame (`bench_frame_steady_state`, release) every measured frame
hits, the compile zone allocates 48 times where it allocated 581, the frame 453 where REND-30
left 999, and `Renderer::render` takes 0.37 ms (median) where it took 0.47 ms.

Provisional on: nothing (REND-06 is `done`).

Choices:
- **An exact key, not a hash.** The key is the bytes `Hash` writes for everything the schedule
  reads (a `Hasher` that appends them), compared whole. It costs a few kilobytes per graph and
  no collision can hand a frame another topology's barriers.
- **One schedule kept.** The renderer builds one graph a frame, and its shape changes when
  views or features change, not back and forth. A game that alternates shapes every frame sees
  only misses in `graph_cache_stats`; a small set keyed the same way is the change if one does.
- **Setups still run every frame.** They make the frame's executors and capture its values,
  and their declarations are the key, so the cache cannot skip them. A feature that wants its
  setup off the per-frame path keeps its state on the feature, as REND-30's did.
- **Handles are each frame's.** The key holds an imported resource's kind and state, not its
  handle; `resolve` reads this frame's origins, so a buffer recreated at the same size reuses
  the schedule and binds the new buffer.
- **The dump.** `to_json` makes its body once per schedule and adds the frame number, so the
  renderer's per-frame dump costs one string, not a walk of the graph.

Still open:
- The hit's target (50 µs): reusing the graph's storage from frame to frame (names, passes,
  infos) instead of building and dropping a `RenderGraph`, which also takes the build zone's
  allocations. A follow-up if the reference machine misses the target.
- `FrameReport::passes` and `culled` still copy every pass name each frame.
- The parallel path's `close_splits_across` copies a shared schedule once a frame when a split
  crosses lists; caching per list count would avoid it.

Person check (delegated, Decision Maker, 2026-11-28): the baselines are carried to VER-20, reviews/done-sweep/batch27-ruling-C.md P4; the second line needs nothing:
- No baseline is written for the two rows (the VM is not the reference class); the medians
  above are on the record.
- No shader, pipeline or settings change.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, on a code read of #697 (no B or S) and the release benches in `ci-logs/done-sweep/extra-b27-benches-2.log` (cached 0.127 ms, cold 1.069 ms); carry: the reference baselines to VER-20 (P4); record `reviews/done-sweep/REND-11.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### REND-12 v3: GPU-generated passes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | REND-11, RHI-18 | todo |

**Scope.** Work-graph passes, sampler-feedback VT, adaptive refresh per view, a budget scheduler
that predicts feature cost.

**Spec.** Evolution path v3.

### REND-13 Mirrored instances

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** Instances with a negative-determinant transform (mirrored prefabs, glTF nodes with
negative scale) show their outer faces. Today a mirror flips the winding while every pipeline culls
back faces with counter-clockwise fronts, so the outer faces are culled and the far inner faces
draw; `front_facing` and the resolve's `bary.front` are wrong for two-sided materials too. Raster
and resolve share the bug, so their comparisons pass.

**Steps.** 1. `GpuScene` sets `FLAG_MIRRORED = 8` when det(3×3) < 0, on spawn and in
`set_transform`; `SCENE_WGSL` publishes it as `INSTANCE_MIRRORED`. 2. `DRAW_BINS` goes from 2 to
4: static and skinned, each upright and mirrored; geometry's `DEBUG_DRAW_BINS` (now 2 and 3) moves
after the new bins. 3. The mirrored bins draw with `FrontFace::Cw` pipeline variants, in the PSO
manifest, with `PsoCook` in parity. 4. The resolve's front-facing is `(det > 0) != mirrored`.
5. Id rasters split clusters by upright or mirrored as well as one- or two-sided.

**Tests.** `mirrored_instances_show_their_outer_faces`: a mirrored cube matches an unmirrored twin
in id coverage, depth and normals. `resolve_matches_the_raster_gbuffer` gains a check that on
Glow's pixels `dot(n, camera − world) > 0` in both runs. A unit test that the flag follows the sign
of the determinant.

**Done when.** `cargo test -p euc_renderer -p euc_geometry -p euc_materials`; `cargo run -p xtask -- ci`.

**Review.** Renderer spec Implementation status and the renderer row in `progress.md`. Decided in
`reviews/mat03-mat07-mirrored-decisions.md` item 3.

**Done.** Marked by the owner: set in c66a4bc1 (#156), whose body named the change and offered its revert, and merged by the owner. No review of the merged code (#155) is recorded. Its tests pass on main a22556d5 (`reviews/done-sweep/conformance-ruling-3.md` C8).

### REND-14 Translucency queue

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-07 | done |

**Goal.** Translucent work from every feature is ordered per object in one place. Today each
feature draws its own translucent pass at `Translucency`, so the order between features is the
feature order: glass (`renderer.translucency`) always draws before particles, and a particle
behind a window draws over it. After this WP the renderer owns a per-view translucency queue: a
feature submits items, each with a sort key measured one way for everyone, and the renderer
sorts them and records them back to front in one pass, merging neighbours a feature says can
share a draw. Glass is the first source. Fixed layers sit around the sorted items: a `Before`
layer (water surfaces and similar, which a distance key cannot order) and an `After` layer (a
low-resolution or order-independent composite, VFX-13). Decided in
`reviews/rend07-scope-decisions.md` item 4.

**Split.** The outline was L: the queue, glass on it, and every other translucent feature moved
onto it. This WP is the queue and glass (M). Particles submitting one item per emitter is
**VFX-26** (outline, in the VFX build spec): its draws, gather and sort live in `euc_vfx`, and
its soft-particle depth read has to work inside the queue's pass. Water and hair submit when they
exist. Until VFX-26, particles draw after the queue's pass by feature order, as they do now.

**Read first.** Renderer module spec: Visibility buffer and deferred hybrid pipeline, the
translucency and forward lighting Implementation status (REND-07, LGT-14). REND-07 and REND-16
above. `euc_renderer/src/translucency.rs` (`order`, `runs`, `TranslucencyFeature::build`),
`feature.rs` (`BuildContext`, `ResourceUse`, `UseKind`, `order_features`), `graph.rs`
(`add_pass` runs `setup` at compile time; `PassBuilder`, `PassContext`), `renderer.rs` (the
per-view build loop), `tests/translucency.rs`. VFX's `feature.rs` (how particles sort and draw
today) and the VFX build spec's VFX-13, for what must plug in later. Environment's ENV-15 (fog on
translucent surfaces is a call in each source's shader, `env_fog_apply`, not the queue's).

**Change.** `euc_renderer`: `src/translucency.rs` (the queue, its order and merge rules, glass
moved onto it), `src/feature.rs` (`BuildContext::translucent`), `src/renderer.rs` (one queue per
view, cleared before the view's features build, late items counted), `src/lib.rs` (exports),
`tests/translucency.rs`. Docs: this WP, the renderer module spec's Implementation status,
`progress.md`, the VFX build spec (VFX-26). No shader, material, VFX or setting change.

**API.**

```rust
// euc_renderer::translucency
/// Features that submit declare `UseKind::Modify` on it at `Translucency`; the renderer's
/// translucency feature declares `Read`, so every submitter builds first.
pub const TRANSLUCENT_QUEUE: &str = "renderer.translucent_queue";

pub enum TranslucentLayer { Before, Sorted, After }

/// How the queue measures depth, the same for every source: squared distance from the eye in a
/// perspective view, view depth in an orthographic one (REND-07's `order` key).
pub struct SortView { pub eye: Vec3, pub forward: Vec3, pub orthographic: bool }
impl SortView {
    pub fn new(view: &View, scene: &GpuScene) -> Self;
    pub fn depth(&self, centre: Vec3) -> f32; // larger draws first
}

pub struct TranslucentItem {
    pub layer: TranslucentLayer,
    /// `SortView::depth` of the object's centre; ignored in `Before` and `After`.
    pub depth: f32,
    /// Ties, lower first: an `InstanceId`, an emitter id, or a fixed layer's order.
    pub tie: u64,
    /// Adjacent items of one source with the same batch are recorded as one span.
    pub batch: Option<u64>,
    /// Handed back to the source's recorder.
    pub payload: u32,
}

/// Records one span: the payloads of adjacent items, in queue order.
pub type TranslucentRecorder = Box<dyn FnMut(&mut PassContext<'_>, &[u32]) + Send>;
/// Declares the source's reads in the queue's pass and returns its recorder.
pub type TranslucentSetup = Box<dyn FnOnce(&mut PassBuilder<'_>) -> TranslucentRecorder + Send>;

pub struct TranslucentQueue { /* per view, interior mutability */ }
impl TranslucentQueue {
    pub fn submit(&self, name: &'static str, setup: TranslucentSetup,
                  items: Vec<TranslucentItem>);
    pub fn len(&self) -> usize;
}

/// The queue's order and spans as pure functions, the CPU reference the tests use.
pub fn queue_order(items: &[(usize, TranslucentItem)]) -> Vec<usize>;
pub fn queue_spans(items: &[(usize, TranslucentItem)], order: &[usize]) -> Vec<(usize, usize)>;

// euc_renderer::feature
pub struct BuildContext<'a> { /* .. */ pub translucent: &'a TranslucentQueue }
```

**Steps.**
1. `queue_order`: layer, then (in `Sorted`) depth largest first by `total_cmp`, then `tie`, then
   the source's submission index, then the item's index. `queue_spans`: runs of adjacent items
   from one source with equal `Some` batch. Both pure and unit tested.
2. `TranslucentQueue`: a `Mutex` of sources (name, setup, items). The renderer holds one, empties
   it before each view's features build and, after they have, counts what is left as
   `translucent.queue_late` (a feature that submits without declaring `TRANSLUCENT_QUEUE`, or
   in a view the queue does not draw, such as a shadow view) and drops it.
3. `TranslucencyFeature` declares `Read` on `TRANSLUCENT_QUEUE`. In `build` it culls and sorts
   glass as before, submits one item per instance (depth from `SortView`, tie the `InstanceId`,
   batch the index of its `DrawKey` among one-sided keys, none for two-sided), takes every
   source's items, orders them and computes the spans. With no item at all it adds no pass, as
   before. Otherwise it adds one pass, `renderer.translucency`, with `scene.hdr` loaded and
   `gbuffer.depth` as the read-only depth: each source's setup declares its reads, then the
   executor begins the render pass once and calls each span's recorder in order.
4. Glass's recorder draws a span as REND-07 drew a run: its items are adjacent in glass's own
   sorted list, because the queue's order restricted to glass is REND-07's order (same key, same
   tie), so a span is `first..first + count` of the list. A two-sided instance still draws its
   back faces, then its front.
5. Counters: `translucent.queue_items`, `translucent.queue_sources`, `translucent.queue_spans`,
   `translucent.queue_late`; REND-07's counters keep their meaning.

**Tests.**
- Unit (`translucency.rs`): `queue_order` sorts by layer, depth and tie whatever the submission
  order; `Before` and `After` ignore depth; equal keys fall back to source then item index; spans
  never cross sources, never merge `None` batches, and for one source equal REND-07's `runs` on
  the same keys.
- `tests/translucency.rs` (lavapipe; numbers):
  `a_source_between_two_panes_blends_between_them`: two glass panes at 5 m and 15 m and a test
  source's quad at 10 m over one pixel, each a flat colour: the pixel equals the CPU `over` chain
  far pane, quad, near pane (within 1/255), and differs from the old order's chain.
  `queue_records_sources_back_to_front`: three sources' items interleaved by depth are recorded
  in that order with the expected spans (the recorders log their payloads).
  `layers_draw_before_and_after_the_sorted_items`. `glass_alone_draws_as_before`: with no other
  source, the image is bit-identical to REND-07's path on the shared glass scene, and the draw
  counters are the same. `items_from_a_feature_that_builds_late_are_dropped_and_counted`.
  The existing REND-07 tests pass unchanged.

**Settings.** None.

**Done when.** `cargo test -p euc_renderer`, `cargo test -p euc_vfx -p euc_materials` (the other
translucent features, unchanged), `cargo run -p xtask -- ci`.

**Review.** The order restricted to glass is REND-07's, so glass's image does not change. No
feature names another: sources reach the queue through `BuildContext` and `uses`. The queue adds
no pass when it is empty. A late item is counted, never drawn out of order.

**Built (review).** As the Steps above. On lavapipe: a source's screen-covering quad sorted
halfway between two glass panes lands between them: every pixel matches the CPU twin's chain far
pane, quad, near pane (REND-07's tolerance), and at least 90% of the pixels both panes cover
differ by more than 0.01 from the old chain (quad after both). The glass scenes of
`glass_over_a_lit_scene_matches_the_cpu_twin` and
`two_sided_default_translucent_boxes_draw_their_far_faces_first` hash to the same `scene.hdr`
bytes on this branch and on `main` before it, and another source's items between the panes
change no pixel and no glass draw count.
- Provisional on: nothing (REND-07 is done).
- **Split.** The outline (L) is two pieces: the queue with glass on it here (M), and particles
  submitting per emitter as **VFX-26** (outline, VFX build spec), since that work is in
  `euc_vfx` (its run table, gather and soft-particle depth read). Until then particles draw
  after the queue's pass by feature order, as before.
- **Submitters build first, through `uses`.** A source declares `Modify` on the
  `TRANSLUCENT_QUEUE` name and the translucency feature `Read`, so `order_features` builds every
  source before the queue is drawn and no feature names another. The alternative, a pass whose
  setup reads the queue at compile time, would let late features submit but would version a
  source's own buffers wrongly (its producer passes would be declared after the queue's pass).
- **One pass, sources record spans.** A source gets the payloads of each span and sets its own
  pipelines and groups; the queue only orders. Every source's pipelines must match the pass's
  attachments (`Rgba16Float` blended, `Depth32Float` read-only, reverse Z).
- **One depth for everyone** (`SortView::depth`): REND-07's key, the squared distance in a
  perspective view (turning in place never reorders) and the view depth in an orthographic one.
- **Batches, not runs, cross the API.** Glass's merge rule is now a batch per distinct one-sided
  draw key, and the queue's spans equal REND-07's runs when glass is alone (unit tested); another
  source's item between two glass instances splits the run.
- **Late items are counted, not drawn.** `FrameReport::translucent_late` counts what was
  submitted after the queue was drawn or in a view without a queue pass (shadow views).
- No shader, material or setting change: no material module's hash changes.

Still open:
- Water and hair as sources; VFX-13's low-resolution and OIT composites as `After` items.
  Particles are a source since VFX-26 (review), which added `submit_ordered`.
- Items are per object, so two intersecting translucent objects still sort as wholes; per-pixel
  order is OIT's (VFX-13).
- The `eucalyptus` MCP server did not connect, so the board was not updated.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-C.md P5. Run `tests/translucency.rs` on real GPU hardware. No golden is added.

**Spec.** Renderer spec, translucency; `reviews/rend07-translucency-forward.md` planning note 4.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, on a code read of #634 (no B or S); carry: a real GPU run to VER-20 (P5); record `reviews/done-sweep/REND-14.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### REND-15 Extended G-buffer target

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-02, MAT-09 | todo |

**Scope.** Extra per-pixel bytes for shading models that the thin G-buffer cannot hold. Expand
this WP together with MAT-11, against the bytes MAT-11's first model (or CHAR-10's hair)
declares. Deferred on 2026-12-18 because no registered model needs extra bytes yet and both firm
consumers wait on MAT-09. Decided (reviews/rend15-extended-gbuffer-ruling.md):
- `gbuffer.extended` is `Rg32Uint`: a model's `extra_gbuffer_bytes` (1..=8), little-endian from
  `x` bit 0. It is a sixth colour target, attached only where the device reports
  `max_color_attachment_bytes_per_sample` of at least 40 (`DeviceCaps` gains the field, in both
  backends). Elsewhere (the web profile, Apple2 and 3) no pass attaches it, and each model shades
  from its thin encoding. A compute resolve and a repack are rejected.
- Only a pass that draws pixels of a model with extra bytes attaches it. Every pipeline in such a
  pass declares it, with write mask 0 if it writes none. Other passes and `GBUFFER_COLORS` keep
  five targets.
- The graph creates it in a frame only when such a pass declares a write. It is never cleared,
  and aliasing is allowed. Lighting reads a texel only where the pixel's model word names a
  registered model with extra bytes. With no target, lighting binds a fallback and tells the
  model its bytes are absent.
- Standard frames, and frames of models without extra bytes, stay bit-identical, and no material
  module's hash changes.
- The id-15 escape is REND-58, not this WP.

**Spec.** Renderer spec, Data formats (thin G-buffer); materials spec, shading-model ids and the
2026-10-26 resolution under "4-bit shading models"; reviews/rend15-extended-gbuffer-ruling.md.

### REND-16 Two-sided default materials

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | REND-13 | done |

**Scope.** The deferred G-buffer pipelines and the default translucent pipelines honour
`MATERIAL_FLAG_TWO_SIDED` on default materials, as the visibility buffer's id raster and
geometry's meshlet raster already do: two-sided default bins or pipeline variants (touching
`DRAW_BINS`, geometry's culling bins and `PsoCook` parity), with back faces' normals turned to the
viewer. Test: deferred equals visbuffer on the shared scene with the sign two-sided.

**Spec.** `reviews/rend06-pr222-review.md`, ruling 2.

**Built.** `DRAW_BINS` is 8: bins 4 to 7 are the two-sided copies of the four winding bins
(`bin_of(skinned, mirrored, two_sided)`, `bin_is_two_sided`), and their G-buffer and geometry debug
pipelines cull nothing (`bin_cull`); depth, shadow and overdraw pipelines already culled nothing.
`renderer.direct_draws` and geometry's cull (`draw_bin` in the culling WGSL) bin by the material's
uploaded `MATERIAL_FLAG_TWO_SIDED`, and `draws.two_sided` counts the direct draws. Materials and
translucency reuse their winding pipelines for the two-sided bins (`either_side`, `WINDING_BINS`),
so `PsoCook` keeps the same list. A default translucent two-sided material draws its back faces
first with front-face-culled pipelines (`renderer.translucent.*.back`). Tests:
`two_sided_default_materials_draw_both_faces` (deferred equals visbuffer on the shared scene with the
sign two-sided), `two_sided_default_materials_draw_their_back_faces` (direct draws),
`two_sided_materials_draw_their_back_faces_through_culling` (geometry) and
`two_sided_default_translucent_boxes_draw_their_far_faces_first` (a thick box seen across a corner against the CPU twin, each far face lit by its own normal).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the REND-16 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### REND-17 Render interpolation of ticked transforms

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | KERN-07 | done |

**Scope.** Extraction draws moving render instances between their last two tick transforms at
`TickClock::alpha()` (the spec's `FrameContext::tick_alpha`): position lerped, rotation slerped,
and a teleport flag that skips the blend for one tick. The alpha and each entity's previous-tick
transform are published to the frame (for example a `TickAlpha` resource and a cosmetic
`PreviousTransform` that is not in state hashes), so gameplay's frame presentation (GAME-28) frames
exactly what is drawn. Simulation never reads either. Headless runs skip the work. Tests: at a
60 Hz tick and 240 Hz frames, a body moving at constant speed is drawn at evenly spaced positions;
alpha 0 and 1 give the previous and current transforms bit for bit; a teleport draws no in-between
frame; the determinism double run is unchanged.

**Spec.** Renderer spec (`FrameContext`, Kernel integration point); runtime-kernel `TickClock`.

**Built.** The blend is inside `euc_physics::drawn_transform` (`euc_physics/src/tick_interp.rs`),
below the renderer, so every reader of the drawn pose gets it and `euc_char_render`'s extraction
now calls it. `PreviousTransform` (sparse, not reflected) and `TickAlpha` are the published state;
`TickRecorder::record` runs as a tick begins and sets the alpha to 1, so nothing inside a tick
sees a frame's alpha, and `publish_tick_alpha` sets it before the frame is extracted.
`TickInterpolationPlugin` wires both under the frame loop (`Tick` at -100, `LateLatch` at -100);
a world stepped by hand calls the two functions, and a frame that ran fewer ticks than were due
holds the alpha at 1 until a tick runs again. Root entities with a dynamic or kinematic body are
tracked by default from their pose at the first record; `track`, `snap`, `shift`, `exclude` and
`include` on `PreviousTransform` are the rest of the surface, and `NoTickInterpolation` keeps an
entity out. Netcode shifts the previous pose on a correction, snaps only past
`netcode.snap_distance_m`, and keeps remote entities out; `gameplay_net.follow_pawns` tracks a
client's predicted pawn, which has no body component. GAME-29's `FramePresentationPlugin`
installs the plugin, with `Frame` presentation (GAME-28 blends the camera's follow target from the same
state). Tests: `euc_physics/tests/tick_interp.rs` (ten, among them
`a_body_at_constant_speed_is_drawn_evenly_spaced` at 60 ticks and 240 frames a second,
`the_endpoints_are_exact_and_halfway_is_on_the_short_arc`,
`a_teleport_draws_no_in_between_frame`, `the_record_runs_first_and_a_tick_sees_todays_pose`,
`a_child_moves_rigidly_with_its_interpolated_and_offset_parent` and
`a_paused_game_draws_its_newest_tick_and_holds_still`), `tests/tick_interp_alloc.rs` (no
allocation in a steady record or drawn pose; it prints the cost), netcode's
`a_correction_between_ticks_is_drawn_as_without_tick_interpolation`,
`a_correction_past_the_snap_distance_draws_no_in_between_frame` and
`a_remote_pawn_is_never_tick_interpolated`, `euc_char_render`'s
`extraction_draws_between_ticks`, and `euc_gameplay_net/tests/tick_interp.rs`: a lossy run with
server shoves has the same verdicts, per-tick states on every side and rollback counts with the
plugin on the server and every client, and NETC-20's leading-edge control still confirms every
press in the head. `EUC_HARNESS_TICK_INTERPOLATION=1` runs the whole `euc_gameplay_net` suite
with the plugin in every scene. Cost on the 4-vCPU cloud VM, release: the record 34 ns an
entity, a blended drawn pose 53 ns against 24 ns at alpha 1. A tracked moving instance changes
every frame instead of every tick. The blended drawn pose is over the extraction row's 40 ns
target and under its 80 ns hard limit; the renderer spec records it as an exception, with no
baseline change. Left for other WPs: `GpuScene::teleport` on a snap, for motion vectors
(REND-28), 2D entities (REND-29), animation pose rows between ticks (ANIM-16), one `Quat::slerp`
in `euc_math` in place of the four copies (MATH-11), and starting netcode's `HandBack` from the
interpolated drawn pose (NETC-23). After the #411 review: the alpha is also reset to 1 as a frame
begins (`reset_tick_alpha`, first in `PumpOs`), so a re-simulation in `NetReceive` never reads
the alpha the last frame drew with (`net_receive_never_sees_the_last_frames_alpha`), and
`alpha_zero_and_below_are_the_previous_pose_bit_for_bit` holds the endpoint over 256 seeded
rotation pairs.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-b.md` B2; record `reviews/done-sweep/REND-17.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### REND-18 Canvas at its own resolution and quad transforms

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | KERN-17 | done |

**Goal.** The pixel canvas draws into a target of its own size and scales that to the window, so a
rotated or squashed quad stays on the canvas's pixel grid; quads take a 2x2 transform about a
pivot; and a game maps the cursor to a canvas pixel and back.

**Read first.** `euc_renderer/src/canvas.rs` in full; the renderer spec's pixel canvas section;
`graph.rs` (transient textures, insertion points); `euc_rhi::BlendMode`; `euc_client`'s
`render_2d` and `recover_device` after KERN-17; the math spec's 2D convention (resolution note,
2026-10-30). Background (optional, outside this repository): 2D notes 06 and 10.

**Change.** `euc_renderer/src/canvas.rs` (it may become `canvas/`); the renderer spec's pixel
canvas section and Implementation status; `progress.md` row 16.

**API.**

```rust
pub struct CanvasQuad {
    // existing fields: texture, src, dst, size, flip_x, flip_y, tint
    /// A 2x2 matrix, column-major (image of the x axis, then of the y axis), applied about
    /// `pivot` in canvas pixels; identity by default.
    pub transform: [f32; 4],
    /// The point `transform` turns about, in pixels from the quad's top-left; its centre by
    /// default.
    pub pivot: [f32; 2],
}
impl CanvasQuad {
    /// Turns by `radians` from +x toward +y: clockwise as seen, since y grows down.
    pub fn rotated(self, radians: f32) -> Self;
    pub fn scaled(self, x: f32, y: f32) -> Self;
    /// Applies `matrix` after the current transform.
    pub fn transformed(self, matrix: [f32; 4]) -> Self;
    pub fn pivoted(self, pivot: [f32; 2]) -> Self;
}

/// The cursor (window pixels) as a canvas pixel, or `None` in the borders.
pub fn window_to_canvas(frame: &CanvasFrame, out_w: u32, out_h: u32, cursor: [f32; 2]) -> Option<[f32; 2]>;
pub fn canvas_to_window(frame: &CanvasFrame, out_w: u32, out_h: u32, pixel: [f32; 2]) -> [f32; 2];
```

**Steps.**
1. Render target: the canvas pass draws into a canvas-sized graph transient in the output's
   format, cleared to `clear`; then a scale pass draws it to the output by `CanvasScale` with
   nearest sampling and clears the borders. An overlay frame draws into a transparent target with
   premultiplied alpha and composites with `BlendMode::Premultiplied`, with no borders.
   `canvas_viewport` stays the CPU reference for the scale pass and for the cursor mapping. The
   target is a transient, so a device loss rebuilds it with the graph.
2. Quad vertices: corners from `dst`, `size`, `pivot` and `transform` on the CPU as now; the
   identity transform gives today's vertices exactly.
3. Cursor mapping both ways, from `canvas_viewport`.
4. Goldens: at integer scale, axis-aligned quads at integer positions and integer size ratios
   capture identically to today. If a golden changes, the PR says why and carries it as its own
   commit.

**Tests.** `identity_transform_matches_todays_vertices`; `rotated_quad_turns_clockwise_about_its_pivot`
(a quarter turn maps +x to +y); `canvas_draws_at_its_own_resolution` (GPU: a one-pixel diagonal
line on a 16x16 canvas at 4x is 4x4 blocks in the capture); `overlay_composites_premultiplied`
(GPU: a half-transparent quad over a known colour gives the same pixel as today's direct draw);
`window_to_canvas_round_trips` (every `CanvasScale`, borders give `None`);
`overlay_still_draws_only_its_quads`; `canvas_survives_device_loss_with_its_target` (with KERN-17's
recovery test).

**Settings.** None.

**Done when.** `cargo test -p euc_renderer`; `cargo test -p euc_client`; `cargo run -p xtask -- ci`.

**Review.** One extra full-screen pass at most; the scale pass is nearest and pixel-exact at
integer scale; the overlay path is premultiplied end to end; a changed golden is its own commit and
`goldens` is a protected area (qa-lead approves).

**Built.** The quads draw into a canvas-sized graph transient (`Canvas2dFeature::TARGET`,
`renderer.canvas2d.target`, in the output's format). The scale pass (`SCALE_PASS`,
`renderer.canvas2d.scale`) draws the target to the output by `canvas_viewport` with nearest
sampling, and an overlay composites it premultiplied. `CanvasQuad` gains `transform` and `pivot`,
with `rotated`, `scaled`, `transformed` and `pivoted`. `window_to_canvas` and `canvas_to_window`
map the cursor. The canvas registers four pipelines: the straight draw, the premultiplied draw, the
scale and the composite. Quads are now clipped to the canvas rectangle. No golden changed. The
spec's line on the overlay's order is corrected: the overlay builds after post, and draws under the
UI only when it is added before the UI feature, because both modify the output at the UI point.
`Features::add` adds the canvas first, and two client tests pin that order. REND-23 replaces that
with an insertion point. Provisional on: KERN-17 (review).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-b.md` B8; record `reviews/done-sweep/REND-18.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### REND-19 Canvas blend modes, ink layers and grade

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | L | REND-18 | done |

**Goal.** A canvas quad draws with alpha, additive or multiply blending; overlapping shadows and
other stamps darken once through ink layers; the canvas takes a multiply-and-add grade before its
HUD quads; and a built-in soft disc exists for blob shadows and glows.

**Read first.** `euc_renderer/src/canvas/` after REND-18 (the target, the scale pass, the overlay
path, quad vertices); `euc_rhi/src/pipeline.rs` (`BlendMode`, `to_wgpu`, `ColorTarget`,
`PipelineDesc::key`) and `euc_rhi/tests/cts/raster.rs` (the blend tests); `euc_materials/src/pso.rs`
(`named!(BlendMode ...)`, the PSO manifest's text names); `graph.rs` (`create_texture`,
`read_texture` with `TextureRead::Sampled`, `color_target`); the renderer spec's pixel canvas
paragraph (Implementation status) and its canvas resolution note (Risks and open questions);
`agents/protected-areas.ron` (`euc_rhi`). Background (optional, outside this repository): 2D notes
10, 11 and 12.

**Change.** First commit, the protected part: `euc_rhi/src/pipeline.rs` (two presets and their unit
tests), `euc_rhi/tests/cts/raster.rs` (their GPU tests), `euc_materials/src/pso.rs` (the two names
in `named!(BlendMode ...)`), the RHI spec's Implementation status (the five presets). Then
`euc_renderer/src/canvas/` (`blend.rs`, `ink.rs`, the grade, the pass); the renderer spec: a new
`### Pixel canvas` subsection under How it works, and Implementation status; `progress.md` rows 15
and 16.

**API.**

```rust
// euc_rhi
pub enum BlendMode {
    /// `src * a + dst * (1 - a)`.
    Alpha,
    /// `src + dst * (1 - a)`.
    Premultiplied,
    /// `src + dst`.
    Additive,
    /// `src * dst` in colour; the destination's alpha is kept. The shader outputs a factor (white
    /// leaves the target as it was), so a premultiplied target stays premultiplied.
    Multiply,
    /// `max(src, dst)` per channel, colour and alpha: for coverage masks, not for compositing
    /// colour over a translucent target.
    Max,
}

// euc_renderer
/// How a quad's colour combines with the canvas under it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CanvasBlend {
    /// Straight alpha over (today's behaviour).
    #[default]
    Alpha,
    /// Adds `colour * alpha` and keeps the canvas's alpha: glows, flashes, sparks. On an overlay
    /// frame it brightens the world below too, as light does.
    Additive,
    /// Multiplies by `mix(1, colour, alpha)`: darkening. A transparent texel leaves the canvas as
    /// it was; on an overlay frame it never darkens the world below.
    Multiply,
}

pub struct CanvasQuad {
    // REND-18's fields, and:
    pub blend: CanvasBlend,
}
impl CanvasQuad {
    pub fn blended(self, blend: CanvasBlend) -> Self;
}

/// The most ink layers a frame draws; layers past it are skipped.
pub const MAX_INK_LAYERS: usize = 8;

/// Stamps max-composited into a canvas-sized coverage mask, then drawn once in one colour, so
/// overlapping stamps never darken (or brighten) twice.
#[derive(Clone, Debug, PartialEq)]
pub struct InkLayer {
    /// Linear RGBA; its alpha scales the coverage.
    pub colour: [f32; 4],
    /// `Alpha` unless set.
    pub blend: CanvasBlend,
    /// Draws just before `quads[before]`; `quads.len()` (or more) draws after every lit quad,
    /// still before the grade and the HUD. Layers with the same index draw in the order added.
    pub before: usize,
    /// Coverage of a stamp is its texel alpha times its tint's alpha. The tint's colour and the
    /// stamp's blend are ignored; the transform, flips, size and pivot apply.
    pub stamps: Vec<CanvasQuad>,
}
impl InkLayer {
    pub fn new(colour: [f32; 4], before: usize) -> Self;
    pub fn stamp(&mut self, quad: CanvasQuad);
}

/// Multiplies, then adds, the canvas's colour in linear RGB before the HUD quads draw. On an
/// overlay frame only `multiply` applies: an add cannot be kept to the canvas's own pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasGrade {
    pub multiply: [f32; 3],
    pub add: [f32; 3],
}

pub struct CanvasFrame {
    // existing fields, and:
    pub inks: Vec<InkLayer>,
    /// Quads from this index on are the HUD: drawn after the grade (and REND-20's lighting).
    /// `None` is no HUD.
    pub hud_from: Option<usize>,
    pub grade: Option<CanvasGrade>,
}
impl CanvasFrame {
    /// Quads pushed from now on are the HUD.
    pub fn begin_hud(&mut self);
    /// Adds an ink layer drawn at the current end of the quads, and returns it to stamp into.
    pub fn ink(&mut self, colour: [f32; 4]) -> &mut InkLayer;
}

/// The built-in soft disc's side, in texels.
pub const SOFT_DISC_SIZE: u32 = 32;
/// White, with alpha `1 - smoothstep(0, 1, d)` for `d` the distance from a texel's centre to the
/// disc's centre over the radius (`SOFT_DISC_SIZE / 2`), as sRGB RGBA8 rounded to the nearest byte.
pub fn soft_disc_rgba() -> Vec<u8>;
impl Canvas2d {
    /// The soft disc, an ordinary canvas texture (so a device loss restores it): added on the
    /// first call and the same id after, until the game removes it.
    pub fn soft_disc(&self) -> Result<CanvasTexture, String>;
}
```

**Steps.**
1. RHI presets, as one commit that builds on its own. Append `Multiply` and `Max` after
   `Additive`, so the three existing modes keep their discriminants, and every existing
   `PipelineKey`, `.mpso` index and prewarm list stays valid. `Multiply`: colour `{src: Dst, dst:
   Zero, op: Add}`, alpha `{src: Zero, dst: One, op: Add}`. `Max`: colour and alpha `{src: One,
   dst: One, op: Max}` (WebGPU requires `One` factors for min and max). No wgpu type becomes
   public and no general blend-state struct is added. `euc_materials`' `named!(BlendMode ...)`
   gains both names in the same commit (its `match` is exhaustive).
2. Pipelines. One canvas pipeline per `CanvasBlend`, created in `register` as today. Alpha quads
   keep REND-18's fragment and target variants. `fs_add` outputs `(rgb * a, 0)` with
   `BlendMode::Additive`. `fs_mul` outputs `(mix(1, rgb, a), 1)` with `BlendMode::Multiply`.
   Their outputs are right on an opaque and on a premultiplied overlay target alike, so they need
   no overlay variant. Batches break on texture and blend. A frame whose quads are all `Alpha`
   records exactly the batches it does after REND-18.
3. Ink layers. For each of the first `MAX_INK_LAYERS` layers that has stamps, a graph transient
   `renderer.canvas2d.ink<i>` (`R8Unorm`, canvas size), cleared to 0, its stamps drawn with
   `BlendMode::Max` writing coverage to red. The canvas pass reads each mask
   (`TextureRead::Sampled`, `textureLoad` at the pixel). At the layer's `before` index (clamped to
   the HUD marker) it draws one full-canvas quad in the layer's blend, with `colour` and
   `colour.a * coverage` as alpha, outputs as in step 2. A layer with no stamps adds nothing.
   Layers past the cap are skipped, with one log line.
4. Grade. When `grade` is set and is not the identity (`[1; 3]`, `[0; 3]`, checked on the CPU),
   at the HUD marker (or after the last quad): a full-canvas `Multiply` draw of `multiply`, then,
   on a frame that is not an overlay, an `Additive` draw of `add` with alpha 0.
5. HUD marker. `hud_from` splits the quad list; `begin_hud` sets it to the current length. With
   `None` the frame draws as before.
6. Soft disc. `soft_disc_rgba` on the CPU; `soft_disc` adds it through `add_texture` once per
   `Canvas2d` and keeps its id in the shared state.
7. Spec. The renderer spec gains `### Pixel canvas` under How it works with:
   - the frame order: ink passes; then the canvas pass with the background, the lit quads with
     each ink at its index, the grade, and the HUD quads; then REND-18's scale pass;
   - the shader output and blend state of each `CanvasBlend` on an opaque and an overlay target;
   - the overlay rules: multiply and the grade's multiply act only on what the canvas drew,
     additive brightens the world below, and the grade's add is skipped.

**Tests.**
- RHI:
  - `blend_presets_match_their_wgpu_states` (unit: each preset's `wgpu::BlendState`, field by
    field).
  - `existing_blend_modes_keep_their_pipeline_keys` (unit: a fixed `GraphicsPipelineDesc` with
    each of `Alpha`, `Premultiplied` and `Additive` keeps the key it had before this change,
    pinned as literals).
  - `multiply_blending_scales_the_destination` (CTS, beside `additive_blending_sums`: known source
    and destination on `Rgba8Unorm` and `Rgba8UnormSrgb`, the sRGB case blending in linear; the
    destination's alpha is kept).
  - `max_blending_keeps_the_larger` (CTS: `Rgba8Unorm` and `R8Unorm`).
- Renderer, CPU:
  - `all_alpha_frame_batches_as_before` (REND-18's batches unchanged);
  - `batches_break_on_blend`;
  - `identity_grade_adds_no_draw`;
  - `ink_layers_past_the_cap_are_skipped`;
  - `soft_disc_is_symmetric_and_fades_to_zero` (equal under both flips and the transpose, the
    centre opaque, the corners 0).
- Renderer, GPU (1x canvas, exact texels within 1/255):
  - `additive_quad_brightens_and_multiply_darkens`;
  - `overlay_additive_adds_and_multiply_keeps_the_world` (an overlay over a known colour: an
    additive quad brightens it; a multiply quad leaves it unchanged where the canvas drew
    nothing);
  - `overlapping_ink_stamps_darken_once` (two half-overlapping discs in one ink layer give the
    same pixel in the overlap as at either disc's centre, and two separate `Alpha` quads would
    not);
  - `ink_layer_draws_at_its_index` (a quad before the index is shaded, one after it covers the
    ink);
  - `grade_skips_the_hud` (a lit-layer pixel is graded, a HUD pixel is not);
  - `overlay_grade_skips_add`.

**Settings.** None.

**Done when.** `cargo test -p euc_rhi`; `cargo test -p euc_materials`; `cargo test -p euc_renderer`;
`cargo run -p xtask -- ci`. No golden is added or changed: a frame with no blends, inks, grade or
HUD records the same draws as after REND-18.

**Review.**
- The first commit holds only the RHI presets, their tests, the `named!` line and the RHI spec
  sentence, and builds and tests on its own. It gets the `euc_rhi` protected-area sign-off
  (architect; a delegated reviewer's protected-area review can give it) against the checklist in
  `reviews/p3c-canvas-expansions-review.md` §1.3. Until it is given, it is a `Person check:` in
  `Still open:`.
- Existing pipelines keep their keys. `Max` is used only with `One` factors.
- The canvas pass is still one render pass.
- The overlay rules are in the spec's Pixel canvas subsection.
- No new `Format`.
- No golden is added or changed. If one must change, it is its own commit with the reason, and
  `goldens` needs qa-lead approval.

**Built.** The first commit holds only the `euc_rhi` part: `BlendMode::Multiply` and
`BlendMode::Max` appended after `Additive`, the `named!` line in `euc_materials/src/pso.rs`, the
RHI tests `existing_blend_modes_keep_their_pipeline_keys` and
`blend_presets_match_their_wgpu_states`, the conformance tests
`multiply_blending_scales_the_destination` and `max_blending_keeps_the_larger`, and the RHI spec's
sentence. The canvas work follows: `CanvasBlend` (`canvas/blend.rs`), ink layers (`canvas/ink.rs`),
the grade and the soft disc, which goes through `add_texture` so `reupload_all` restores it. No
golden changed.

The `euc_rhi` protected-area sign-off on 700dcbc6 was given in
`reviews/rend19-pr260-review.md` (delegated RHI review).

Follow-up (after REND-21): `rotated_stamps_keep_their_corners` pins that a stamp's coverage keeps
its pivot, flip and turn (the review's R4).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-b.md` B2, with the architect's sign-off for `euc_rhi` cited from `reviews/rend19-pr260-review.md`:11 and :187; record `reviews/done-sweep/REND-19.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### REND-20 Canvas lighting: ambient, 2D lights and emissive masks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | L | REND-19 | done |

**Goal.** A canvas frame can be lit: a light buffer at canvas resolution holds an ambient colour,
point lights and emissive masks, and multiplies the lit quads; HUD quads draw unlit after it.

**Read first.** `euc_renderer/src/canvas/` after REND-19 (the HUD marker, the segment draws, the
blend pipelines); `graph.rs` transients; the renderer spec's pixel canvas section; the math spec's
2D convention. Background (optional, outside this repository): 2D notes 11 and 12.

**Change.** `euc_renderer/src/canvas/` (`light.rs` and the pass); the renderer spec's Pixel canvas
subsection (from REND-19: the light pass, its place in the frame order and the two limits) and
Implementation status; `progress.md` renderer row.

**API.**

```rust
/// A point light on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasLight {
    /// Centre in canvas pixels; it is snapped to the centre of the pixel it falls in.
    pub at: [f32; 2],
    /// In pixels: no light at or beyond it.
    pub radius: f32,
    /// Linear RGB, intensity folded in.
    pub colour: [f32; 3],
    /// The exponent of `1 - d / radius`: 1 is linear, 2 (the default) is softer.
    pub falloff: f32,
    /// Steps the falloff into this many bands, for a posterised look; 0 is smooth.
    pub bands: u32,
}
impl CanvasLight {
    pub fn new(at: [f32; 2], radius: f32, colour: [f32; 3]) -> Self;
}

#[derive(Clone, Debug, PartialEq)]
pub struct CanvasLighting {
    /// The light everywhere, in linear RGB; `[1; 3]` is fully lit.
    pub ambient: [f32; 3],
    pub lights: Vec<CanvasLight>,
}

pub struct CanvasFrame {
    // existing fields, and:
    /// When set, lit quads (those before the HUD) are multiplied by the light buffer.
    pub lighting: Option<CanvasLighting>,
}

pub struct CanvasQuad {
    // existing fields, and:
    /// A mask beside the colour texture, read at the same `src`: its colour times its alpha
    /// times the quad's tint is added to the light buffer under the quad. A white mask draws the
    /// quad at full brightness; a quad that names its own texture is lit by its own colour, so a
    /// channel reaches full brightness only where it is 1. Ignored on HUD quads; a mask whose size
    /// differs from the colour texture's is skipped.
    pub emissive: Option<CanvasTexture>,
}
impl CanvasQuad {
    pub fn with_emissive(self, mask: CanvasTexture) -> Self;
}

/// The CPU reference: the light buffer's value at canvas pixel `pixel`, before emissive masks,
/// clamped to [0, 1] per channel.
pub fn light_at(lighting: &CanvasLighting, pixel: [u32; 2]) -> [f32; 3];
```

**Steps.**
1. `light_at`: from the pixel centre to the snapped light centre, `t = clamp(1 - d / r, 0, 1)`;
   with `bands > 0`, `t = ceil(t * bands) / bands`; add `colour * t^falloff` over the ambient.
2. Light buffer: when `lighting` is set, a transient `renderer.canvas2d.light` (`Rgba16Float`,
   canvas size) cleared to the ambient; each light draws one additive quad over its bounding
   square with the same formula in the shader; then each lit quad with an emissive mask draws
   the mask additively with the quad's own corners (REND-18's transform applies).
3. Composite: at the HUD marker, before the grade, one full-canvas `Multiply` draw that samples
   the light buffer clamped to [0, 1], so lights brighten nothing above its own colour, whatever
   the output's format (the canvas target is scRGB on an HDR output); the spec says so.
4. Emissive masks are not depth-tested: a mask lights whatever lit quad ends up on its pixels,
   including one drawn over it later. The spec says so, and a game that needs it uses a HUD
   quad.

**Tests.** `light_at_falls_off_and_bands` (CPU: centre, half radius, edge, bands 4);
`lights_snap_to_pixel_centres` (CPU: `at` 3.2 and 3.9 give the same buffer);
`lit_canvas_matches_light_at` (GPU: ambient 0.2 and two lights with `bands: 0` on a white 32x32
canvas match `light_at`, after sRGB encoding, at every pixel within 2/255; a light with `bands: 4`
matches at every pixel whose `t * bands` is more than 1e-3 from a whole number); `emissive_mask_lights_its_pixels` (GPU: a dark ambient,
a sprite whose mask covers half of it: the masked half keeps its colour, the rest is darkened);
`hud_draws_unlit` (GPU); `no_lighting_adds_no_pass` (graph: no `light` transient, no draw);
`lighting_survives_device_loss` (with REND-18's recovery test);
`overlay_lighting_keeps_the_world` (GPU: on an overlay frame over a known colour, a dark ambient
darkens canvas pixels and leaves pixels the canvas did not draw unchanged);
`hud_and_mismatched_masks_are_ignored` (CPU: no emissive draw is recorded for a HUD quad's mask or
for a mask of another size).

**Settings.** None.

**Done when.** `cargo test -p euc_renderer`; `cargo test -p euc_client` (the device-loss test sits
with KERN-17's recovery test); `cargo run -p xtask -- ci`.

**Review.** No light count cap is needed (one quad per light); the light pass is canvas-sized; a
frame without lighting records what it did after REND-19; the two limitations (no brightening
past the base colour, masks not occluded) are in the spec; pixel snapping matches the CPU
reference. No golden is added or changed; a golden that must change is its own commit and needs
qa-lead approval (`goldens` is protected).

**Built.** `canvas/light.rs` holds `CanvasLight`, `CanvasLighting` and `light_at`; the move-only
commit before it split `canvas/mod.rs` into `gpu.rs`, `vertices.rs` and `grade.rs`. A frame with
`lighting` adds the `light` pass: an `Rgba16Float` transient cleared to the ambient, one quad per
light clipped to the canvas (`fs_light`, `Additive`), then the lit quads' emissive masks (`fs_add`,
`Additive`). The canvas pass reads it as the `Source::Pass` slot after the ink masks
(`Source::Ink` became `Source::Pass`) and multiplies by it, clamped to [0, 1] in `fs_lit`, after
the inks at the end of the lit quads and before the grade; the HUD is unlit. A light with a
non-finite input, or a radius not above 0, is skipped on the GPU and in `light_at`, and a
non-finite ambient component counts as 0. The canvas passes share one insertion-point constant.
Beyond the tests above: `light_never_brightens_past_full` (on an 8-bit and an `Rgba16Float`
output), `bad_lights_are_skipped_like_light_at`, `a_trailing_ink_layer_is_lit` and
`lights_snap_to_pixel_centres`. No golden changed. Provisional on: REND-19 (review).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-b.md` B12; record `reviews/done-sweep/REND-20.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### REND-21 Palette-animated canvas textures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | REND-20 | done |

**Goal.** A canvas texture can hold palette indices; the game animates a 256-entry palette (a
1 KB upload) instead of re-uploading a texture, and the same indices draw with any palette.

**Read first.** `euc_renderer/src/canvas/` after REND-20 (blend modes, ink stamps, emissive
masks) and KERN-17's CPU copies and `reupload_all`; `euc_rhi` `BindingType::TEXTURE_2D_UNFILTERED`; the renderer spec's
Pixel canvas subsection. Background (optional, outside this repository): 2D note 11.

**Change.** `euc_renderer/src/canvas/` (`palette.rs`, the pipeline variant); the renderer spec's
Pixel canvas subsection and Implementation status; `progress.md` renderer row.

**API.**

```rust
/// A palette of up to 256 colours the canvas keeps on the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CanvasPalette(pub u32);

/// The most entries a palette holds.
pub const PALETTE_ENTRIES: usize = 256;

impl Canvas2d {
    /// sRGB RGBA8 colours, straight alpha; entry `i` is index `i`. Indices past the end are
    /// transparent.
    pub fn add_palette(&self, colours: &[[u8; 4]]) -> Result<CanvasPalette, String>;
    /// Writes in place: the palette texture is kept, only its texels change.
    pub fn update_palette(&self, palette: CanvasPalette, colours: &[[u8; 4]]) -> Result<(), String>;
    pub fn remove_palette(&self, palette: CanvasPalette);
    /// A texture of palette indices, one byte a texel, drawn with `palette` unless a quad names
    /// another.
    pub fn add_indexed_texture(&self, width: u32, height: u32, indices: Vec<u8>,
                               palette: CanvasPalette) -> Result<CanvasTexture, String>;
    pub fn update_indexed_texture(&self, texture: CanvasTexture, width: u32, height: u32,
                                  indices: Vec<u8>) -> Result<(), String>;
}

pub struct CanvasQuad {
    // existing fields, and:
    /// Draws an indexed texture with this palette instead of its own; ignored on RGBA textures.
    pub palette: Option<CanvasPalette>,
}
impl CanvasQuad {
    pub fn with_palette(self, palette: CanvasPalette) -> Self;
}

/// Rotates `colours[range]` by `steps` (positive moves each colour to a higher index, wrapping):
/// the classic colour cycle.
pub fn cycle_palette(colours: &mut [[u8; 4]], range: std::ops::Range<usize>, steps: i32);
```

**Steps.**
1. Storage: a palette is a 256x1 `Rgba8UnormSrgb` texture, padded with transparent entries. An
   indexed texture is `R8Unorm`, bound as `TEXTURE_2D_UNFILTERED`. No new RHI format.
2. Shader: a palette pipeline variant (one per `CanvasBlend`) computes the
   texel from the interpolated UV and `textureDimensions`, clamps it inside the quad's `src`,
   reads the index with `textureLoad`, `round(v * 255)`, and reads the palette with `textureLoad`.
   Nearest by construction, so REND-18's rotated quads stay on the grid.
3. Batching: batches break on (texture, palette, blend).
4. `update_palette` queues a 1 KB write to the existing texture; it never recreates it.
   `remove_palette` on a palette still named by a texture leaves those quads skipped, as a
   missing texture is today.
5. Ink stamps (REND-19) and emissive masks (REND-20) read RGBA textures only; an indexed texture
   named as either is skipped, and the spec says so.
6. Device loss: `Canvas2d` keeps each palette's current colours and each indexed texture's
   indices beside KERN-17's CPU copies; `reupload_all` queues them again, and `remove_palette`
   frees the copy.

**Tests.** `cycle_palette_rotates_a_range` (both directions, wrapping, the rest untouched);
`palettes_and_indexed_textures_are_checked` (over 256 entries, wrong byte counts, unknown ids);
`palette_update_queues_one_small_write` (CPU: 1024 bytes, no texture re-create queued);
`batches_break_on_palette`; `indexed_texture_draws_its_palette` (GPU: four indices, exact sRGB
texels); `palette_update_changes_the_next_frame` (GPU); `quad_palette_overrides_the_textures_own`
(GPU); `rotated_indexed_quad_stays_on_the_grid` (GPU: a quarter-turned 4x2 indexed quad equals
the same RGBA quad turned); `reupload_restores_palettes_and_indexed_textures` (CPU: after
`update_palette`, `reupload_all` queues the updated colours and the indices; a removed palette is
not queued); `stamps_and_masks_skip_indexed_textures` (CPU: no ink or emissive draw is recorded
for an indexed texture).

**Settings.** None.

**Done when.** `cargo test -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.** No full-texture upload on a palette change; no new `Format` in `euc_rhi`; index 255
and indices past the palette's length behave as documented; custom canvas shaders stay out of
scope. No golden is added or changed; a golden that must change is its own commit and needs
qa-lead approval (`goldens` is protected).

**Built.** A move-only commit first moves the canvas pipeline table out of `register` into
`gpu.rs` as `pipelines()`. `canvas/palette.rs` then holds `CanvasPalette`, `PALETTE_ENTRIES`,
`cycle_palette` and `PALETTE_SHADER`. A palette is a 256x1 `Rgba8UnormSrgb` texture padded with
transparent entries, and an indexed texture is `R8Unorm`; both bind as `TEXTURE_2D_UNFILTERED` in
their own layout. `Draw::IndexedAlpha`, `IndexedAdditive` and `IndexedMultiply` (with a
premultiplied overlay variant of the alpha draw) read them with `textureLoad`, and
`Source::Indexed(texture, palette)` breaks batches on the palette. `update_palette` writes into the
existing texture. Ink stamps and emissive masks skip indexed textures, since their draws have no
indexed variant. The handle keeps palettes and indices beside KERN-17's copies, and
`reupload_all` queues both. Step 2 differs in one point: the shader clamps the texel to the
texture, not to the quad's `src`, because the vertex layout carries no `src`. The CPU already
insets the UVs inside `src`, which keeps a turned quad on its own texels, as
`rotated_indexed_quad_stays_on_the_grid` checks. Beyond the tests above:
`indexed_quads_blend_like_rgba` (GPU: every blend, tinted, on the canvas's background and
premultiplied over a world, equals the same RGBA quad) and `palettes_survive_device_loss`
(`euc_client`: an updated palette's pixels before the loss, then the same capture after it). No
golden changed.

Follow-up (the review's R1 and R2): `indexed_src_past_the_texture_reads_the_edge` pins the
shader's clamp, so a `src` reaching past its texture reads the edge texel on both paths;
`indices_past_the_palette_are_transparent` and `turned_atlas_frames_never_show_their_neighbour`
(six angles, flips and three sizes) join the suite.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B2 (sample, passed); record `reviews/done-sweep/REND-21.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### REND-22 Sprite sheets and a built-in debug font

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | REND-18 | done |

**Goal.** A sprite sheet type picks a facing and a frame and knows each frame's opaque bounds, and
a built-in debug font prints text on the canvas with no font file.

**Read first.** `euc_renderer/src/canvas/mod.rs` after REND-18 (`CanvasQuad`, `BitmapFont`,
`euc_math::GlyphGrid`); the renderer spec's pixel canvas section; the math spec's 2D convention
(resolution note, 2026-10-30); `engine/deny.toml`. Background (optional, outside this repository):
2D notes 06 and 07.

**Change.** `euc_renderer/src/canvas/` (`sheet.rs`, `font.rs`); `engine/Cargo.toml`
`[workspace.dependencies]` gains `font8x8 = { version = "=0.3.1", default-features = false }`
(MIT; glyph data public domain), used only by `euc_renderer`; `engine/deny.toml` gains
`{ crate = "font8x8", wrappers = ["euc_renderer"], reason = "REND-22: the canvas's built-in debug font" }`;
the renderer spec's pixel canvas section and Implementation status; `progress.md` row 16.

**API.**

```rust
/// Which row of a sheet faces which way. Angles are radians from +x toward +y (y down), so they
/// grow clockwise as seen: 0 is right, π/2 is down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionOrder {
    /// The angle row 0 faces.
    pub first: f32,
    /// Whether each next row turns clockwise as seen.
    pub clockwise: bool,
}
impl DirectionOrder {
    /// Down first, then counter-clockwise as seen: S, SE, E, NE, N, NW, W, SW.
    pub const DOWN_CCW: Self;
}

/// Frames of one size in a texture: `directions` rows per clip (1, 2, 4, 8 or 16), frames along
/// each row, clips stacked down the texture.
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteSheet {
    pub texture: CanvasTexture,
    pub frame: [u32; 2],
    pub columns: u32,
    pub directions: u32,
    pub order: DirectionOrder,
    /// The pixel in a frame that sits on the point a quad is placed at (the feet).
    pub anchor: [i32; 2],
}
impl SpriteSheet {
    pub fn new(texture: CanvasTexture, texture_size: [u32; 2], frame: [u32; 2], directions: u32,
               order: DirectionOrder, anchor: [i32; 2]) -> Result<Self, String>;
    /// Opaque bounds of every frame (alpha above 0), from the texture's RGBA.
    pub fn with_bounds(self, rgba: &[u8]) -> Result<Self, String>;
    /// The row nearest a heading (x right, y down); a zero heading gives row 0.
    pub fn direction_for(&self, heading: [f32; 2]) -> u32;
    /// The quad for `clip`, `direction` and `frame`, with its anchor at canvas pixel `at`.
    pub fn quad(&self, clip: u32, direction: u32, frame: u32, at: [i32; 2]) -> CanvasQuad;
    /// x, y, width, height of the frame's opaque texels, if computed and not empty.
    pub fn opaque_bounds(&self, clip: u32, direction: u32, frame: u32) -> Option<[u32; 4]>;
}

impl BitmapFont {
    /// The built-in 8x8 ASCII face (space to `~`), uploaded to `canvas`; white ink to tint.
    pub fn debug(canvas: &Canvas2d) -> Result<BitmapFont, String>;
}
```

**Steps.**
1. `DirectionOrder` and `direction_for` (client code, so platform `atan2` is fine); rows split
   the circle evenly, centred on each row's angle.
2. `SpriteSheet::new` checks that the frame divides the texture, `with_bounds` scans alpha, `quad` places
   the anchor.
3. The debug font from `font8x8`'s basic table: 95 glyphs in one 128x48 texture (16 columns, 6
   rows), bit 0 of each row byte the leftmost pixel, glyphs mapped from space.

**Tests.** `direction_for_picks_the_nearest_row` (`DOWN_CCW`, 4, 8 and 16 rows, the boundaries,
a zero heading); `direction_order_is_clockwise_on_screen` (with `clockwise: true`, row 1 of 4 faces
π/2 past `first`); `sheet_quad_places_the_anchor`; `sheet_rejects_a_frame_that_does_not_divide`;
`opaque_bounds_from_rgba`; `debug_font_covers_printable_ascii`; `debug_font_glyph_a_matches_its_bits`.

**Settings.** None.

**Done when.** `cargo test -p euc_renderer`; `cargo deny check` if installed; `cargo run -p xtask -- ci`.

**Review.** No game's direction order beyond `DOWN_CCW` as a named convenience; `font8x8` is
reached only from `euc_renderer` (the deny ban); its MIT text reaches `euc_package`'s notices.

**Built.** `canvas/sheet.rs` holds `DirectionOrder` (with `DOWN_CCW`) and `SpriteSheet`: `new`
checks the frame against the texture and the direction count, `with_bounds` scans each frame's
alpha, `direction_for` picks the nearest row in `rotated`'s angle convention, and `quad` places the
anchor at the given canvas pixel and turns the quad about it. `BitmapFont` moves to
`canvas/font.rs` and gains `BitmapFont::debug`, a 128x48 texture of `font8x8`'s basic table.
`font8x8` is pinned at `=0.3.1` with no default features, and `deny.toml` bans it outside
`euc_renderer`; the pre-merge `cargo deny` step now checks `bans` too, so `xtask ci` enforces
the ban. `euc_package`'s notices take the MIT text from the crate's own `LICENSE` file. `new` also
refuses a non-finite `order.first`. No golden changed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-b.md` B4, with the licence owner's sign-off (delegated) for the `engine/deny.toml` font8x8 ban and the font8x8 crate, and the qa-lead's sign-off for `engine/ci/pre-merge.ron` cited from `reviews/rend22-pr257-review.md` ("Sign-off confirmation"); the `euc_rhi` change once listed with it is REND-19's; record `reviews/done-sweep/REND-22.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### REND-24 Sprite sheets from a frame table

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | REND-22, APIPE-17 | done |

**Goal.** A sprite sheet can be any packed atlas: frames of different sizes, each with its own anchor, grouped into named clips. Each clip has one run of frames per facing, with clips of different lengths. REND-22's grid, with one frame size and equal rows, becomes one constructor over that table. Every caller in this repository, and the `2d_top_down` starter at its next bump, compiles and draws unchanged. The pub fields become private, with accessors where they still mean something.

**Read first.**
- `euc_renderer/src/canvas/sheet.rs`: `SpriteSheet`, `DirectionOrder`, `from_ir` and its test (APIPE-17), and the REND-22 tests.
- `euc_asset_pipeline/src/sprite_sheet.rs`: `SpriteSheetIr` and `ClipIr`.
- The renderer spec's Implementation status paragraph on sprite sheets (REND-22).

**Change.**
- Code: `euc_renderer/src/canvas/sheet.rs`, and the exports in `canvas/mod.rs` and `lib.rs`.
- The renderer spec's Implementation status paragraph on sheets: the table, and the fields that became accessors.
- `docs/game-engine/build/assets/asset-pipeline.md`: the new outline WP APIPE-20.
- `progress.md`: the renderer row.

There is no new crate, no new dependency and no protected file.

**API.**
```rust
/// One frame of a sheet: where it is in the texture, and the pixel in it that sits on the point
/// a quad is placed at (the feet; it may lie outside a trimmed frame's rect).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetFrame {
    /// x, y, width and height in texels.
    pub rect: [u32; 4],
    pub anchor: [i32; 2],
}
impl SheetFrame {
    pub const fn new(rect: [u32; 4], anchor: [i32; 2]) -> Self;
}

/// A clip: one run of frame indices per direction index (as `direction_for` numbers them), every
/// run the same length. An empty name is unnamed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetClip {
    pub name: String,
    pub runs: Vec<Vec<u32>>,
}

impl SpriteSheet {
    /// REND-22's grid, unchanged in signature, checks and messages; its clips are unnamed.
    pub fn new(texture, texture_size, frame, directions, order, anchor) -> Result<Self, String>;
    /// Any packed layout, checked as Step 3 says.
    pub fn from_table(
        texture: CanvasTexture,
        texture_size: [u32; 2],
        frames: Vec<SheetFrame>,
        clips: Vec<SheetClip>,
        directions: u32,
        order: DirectionOrder,
    ) -> Result<Self, String>;
    pub fn texture(&self) -> CanvasTexture;
    /// The same layout drawn from another texture (a recoloured copy).
    pub fn with_texture(self, texture: CanvasTexture) -> Self;
    pub fn directions(&self) -> u32;
    pub fn order(&self) -> DirectionOrder;
    pub fn clips(&self) -> u32;
    /// The clip with this name; `None` for `""`.
    pub fn clip_named(&self, name: &str) -> Option<u32>;
    /// Frames in each of a clip's runs (the clip clamped as `quad` clamps).
    pub fn frame_count(&self, clip: u32) -> u32;
    /// The index into `frames()` that `quad` draws, clamped as it clamps.
    pub fn frame_index(&self, clip: u32, direction: u32, frame: u32) -> u32;
    pub fn frames(&self) -> &[SheetFrame];
    pub fn clip_table(&self) -> &[SheetClip];
    // Unchanged: with_bounds, direction_for, quad, opaque_bounds, and from_ir (APIPE-17).
}
```

**Steps.**
1. **The table is the sheet.** Every field of `SpriteSheet` is private: `texture`, `texture_size`, `directions`, `order`, `frames`, `clips` and the per-frame bounds.
   - `quad(clip, direction, frame, at)` draws `frames[frame_index(..)]` as `CanvasQuad::new(texture, rect, at.saturating_sub(anchor)).pivoted(anchor)`. The clip, direction and frame clamp to the last, as REND-22 clamps.
   - `opaque_bounds` returns `None` for a frame past the run, as REND-22 did past `columns`, while `quad` clamps. The doc says so.
   - `direction_for` and `DirectionOrder` are unchanged, and `direction_for` keeps the platform `atan2`.
2. **The grid is a constructor.** `new` checks what it checks today, with the same messages. It then builds the table:
   - frame `row * columns + column` at `[column * fw, row * fh, fw, fh]`, each with the sheet's anchor;
   - clip `c`, unnamed, whose run `d` is the `columns` frames of row `c * directions + d`.

   It then runs the table checks of Step 3. Their one new refusal for a grid is an anchor with a magnitude above 2²⁴, and Steps says so.
3. **Checks** (`from_table`, and `new` through the same validator). Each error names the first failing clip or frame in table order:
   1. `directions` and `order` as `new` checks them today.
   2. Every rect has a non-zero size and lies inside the texture. The check uses `x.checked_add(w)` and `y.checked_add(h)`, and an overflow is refused.
   3. At least one clip.
   4. `frames.len()` and every run's length fit `u32`, checked through one helper.
   5. Each clip has `directions` runs. Every run is non-empty, every run has the same length as the clip's first run, and every index names a frame.
   6. Clip names are unique, checked with a `BTreeSet` (O(n log n)). Empty names may repeat.
   7. Anchor magnitudes are at most 2²⁴, so `anchor as f32` is exact.

   No `HashMap` or `HashSet` is used anywhere.
4. **Bounds.**
   - `with_bounds(rgba)` computes `tw × th × 4` in `u64` with `checked_mul`, then `usize::try_from`, and refuses a length that doesn't match, with REND-22's message.
   - It finds the distinct rects by sorting, so a shared frame is scanned once.
   - It refuses a table whose distinct rects' areas sum to more than `MAX_BOUNDS_COVERAGE` (4) times the texture's texels, with a message naming the cap. A grid's sum to exactly 1×.
5. **`from_ir` (APIPE-17).** The regrid stays. `from_ir` builds the grid table as `new` does, and names clip `c` from `ir.clips[c].name`. It keeps its other checks and its texture cleanup on error.

**Tests.**
- `a_grid_sheet_gives_the_same_quads_through_the_table`: for 1, 4 and 8 directions and 2 clips:
  - `new` and a `from_table` built with the grid's frames give equal `quad`s and `opaque_bounds` for every clip, direction and frame, out-of-range indices included;
  - the quads equal REND-22's formula (`src` at `[column * fw, row * fh, fw, fh]`, row `clip * directions + direction`);
  - grid clips are unnamed, so `clip_named("")` is `None`.
- `a_packed_sheet_draws_each_frame_from_its_own_rectangle`: two clips of 2 directions, with runs of 3 and 5 frames of different sizes and anchors, packed unevenly in one texture:
  - each `quad` has its frame's rect, `dst` at `at - anchor`, and its pivot at the anchor;
  - a frame past a run clamps to the run's last frame;
  - `frame_count`, `frame_index` and `clip_named` give the right values;
  - `opaque_bounds` is measured within each rect, and a frame shared by two runs is scanned once.
- `a_frame_table_is_checked`: one case for each refusal in Step 3, each naming the clip or frame. Among them:
  - the rect `[u32::MAX - 1, 0, 4, 4]`;
  - zero clips;
  - unequal runs within one clip;
  - a duplicate name, while repeated empty names are accepted;
  - an anchor of 2²⁴ + 1;
  - with two errors in a table, the first in table order is reported.
- `with_bounds_is_bounded`: a table covering exactly 4× the texels is accepted, and one texel more is refused. A wrong `rgba` length is refused.
- `quad_does_not_overflow`: `quad(.., [i32::MIN, i32::MIN])` with an anchor of 2²⁴, and `quad(u32::MAX, u32::MAX, u32::MAX, ..)`, do not panic in a debug build.
- `accessors_and_with_texture`: `texture`, `directions` and `order` round-trip, and `with_texture` changes only the quads' texture.
- `from_ir_matches_new_and_bounds` (APIPE-17): its expected sheet is now built with the IR's clip names. The expected value changes; the test is not weakened.
- REND-22's other tests pass unchanged.

**Settings.** None.

**Done when.**
- `cargo test -p euc_renderer`
- `cargo run -p xtask -- starter-check 2d_top_down`
- `cargo run -p xtask -- ci`

**Review.**
- REND-22's callers and the starter compile unchanged, and the grid draws the same quads.
- No `SpriteSheet` field is pub.
- No panic for any `u32` or `i32` input to `quad`, `frame_count`, `frame_index` or `opaque_bounds`.
- `with_bounds` reads each distinct rect once and refuses past the area cap.
- No allocation in `quad`.
- No game's content.

**Follow-ups (named, not in this WP).**
- APIPE-20, the packed Aseprite layout (in `asset-pipeline.md`).
- Direction counts other than 1, 2, 4, 8 and 16. The table doesn't need the restriction, and relaxing it later is non-breaking.

**Built.** `euc_renderer/src/canvas/sheet.rs`. `SheetFrame` (a rect and an anchor) and `SheetClip`
(a name and one run per direction index) are the table; every `SpriteSheet` field is private.
`from_table` checks a table in `check_table` (directions and order, rects inside the texture with
`checked_add`, at least one clip, counts that fit `u32` through `fits_u32`, `directions` runs per
clip, non-empty and of one length, with in-range indices, unique non-empty names through a
`BTreeSet`, anchors
within `MAX_SHEET_ANCHOR` (2²⁴)). `new` keeps REND-22's checks and messages, refuses a grid of more than `MAX_GRID_FRAMES` (2²⁰)
frames before allocating, builds the grid's table
in `grid_table` with unnamed clips and runs the same check. `quad` draws `frames[frame_index(..)]`
at `at.saturating_sub(anchor)`, pivoted at the anchor, with no allocation. `with_bounds` sorts and
dedups the rects, refuses past `MAX_BOUNDS_COVERAGE` (4) times the texels, and maps each frame to
its rect's bounds by binary search. `from_ir` builds the grid as `new` does, names clip `c` from
`ir.clips[c].name`, and is checked again before the upload. The new names are exported from
`canvas` and the crate root. Tests: REND-22's, `from_ir_matches_new_and_bounds` (its expected sheet
now carries the clip's name), `grid_by_hand`, `a_grid_sheet_gives_the_same_quads_through_the_table`,
`a_packed_sheet_draws_each_frame_from_its_own_rectangle`, `a_frame_table_is_checked`,
`with_bounds_is_bounded`, `quad_does_not_overflow`, `accessors_and_with_texture` and
`a_grid_is_bounded_before_it_is_built` (review R1).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B7 (sample, passed); `starter-check 2d_top_down` is `ci-logs/done-sweep/extra-b12.log`:26 to :33; record `reviews/done-sweep/REND-24.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### REND-23 Overlay insertion point

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REND-18 | done |

**Goal.** A named `InsertionPoint::Overlay` between `Post` and `Ui`, for 2D and screen-space
layers composited over the scene and under the UI. The pixel canvas adds every pass and declares
its use of the output there, as a full frame and over a world, and the UI stays at `Ui`. So the
canvas draws under the UI whatever order the features are added in, and no feature names
another. From the REND-18 review ("The ordering question"; the review file
`reviews/rend18-pr251-review.md` is not in the repository, so this scope paragraph is the
record).

**Read first.** Renderer spec: Pixel canvas (the paragraph on drawing before the UI) and the
render graph's insertion points (Public API sketch); `euc_renderer/src/graph.rs`
(`InsertionPoint`, `ALL`, `name`, how passes are declared in point order), `feature.rs`
(`ResourceUse`, `order_features`: features are ordered only by uses at the same point),
`canvas/mod.rs` (`CANVAS_POINT`, `uses`) and `canvas/paint.rs`; `euc_ui/src/feature.rs` (its
uses at `Post` and `Ui`); `euc_client/src/features.rs` (`Features::add`) and
`tests/client.rs` (the two tests that pin the order).

**Why a point and not a use.** The graph declares passes in insertion-point order and, within
a point, in the order features build; a feature's uses only order features that touch the same
resource at the same point. With both at `Ui`, the canvas's passes came before the UI's only
because the client added the canvas first. At `Overlay` they come first by point, whichever
feature was added first, and the canvas and the UI share no point, so neither needs a use to
order against the other.

**Change.**
- `euc_renderer/src/graph.rs`: `Overlay` between `Post` and `Ui` in the enum, `ALL` (12
  points) and `name` (`"overlay"`).
- `euc_renderer/src/canvas/mod.rs`: `CANVAS_POINT` is `Overlay`; every canvas pass and the
  feature's use follow it (`paint.rs` reads the same constant).
- `euc_client/tests/client.rs`: the two tests check the executed pass order (post, then the
  canvas, then the UI) instead of the order features were added.
- No code outside the renderer matches `InsertionPoint` exhaustively, so no other arm is
  needed. `SpriteFeature` (the older 2D batch, replaced by the canvas) stays at `Ui`.

**API.**

```rust
pub enum InsertionPoint { /* ... */ Post, Overlay, Ui, Debug, Present }
impl InsertionPoint { pub const ALL: [InsertionPoint; 12]; } // name(Overlay) == "overlay"
```

**Tests.**
- `euc_renderer/tests/canvas.rs`: `the_canvas_draws_under_the_ui_whatever_order_they_are_added`:
  a stand-in feature that modifies the output at `Ui`, added before a canvas and in a second
  renderer after it, runs after every canvas pass in both, as a full frame and over a world.
- `graph.rs`: `insertion_points_are_in_frame_order` (`ALL` sorted, names unique, `Overlay`
  between `Post` and `Ui`).
- The client tests above, on the executed passes.

**Settings.** None.

**Done when.** `cargo test -p euc_renderer`; `cargo test -p euc_client --test client`, with
an adapter; `cargo run -p xtask -- ci`.

**Review.** The canvas declares and records at `Overlay` only; the UI is unchanged; captured
pixels are unchanged (the client and canvas GPU tests pass as they were).

**Spec.** The render graph's insertion points; the Pixel canvas subsection.

**Built (review).** As the Change list says. Provisional on: nothing (REND-18 is `done`).

Choices:
- **One constant.** `CANVAS_POINT` already held every canvas pass and its use, so the move is
  one line; the painter pass (`paint.rs`) and the ink, light, canvas and scale passes follow it.
- **The canvas keeps its use kinds.** A full frame still declares a `Write` and an overlay a
  `Modify`, now at `Overlay`, where nothing else touches the output, so no feature order
  constrains them. The UI's world-layer pass at `Post` still runs before a full canvas, which
  covers it, as before.
- **The client tests check passes, not features.** The order features were added in is no longer
  what places the canvas, so the tests read `FrameReport::passes`: the last post pass, every
  canvas pass, then the UI's.
- **`SpriteFeature` stays at `Ui`.** It is the older 2D batch that the canvas replaces on
  `forward2d`; moving it is not in this scope.
- The renderer test fails with the canvas back at `Ui` (over a world, UI added first: the UI ran
  before the canvas). Captured pixels are unchanged: the canvas GPU tests and the client tests
  pass as they were.

Still open:
- `Features::add` still adds the canvas before the UI; the order no longer matters and is left
  alone.
- The studio's or tools' views of the graph show a new point name, `overlay`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-b.md` B6, #684 (`ef717931`) read on main; record `reviews/done-sweep/REND-23.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; main 6964c53d differs only in docs) and `ci-logs/sweep2/extra-b40.log`. Every dependency is `done`.

### REND-25 Cursor to canvas pixel without a frame

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | XS | — | done |

**Scope.** `window_to_canvas` and `canvas_to_window` take a `&CanvasFrame` but read only its size
and scale mode, so a game builds an empty frame each frame to convert the cursor. Add
`CanvasLayout { width, height, scale }` with `CanvasLayout::of(&CanvasFrame)`, make the two
functions take it (keeping thin wrappers over a frame), and add `Client::cursor_canvas()` that
returns the cursor's canvas pixel for the last canvas frame. Tests: the existing conversion tests
pass through both forms; a cursor in the border gives `None`.

**Spec.** The renderer spec's pixel canvas; `canvas/mod.rs`.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_renderer canvas::tests`; `cargo test -p euc_client --test client_2d cursor_reads_as_a_canvas_pixel`, both with an adapter; `cargo run -p xtask -- ci`.

**Built (review).** `CanvasLayout` in `canvas/mod.rs`, with `of`, `viewport`, `window_to_canvas`
and `canvas_to_window`. The free functions over a `CanvasFrame` stay and call it, so callers are
unchanged. `Canvas2d::layout()` reads the last submitted frame. `Client::cursor_canvas()` takes
the cursor from the input map (window pixels, physical, as `Client::size` is) and that layout.
The round-trip test runs both forms. A new test follows the submitted frame. `client_2d`'s
`cursor_reads_as_a_canvas_pixel` feeds mouse positions to a headless client and checks the
pixel, the borders, and no frame giving `None`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-a.md` A5, with the Done when line added; record `reviews/done-sweep/REND-25.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### REND-26 A small built-in pixel font and outlined text

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | — | done |

**Scope.** `BitmapFont::new` takes any glyph size from a game's own texture, but the only
built-in font is the 8×8 debug font, which is large on a 480×270 canvas, and text has no way to
stay readable over busy ground. Add a built-in 4×6 (or 5×7) ASCII font generated in code (no
third-party font data; check the licence of any source used), and `TextStyle` options on
`BitmapFont::quads`: a one-pixel outline or drop shadow in a second colour, and a padded
background box. Document drawing HUD text at window resolution over a scaled canvas with
`euc_ui`, or say in the spec that it is not supported yet. Tests: glyph coverage for printable
ASCII, quad counts with each style, and a golden of one outlined string.

**Spec.** The renderer spec's pixel canvas (fonts); `canvas/font.rs`; the UI runtime spec on HUD
text.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_renderer canvas::font`; `cargo run -p xtask -- ci`.

**Built (review).** In `canvas/font.rs`:
- **Font.** `SMALL_GLYPHS` is 95 glyphs drawn for this engine, three bits by six rows each. No
  font was copied, so there is no licence to check. `BitmapFont::small` uploads it as 16 × 6
  cells of 4 × 6.
- **Styles.** `TextStyle { tint, effect, background }` (with `new`, `outlined`, `shadowed` and
  `boxed`) is the input to `BitmapFont::styled_quads`. `quads` keeps its signature and is the
  plain style.
- **Background box.** The box is the font's new `solid` cell, stretched with `sized`. Both
  built-in fonts fill grid cell 95 (free in both) for it, and the source rect stays one texel
  inside the cell.
- **Spec note.** The renderer spec now says that HUD text at window resolution goes through
  `euc_ui`, which draws after the canvas.

Tests:
- `small_font_covers_printable_ascii_with_distinct_glyphs`: every printable character has a
  glyph, every glyph but space has ink, and no two glyphs are alike.
- `styles_add_their_quads`: 5, 10, 45 and 46 quads for plain, shadow, outline and outline with
  box; the plain style equals `quads`; the box rectangle; no box without a `solid` cell.
- `an_outlined_string_matches_its_golden`: a CPU raster of "Hi!" outlined, compared to an ASCII
  golden.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-a.md` A6, with the Done when line added; record `reviews/done-sweep/REND-26.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### REND-27 Streaming canvas textures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
|| P3c | S | — | done |

**Scope.** A game that draws its whole frame on the CPU calls `Canvas2d::update_texture` every
frame with a fresh `Vec`, which the canvas keeps as its device-loss copy. Add a streaming
texture: `create_streaming_texture(w, h)` keeps no CPU copy (after a device loss it reads as
transparent until the next write, and the game redraws anyway), `write_texture(tex, &[u8])`
copies into a reused staging buffer, and `write_rect(tex, rect, &[u8])` updates a sub-rectangle.
Tests: a streaming texture survives a simulated device loss as transparent and recovers on the
next write; a sub-rectangle write changes only its texels; no allocation per frame after the
first (counted with the memory module's tagged allocator).

**Spec.** The renderer spec's pixel canvas and device-loss restore (KERN-17); `canvas/mod.rs`.

**Built (review).** The code is in `canvas/stream.rs`. Each `Stream` holds its size, a full-size
staging buffer and a dirty rectangle.

Differences from the scope:
- The scope says "keeps no CPU copy". The staging buffer is the texture's size, so the saving is
  not memory. It is the `Vec` the game no longer hands over each frame, and the restore it no
  longer gets: `reupload_all` zeroes the staging and recreates the texture transparent.
- The upload covers the dirty band's whole rows rather than the exact rectangle. `euc_rhi`'s
  `write_texture` wants `bytes_per_row × rows` bytes from the slice start, which a sub-rectangle
  ending on the bottom row of the staging cannot give without repacking. Whole rows read one
  contiguous slice.

Tests:
- `stream::tests`: writes land in the staging and grow the band; bad rectangles, lengths and
  texture kinds are refused; `reupload_all` clears streams and queues their creation; removal
  forgets them.
- `client_2d`'s `streaming_texture_survives_device_loss_as_transparent`: transparent before the
  first write; a 2×2 rectangle write changes exactly its four texels on the GPU; transparent
  after a simulated loss; red again after the next write.
- `stream_alloc` (harness off): 600 frames of full and rectangle writes allocate nothing.

The review of PR #345 found one must-fix, M1: a failed device call lost work for good. Now a
create that fails stays queued, a band whose write fails stays dirty, the rest of the frame's
work still runs, and `upload` returns the first error. `canvas.rs`'s
`a_refused_streaming_texture_stays_queued_without_blocking_the_others` makes a stream wider than
the adapter allows ahead of a normal one. Every frame fails while it is queued, and once it is
removed the normal stream draws, which the old code dropped. The RHI test device cannot fail one
`write_texture` on demand, so the band retry has no test of its own.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the REND-27 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### REND-28 Motion vectors across a tick-interpolation snap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REND-17 | done |

**Goal.** When a tracked entity snaps (`PreviousTransform::snap`, or a `shift` with `teleport`:
a teleport, a respawn, a correction past netcode's snap distance), the instance that draws it
moves with `GpuScene::teleport` on the first frame that draws the new pose, so its motion
vectors are zero on that frame and TAA, motion blur and temporal upscaling do not smear it
across the screen. The next frame's motion is normal again. Skinned characters lose their
joints' motion too, so a respawn that resets the animation does not smear the limbs.

**Read first.** Renderer spec, Implementation status (the REND-17 paragraph, which names this
gap) and GPU scene; physics spec, "Done (tick interpolation of the drawn pose, REND-17)";
character-rendering spec, CHAR-01's ECS path. `euc_physics/src/tick_interp.rs`
(`PreviousTransform`, `TickRecorder::record`, `drawn_blended`) and `src/ecs.rs`
(`drawn_transform`); `euc_renderer/src/scene.rs` (`set_transform`, `teleport`, `end_frame`,
`set_skin`, the palette and its previous copy); `euc_char_render/src/feature.rs` (`extract`,
`sync_ecs`, `Characters::set_transform`).

**Change.**
- `euc_physics/src/tick_interp.rs`: `PreviousTransform` gains `snaps: u32`, a wrapping count
  of the entity's discontinuities. `snap`, and `shift` with `teleport`, add one; the record and
  `hand_over` keep it. New `drawn_snaps(world, entity) -> u32`: the count of the nearest
  tracked holder at or above the entity (the one `drawn_transform` blends with), 0 with none.
- `euc_renderer/src/scene.rs`: `teleport` also copies a skinned instance's current joint
  palette to its previous one, so a teleport after `set_skin` is no motion for the joints
  either. New `previous_transform(id) -> Option<Mat4>`, the CPU twin of the previous
  transform the GPU reads, beside `transform`.
- `euc_char_render/src/feature.rs`: `ExtractedCharacter` carries `snaps` from
  `drawn_snaps`; `sync_ecs` poses first, then teleports a character whose count changed
  since the last extract (`Characters::teleport`, new) and moves the rest as before.

**Why a count and not the flag.** `teleport` is cleared by the next tick's record. A frame
that runs two or more ticks (a catch-up frame, a hitch) can record over a snap before anything
draws it, and the drawn pose then jumps with no flag set. A count that only grows is seen
however many ticks ran, and costs four bytes on an entity that is already tracked. The
drawer keeps the last count it saw per entity, as the character feature already keeps the
last extract.

**API.**

```rust
// euc_physics
pub struct PreviousTransform { pub pose: WorldTransform, pub teleport: bool, pub snaps: u32 }
pub fn drawn_snaps(world: &World, entity: Entity) -> u32;
// euc_renderer
impl GpuScene { pub fn previous_transform(&self, id: InstanceId) -> Option<Mat4>; }
// euc_char_render
impl Characters {
    pub fn teleport(&self, scene: &mut GpuScene, id: CharacterId, position: WorldPos,
        rotation: Quat, scale: Vec3) -> Result<(), CharacterError>;
}
```

**Steps.** The count and `drawn_snaps` with physics tests; `GpuScene::previous_transform`
and the palette catch-up with scene tests; the character feature's teleport with an ECS test
through the real `TickRecorder`, `publish_tick_alpha` and `GpuScene`; the docs.

**Tests.**
- `euc_physics/tests/tick_interp.rs`: `snaps_count_discontinuities_and_survive_the_record`
  (snap, a teleporting shift and two records; a plain shift and `track` add none; a child
  reads its holder's count; an untracked entity reads 0).
- `euc_renderer` scene: `a_teleport_is_no_motion_for_the_instance_or_its_joints`
  (`previous_transform` equals `transform` after a teleport, the previous palette equals the
  palette, and a later `set_transform` has the old pose as previous).
- `euc_char_render`: `a_snapped_character_has_no_motion_on_its_first_frame`: a tracked pawn
  moving every tick is drawn with motion; it snaps across the map, and the frame that draws it
  there has previous equal to current; the next frame between ticks has motion again; a
  snap recorded over by two ticks in one frame still teleports.

**Settings.** None.

**Done when.** `cargo test -p euc_physics --test tick_interp`; `cargo test -p euc_renderer
scene`; `cargo test -p euc_char_render`, with an adapter; `cargo run -p xtask -- ci`.

**Review.** The count is cosmetic like the rest of `PreviousTransform` (not reflected, in no
state hash); spawn and origin moves were already no motion (`GpuScene::spawn` starts previous
at current, `rebase` moves both); no shader or material changes.

**Spec.** Renderer spec, Implementation status (REND-17); physics spec `PreviousTransform`.

**Built (review).** As the Change list says, in three crates:
- `euc_physics`: `PreviousTransform::snaps` and `drawn_snaps`. The record now writes the pose
  and the flag in place instead of a new struct, so the count survives it.
- `euc_renderer`: `GpuScene::teleport` copies a skinned instance's palette to its previous
  palette; `GpuScene::previous_transform` is new.
- `euc_char_render`: `ExtractedCharacter::snaps`, `Characters::teleport`, and `sync_ecs` now
  poses before it moves, so the teleport's palette copy sees this frame's joints.

Provisional on: nothing (REND-17 is `done`).

Choices:
- **A count, not the flag**, for the reason above. The flag stays as it was for the blend.
- **The joints too.** A respawn usually resets the animation, and a teleport that left the
  previous palette alone would still smear the limbs locally. A teleport made before this
  frame's `set_skin` keeps the old behaviour for the joints, which is why the feature poses
  first.
- **Spawn and origin moves** needed nothing: `spawn` starts the previous pose at the current
  one, and `rebase` moves both (the REND-10 and REND-33 tests cover it).
- **Only characters** read the count. They are the only instances drawn from the ECS through
  `drawn_transform` today; lights, audio and VFX attachments keep no motion history.

Tests: `snaps_count_discontinuities_and_survive_the_record` (physics),
`a_teleport_is_no_motion_for_the_instance_or_its_joints` (scene), and
`a_snapped_character_has_no_motion_on_its_first_frame` (`euc_char_render/tests/ecs.rs`,
through `TickRecorder`, `publish_tick_alpha`, the renderer and `read_instances`; it fails with
the teleport taken out).

Still open:
- Particles attached to a snapped entity (`euc_vfx::attach`) still emit along the jump for one
  frame; VFX keeps its own history and would read `drawn_snaps` the same way.
- A game that draws instances from its own ECS components through `GpuScene` must read
  `drawn_snaps` itself; there is no generic ECS mesh-instance feature yet.
- `hand_over` copies the count with the pose, so the entity taking another's place teleports
  when the two counts differ, and not when they happen to match.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-REND-28.md`), and the scene filter in `ci-logs/done-sweep/extra-b28.log` (23 passed); record `reviews/done-sweep/REND-28.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### REND-29 Tick interpolation for 2D entities

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REND-17 | done |

**Goal.** A 2D game's sprites move every canvas frame instead of every tick: an entity's pose
on the canvas's plane is kept at the start of the tick beside its current one, recorded as
each tick begins, blended at the frame's alpha and snapped on a discontinuity, by the same
rules as the 3D path's (REND-17). At alpha 1 the canvas draws exactly today's pixels.

**Read first.** Renderer spec, Implementation status (REND-17) and Pixel canvas; physics spec,
"Done (tick interpolation of the drawn pose, REND-17)"; `euc_physics/src/tick_interp.rs`
(the 3D rules this copies); `euc_renderer/src/canvas/mod.rs` and `sheet.rs` (`CanvasQuad`
takes whole pixels, `SpriteSheet::quad`, `rotated`, `direction_for`); `euc_kernel`'s
`TickClock`; `euc_client`'s `Client::play_ticks`; `xtask/src/server.rs` `LEAN` (a 2D client
links no `euc_physics`); `euc_gameplay_topdown` (`Walker::pos` in metres, `world_to_px`).

**Where it lives.** `PreviousTransform` and `TickAlpha` are in `euc_physics` with the 3D
`WorldTransform`, and the lean 2D client must not link physics (`LEAN`). 2D entities are a
game's own: the engine's 2D movers (`Walker`, `ArcadeCar`) are plain structs, not
components, and the canvas takes a frame of quads built each frame. So the 2D pose is a plain
value type in the canvas module, `canvas/interp.rs`, that a game keeps per entity, and also a
component so an ECS game records them all at once. Nothing below the renderer changes.

**Change.** `euc_renderer`: new `src/canvas/interp.rs`; exports in `canvas/mod.rs` and
`lib.rs`. No other crate.

**API.**

```rust
pub struct Pose2d { pub position: Vec2, pub rotation: f32 }       // radians, +x toward +y
impl Pose2d { pub fn new(position: Vec2, rotation: f32) -> Self; pub fn at(position: Vec2) -> Self; }

pub struct TickPose2d { /* previous, current, teleport */ }
impl Component for TickPose2d {}
impl TickPose2d {
    pub fn new(pose: Pose2d) -> Self;
    pub fn record(&mut self);                 // as a tick begins
    pub fn set(&mut self, pose: Pose2d);
    pub fn set_position(&mut self, position: Vec2);
    pub fn snap(&mut self);                   // after a teleport: current until the next record
    pub fn snap_to(&mut self, pose: Pose2d);
    pub fn shift(&mut self, by: Vec2);        // a correction: both poses move
    pub fn current(&self) -> Pose2d;
    pub fn previous(&self) -> Pose2d;
    pub fn snapped(&self) -> bool;
    pub fn drawn(&self, alpha: f32) -> Pose2d;
}
pub struct TickRecorder2d { /* its query */ }
impl TickRecorder2d { pub fn new() -> Self; pub fn record(&mut self, world: &mut World); }
pub struct TickAlphaHold { /* held */ }
impl TickAlphaHold {
    pub fn new() -> Self;
    pub fn alpha(&mut self, clock_alpha: f32, ticks_ran: u32, ticks_due: u32) -> f32;
    pub fn held(&self) -> bool;
}
```

**Steps.** The types and their unit tests; the spec's Pixel canvas gets a paragraph on the
loop a 2D game runs; progress and Implementation status.

**Tests** (`canvas::interp::tests`).
- `a_sprite_at_constant_speed_is_drawn_evenly_spaced`: a `TickClock` at 60 Hz and 240 frames
  a second, four pixels a tick, gives one whole pixel every frame; the control without the
  blend stands still three frames in four; at 30 frames a second it moves eight pixels a
  frame.
- `alpha_one_draws_todays_pixels`: a sprite sheet's turned quad at `drawn(1.0)` equals the one
  at the current pose, and at `drawn(0.0)` the previous pose's.
- `the_endpoints_are_exact`: 256 seeded pose pairs, bit for bit at alpha 1, above it,
  infinity and NaN (current) and at 0, -0, below it (previous).
- `rotation_turns_the_short_way`, `a_snap_draws_no_in_between_frame_and_a_shift_keeps_the_segment`,
  `the_alpha_holds_while_paused`, `the_recorder_records_every_component`.

**Settings.** None.

**Done when.** `cargo test -p euc_renderer canvas::interp`; `cargo run -p xtask -- ci`.

**Review.** The blend happens before the game rounds to canvas pixels; the endpoints are exact;
the hold matches `euc_physics::publish_tick_alpha`; the lean client's tree is unchanged.

**Spec.** Renderer spec, Implementation status (REND-17); the 2D canvas sections.

**Built (review).** As above, in `canvas/interp.rs`.

Provisional on: nothing (REND-17 is `done`).

Choices:
- **In the canvas, not in physics.** The lean 2D client links no physics, and 2D movers are
  plain structs, so the pose is a value type a game keeps beside its own entity data. It is
  also a component, with `TickRecorder2d` recording every one through a query kept across
  ticks, for a game that keeps its 2D entities in the ECS.
- **The alpha.** `TickAlphaHold` repeats `publish_tick_alpha`'s hold (alpha 1 from a frame
  that ran fewer ticks than were due until a tick runs) in ten lines, since the canvas cannot
  call physics. A client that runs physics' `TickInterpolationPlugin` passes its `TickAlpha`
  instead, so a canvas over a 3D world uses one alpha.
- **Units are the game's.** `CanvasQuad::dst` is whole pixels, so the game converts the drawn
  pose to pixels as it converts the current one; the blend comes first and the rounding once.
  At four pixels a tick and four frames a tick that is one pixel a frame.
- **f32 and a lerp, not a slerp.** A 2D heading is one angle: the turn is brought into
  [-π, π] and scaled. Positions are `f32` as the 2D movers' are.
- **No snap count.** The canvas keeps no motion history, so the flag is enough; REND-28's count
  is for drawers with motion vectors.

Still open:
- Nothing calls it yet: a 2D game or starter adopts it in its own loop (record before each
  tick, `drawn` with the frame's alpha). `euc_gameplay_topdown`'s movers do not carry one.
- `FollowCamera2d` follows whatever target the game passes; a game that follows the drawn
  pose gets a camera that moves every frame too.
- No 2D kernel plugin: an ECS 2D game calls `TickRecorder2d::record` itself, as a world
  stepped by hand calls the 3D record.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-b.md` B7, #678 (`4c9c8cb1`) read on main; `canvas::interp` in `extra-b40.log` L170 to L180; record `reviews/done-sweep/REND-29.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; main 6964c53d differs only in docs) and `ci-logs/sweep2/extra-b40.log`. Every dependency is `done`.

### REND-30 Frame arenas for render recording

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MEM-03 | done |

**Goal.** Recording closures and per-view build lists stop heap-allocating in steady state, as the
renderer's invariant 8 asks; no renderer crate uses a frame arena today. Off the P3b → P4 gate.
Filed by the REND-07 done ruling (`reviews/done-sweep/conformance-ruling-3.md` C6).
- Transient bind-group entries and labels come from the frame's arena or reused scratch. Today the
  translucency executor clones `entries` (`translucency.rs`:548), builds a `vec!` in
  `BindGroupDesc::sequential` (:536) and a `String` label (:546) per pipeline per run, and the
  deferred path clones `resources` per group (`deferred.rs`:731 to :744, :1691 to :1705).
- Per-view lists (`translucency.rs`'s sort and run lists and the list bytes, :376, :377, :410, :428,
  :477) reuse buffers kept on the feature.
- `MaterialRuntime::update_decals`' per-frame map and vectors (`by_id`, `runs` and the per-range
  bytes, `euc_materials/src/runtime.rs`:1784) reuse scratch kept on the runtime
  (`reviews/done-sweep/conformance-ruling-4.md` N7).

**Tests.** `bench_frame_steady_state` as the spec names it: a counting allocator over 100 warmed
frames of the deferred pipeline with translucent instances, and a hard limit of 0.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) ("Invariants" item 8, "Known traps").

**Built.** Every bullet above, and one step past the first: an executor's bind groups
are now kept across frames, so a steady frame builds no `BindGroupDesc` and creates no backend
bind group at all.
- `src/bind_cache.rs` (new): `BindGroupCache` keys a group by its layout and its entries'
  handles (an inline array of up to `MAX_CACHED_ENTRIES` = 24, compared over the used part),
  creates it on the first bind and hands the kept handle out after that. A group unused for
  `BIND_GROUP_KEEP_FRAMES` (3) frames is destroyed at `ResourcePool::end_frame`; a binding array,
  a larger group or a failed create binds as a transient group, as before. `PassContext::bind`
  and `bind_sequential` take entries as an iterator, so a call site passes arrays.
  `ResourcePool::bind_groups` exposes it and its `BindCacheStats`.
- `graph.rs`: `PassContext::begin_render_pass` sorts the pass's own colour list in place and
  takes the attachment list and label from a `RecordScratch` kept on the pool, one per command
  list recorded at once, and gives them back after the call. Each executor runs inside an
  `euc.render.record` profiler zone.
- `deferred.rs`: `SceneDraw::record_bins` and `fullscreen_draw` bind kept groups;
  `sampled`/`resolve` are fixed-size arrays, not `Vec`s. `DirectDrawFeature::prepare` refills
  its item list and byte lists kept on the feature (a bin's items are one run of the sorted
  list, so no per-bin list), and writes the counts from a stack array.
- `forward_light.rs`: `ForwardLightReads`, `ForwardFogReads` and `ForwardVolumeReads` gain
  `bind_entries` (arrays); `entries` keeps its `Vec` for the crates that call it.
- `translucency.rs`: the glass build fills a `BuildScratch` on the feature (sort items, a
  slot-sorted draw table in place of the per-frame `BTreeMap`, keys, batches, list bytes, the
  queue, its order and runs, the sources). Lists that move into the pass (the draws, the span
  table, one flat payload list in place of a `Vec` per span, the setups and recorders) come back
  through `Spares` when the pass drops them. `TranslucentQueue::drain_into` keeps the queue's
  capacity; `queue_order_into` and `queue_spans_into` fill given lists. The executor resolves
  its forward entries once and binds kept groups.
- `renderer.rs`: the views, view buffers, feature names, created resources and the frame
  context are kept in a `FrameScratch`; exported names are written into a kept `String`.
  `Renderer::render` opens `euc.render.prepare`, `.build`, `.compile`, `.execute` and
  `.submit` zones on the job system's profiler (`FrameContext::zone` for executors).
- `euc_materials` `runtime.rs`: `update_decals` refills `decal_targets` (a state per instance,
  replacing the per-frame `by_id` map) and `frame_decals` in place; `update_instances` keeps the
  instances' names until the set changes and lends each entry's material name and switches to
  `ensure_slot` instead of cloning them.

Measured with `bench_frame_steady_state` (`tests/bench_frame_steady_state.rs`, new, no
harness): the deferred pipeline with 96 boxes (24 opaque, 48 one-sided glass in two materials,
24 two-sided glass), 160 × 96, 100 frames after 20, counting allocator, lavapipe on a 4-vCPU
cloud VM. The renderer had no frame benchmark before this; the "before" column is the same file
against `main` at ef71793.

| | Before | After |
|---|---|---|
| Allocations a frame, release | 6,066 | 999 |
| Allocations a frame, debug | 6,850 | 1,150 |
| `Renderer::render` CPU, release, median of 100 | 1.64 ms | 0.47 ms |

What went away, by where it was: the transient bind groups (two per scene-draw bin, two per
translucent draw and back-face draw, two per full-screen pass, each a label `String`, an entries
`Vec`, a layout-description clone, a backend view per texture and the backend's group: most of
the 5,067 that went); the translucent pass's per-view lists (the sort list, the `BTreeMap` of
draws, keys, draws, batches, queued items, back faces, list bytes, the queue, its order, a `Vec`
per span, setups, recorders: 30 a view); the translucent executor's entries `Vec` and clone per
draw; `begin_render_pass`'s colour list, its sorted copy and its label; the direct-draw
feature's per-bin lists (25 a frame); the renderer's views, buffers, names, created list and two
`format!`s per view; the decals' map and runs. In release a frame's remaining 999 are, by zone:
prepare 13, build 75, compile 581, execute 260 (of which record 131), submit 70. Traced call by
call (a debugger on the counting allocator inside each zone): every allocation in `record` is
inside `euc_rhi` or `wgpu` (a texture view per attachment in `begin_render_pass`, `BufferDesc`
and `TextureDesc` clones in its checks, its breadcrumbs, the backend's command lists); every one
in `build` is the render graph's own per-frame structure (`add_resource` and `scoped_name`
strings, `add_pass` boxes) but the glass setup's box; `compile` is the graph's compile and
`to_json`. `MaterialRuntime::begin_frame` allocates nothing over 100 steady frames with decals
(`euc_materials/tests/decal_steady_state.rs`, new).

Provisional on: nothing (MEM-03 is `done`).

Choices:
- **Kept bind groups, not arena descriptors.** `BindGroupDesc` owns a `String` and a `Vec`
  (`euc_rhi`, a protected path), so an arena could only move those allocations; keeping the
  group removes them and the backend's per-bind work with them. Generational handles make the
  key safe: a destroyed resource's handle never matches again, and its group ages out.
- **Reused scratch, not `FrameArena`.** `FrameArena::alloc` places one value and the renderer
  forbids `unsafe`, so per-view lists are `Vec`s kept on the feature or the renderer; their
  capacity is the high-water mark. Lists that a pass owns go back through a shared spare list
  when the pass drops them, which also covers a culled pass.
- **Unstable sorts.** `order` and `queue_order` sort by keys made total by their last
  tie-break (instance id; position), so `sort_unstable_by` gives the stable sort's order without
  its buffer; the existing ordering tests cover them.
- **The limit is on what the renderer owns.** The literal "0 allocations in the frame" needs
  the RHI to record without allocating and the graph to keep its structure across frames. The
  bench therefore asserts: `build` and `record` allocate the same number of times every frame;
  no bind group is created once frames repeat and none falls back to a transient one; `record`
  stays within 192 a frame (171 measured in debug, all the RHI's). The other zones are printed.
- **Zones through the kernel's profiler.** The bench counts per phase through `ProfilerHooks`
  on a job system without workers, so the renderer gains Tracy-style `euc.render.*` zones a
  profiler can use, and no test-only hook.

Still open:
- RHI-32 (filed): recording without allocating in `euc_rhi` (attachment views kept per texture,
  no descriptor clones in checks, reused pass lists); then `record`'s limit goes to 0.
- The graph's per-frame structure (pass boxes, resource names, compile, `to_json` every frame,
  `FrameReport`'s pass names): REND-11's topology cache. Filed as REND-53.
- Other crates' executors still call `bind_transient` (lighting 16, geometry 28, environment 42,
  VFX 17, post 8, terrain 12, materials 11 and others); each moves to `PassContext::bind` in its
  own change. `visbuffer.rs` and the canvas in this crate do too: neither is in the deferred
  frame this bench measures. Filed as REND-53.
- A source with `ordered` (VFX-26) still gets a `Vec` per span; the translucent setup and
  recorder boxes are the graph's closure shape.
- `MaterialRuntime::update_instances` still clones `frame_shadow` and `frame_translucent` into
  the scene each frame when they are not empty.

Person check:
- (Delegated, Decision Maker, 2026-12-08: decided, the bench's limits stand as REND-30's gate; the spec's zero for the whole frame is REND-53's, batch41-ruling-b R1.) The allocation limit in `bench_frame_steady_state` is not the spec's literal 0 (see Choices).
- (Delegated, Decision Maker, 2026-12-08: met, #688 changes no shader or material source and `STANDARD_OPAQUE_HASH` passes, batch41-ruling-b R1.) No shader, pipeline or material changed: PSO and material hashes are unchanged.
- (Delegated, Decision Maker, 2026-12-08: met, a dev-dependency only, batch41-ruling-b R1.) No new crate edge: `euc_materials` gains `euc_memory` (layer 0) as a dev-dependency only.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-b.md` R1, #688 (`09adfacc`) read on main; `bench_frame_steady_state` passes in the base ci (L10481); the limit decided; filing: REND-53; record `reviews/done-sweep/REND-30.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### REND-31 Static meshes from world partition into the compact scene

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-10, WPART-07, WPART-27 | done |

**Goal.** A streamed world's static meshes reach the renderer as compact static instances
through the engine's own client path, and the renderer's origin follows world partition's. Off
the P3b → P4 gate. Filed by the REND-10 done ruling (`reviews/done-sweep/batch23-ruling-b.md` B5)
as "what REND-10 left": this is the first of three pieces (see Split below). Today nothing in
the engine calls `spawn_static` or `set_origin`, so compact instances and origin moves exist only
in tests, and every game would write the same cell-to-scene bookkeeping.

**Read first.** Renderer module spec: GPU scene, Data formats (the compact layout), What to build
item 9, RENDER-D5; REND-10 above (its Built paragraph). World partition module spec: Payload
registry, HLOD, origin rebasing; `euc_world/src/activate.rs` (`CellPayloadKind`, its call
order), `hlod.rs` (the `MHLD` format this follows), `grid.rs` (`loose_bounds`),
`partition.rs` (`register_payload_kind`, `local_origin`). `euc_world_render/src/proxies.rs`
(the shared handle synced once a tick that this copies). `euc_nav_world/src/kind.rs` (a
payload kind with data layers). `engine/layers.ron`: `euc_world_render` already depends on
`euc_world`, `euc_geometry` and `euc_renderer`; no new edge.

**Change.** `euc_world`: `src/static_mesh.rs` (new; the payload's format), `src/lib.rs`.
`euc_world_render`: `src/statics.rs` (new), `src/lib.rs`, `Cargo.toml` (`euc_ecs`, a lower
layer), `tests/statics.rs` (new). Docs: this WP, the renderer and world partition specs'
Implementation status, `progress.md`. No renderer, geometry or shader change.

**API.**

```rust
// euc_world
pub const STATIC_MESHES_KIND: u64 = payload_kind_hash("static_meshes");
pub const STATIC_MESHES_MAGIC: [u8; 4] = *b"MSTM";
pub const STATIC_MESHES_VERSION: u16 = 1;
pub struct StaticMesh {
    pub mesh: AssetId, pub material: AssetId, pub position: WorldPos,
    pub rotation: Quat, pub scale: Vec3, pub flags: u32,
}
pub struct StaticMeshes { pub cell: CellId, pub meshes: Vec<StaticMesh> }
impl StaticMeshes {
    pub fn encode(&self) -> Result<Vec<u8>, WorldError>;
    pub fn decode(bytes: &[u8]) -> Result<StaticMeshes, WorldError>;
}

// euc_world_render
pub trait StaticAssets {
    fn geometry(&mut self, mesh: AssetId) -> Option<GeometryId>;
    fn material(&mut self, material: AssetId) -> Option<MaterialId> { Some(MaterialId::DEFAULT) }
}
pub fn static_cell_frame(cell: CellId, grid: &GridDesc, meshes: &[StaticMesh]) -> CellFrame;
#[derive(Clone)] pub struct WorldStatics { /* Arc<Mutex<..>> */ }
impl WorldStatics {
    pub fn new() -> Self;
    pub fn payload_kind(&self) -> StaticMeshesKind;
    pub fn sync<B: AsRef<[u8]>>(&self, partition: &WorldPartition<B>, renderer: &mut Renderer,
        assets: &mut dyn StaticAssets);
    pub fn apply(&self, scene: &mut GpuScene, grid: &GridDesc, assets: &mut dyn StaticAssets);
    pub fn static_cell(&self, cell: CellId, layer: Option<DataLayerId>) -> Option<StaticCellId>;
    pub fn counters(&self) -> StaticCounters;
}
pub struct StaticMeshesKind; // impl CellPayloadKind ("static_meshes", not server relevant)
pub struct StaticCounters { pub staged: u32, pub live_cells: u32, pub instances: u32,
    pub compact: u32, pub waiting: u32, pub refused: u64 }
```

**Steps.**
1. `StaticMeshes` (`MSTM` version 1, little-endian): a 20-byte header (magic, version, a zero
   `u16`, the cell's bits, the count) and 88 bytes a mesh (mesh and material ids, the position as
   three `f64`, the rotation as four `f32`, the scale as three `f32`, the flags). One valid
   encoding: `decode` refuses a wrong length, a zero mesh id, a non-finite number, a rotation
   whose length is more than 1e-3 from 1 and a zero scale, and never panics. The cook writes it
   (not built here: there is no cook step that reads placed objects yet, WPART-08 says so too).
2. `static_cell_frame`: the cell's loose bounds on the ground (every object assigned to the cell
   has its pivot in them), and a reference height halfway between the lowest and highest mesh,
   with a vertical half range of at least `CellFrame::VERTICAL_HALF_RANGE_M`. A function of the
   cell, the grid and the payload only, so a cell always gets the same frame.
3. `StaticMeshesKind` stages decoded payloads per cell and data layer as the partition calls it
   (`on_loaded` decodes, `on_activate` and `on_layer_activate` make a set wanted,
   `on_deactivate` and `on_layer_deactivate` unwant it, `on_unloaded` and
   `on_layer_unloaded` drop it). It holds no renderer: the partition's callbacks see only the
   ECS world. A payload that does not decode fails its cell.
4. `WorldStatics::apply`, once a tick after the partition's update: a set that is no longer
   wanted (or was reloaded) loses its static cell with `remove_static_cell`; a wanted set without
   one gets `add_static_cell(static_cell_frame(..))` and spawns its meshes with `spawn_static`.
   A mesh whose geometry or material the assets do not have yet waits and is asked for again on
   the next tick, so a cell shows what is loaded instead of holding everything back. A spawn the
   scene refuses (full) waits the same way and counts in `refused`. Work is in cell order, then
   layer order, so two runs do the same.
5. `WorldStatics::sync` = `renderer.set_origin(Some(partition.local_origin()))` then `apply` on
   the renderer's scene with the manifest's grid: the scene origin is the partition's from the
   next frame on, and the renderer's own 2,048 m rule is off for a game that streams.

**Tests.** `euc_world/src/static_mesh.rs`: encode and decode round-trip; each refusal; every
truncation and a run of random byte flips decode without panicking.
`euc_world_render/tests/statics.rs` (lavapipe; each returns early without an adapter), over a
`WorldPartition` streaming a cooked manifest 100 km from the world origin:
`streamed_statics_reach_the_scene` (a source walks across the world: the scene has one static
cell for each active cell with meshes and every mesh as a compact instance within a quantisation
step of its `f64` position; cells that unload take their instances with them, and the end state
is an empty scene); `the_scene_origin_follows_the_partition` (after `sync` and a frame,
`GpuScene::origin` is `local_origin`, which has moved off the world origin);
`a_mesh_waits_for_its_assets` (a geometry that arrives three ticks late is spawned then, the rest
at once); `what_does_not_fit_is_stored_full` (a stretched mesh is a full instance in the same
cell and leaves with it); `a_layer_brings_its_statics_and_takes_them_away`.

**Settings.** None. Streaming distances and the origin policy are world partition's.

**Done when.** `cargo test -p euc_world -p euc_world_render`, `cargo run -p xtask -- ci`.

**Review.** No renderer or shader change. The callbacks never touch the scene. A cell's frame is a
function of the cell and its payload. Nothing here runs on a server (`server_relevant` false).

**Built.** As above. Provisional on: WPART-27 (done), whose crate this adds to.
Measured on lavapipe: a source walking a row of twelve 128 m cells 100 km from the world origin
keeps several cells live at once (more than one, never all twelve), loading ahead and unloading
behind; every streamed mesh is a compact instance within half a
24-bit step of its `f64` position, and the scene is empty again once the source leaves. Choices
made here:
- **The client path lives in `euc_world_render`**, the client crate that already links
  `euc_world` and `euc_renderer` (WPART-27). `euc_client` links neither world crate, and the
  renderer has no edge to `euc_world`; no new edge is needed.
- **A payload kind of its own (`static_meshes`, `MSTM`)**, not entity components. The engine
  has no ECS mesh component or extraction for static meshes, and an entity per rock costs ECS
  memory and a spawn for something that never changes. A flat list decodes in one pass, and a
  server never loads it (`server_relevant` false). The format is in `euc_world`, beside
  `MHLD`, so the cook can write it without linking a renderer.
- **Positions as `f64` world metres** in the payload: the cook does not need to know the
  renderer's cell frame or bit widths, which can change without a re-cook.
- **One renderer static cell per world cell and data layer.** A layer's meshes come and go
  with the layer through `remove_static_cell`, without touching the base set.
- **The frame is the cell's loose bounds**, since an assigned object's pivot may sit up to
  half a cell outside the cell; its reference height is the middle of the payload's meshes.
  With 128 m leaves that is 15 µm horizontal steps.
- **A mesh whose assets are not loaded waits, alone.** The cell shows what is loaded and asks
  for the rest each tick, like HLOD's impostors. A scene that is full counts `refused` and
  retries.
- **The handle mirrors staged state, as `HlodProxies` does.** Partition callbacks see only the
  ECS world, so the kind stages and `sync` applies once a tick; the scene changes at one point
  in the tick.
- **`sync` sets the renderer's origin every tick** from `WorldPartition::local_origin`, so the
  renderer's own 2,048 m rule is off for a streamed world, as RENDER-D5 wants.

Still open:
- **Nothing cooks `static_meshes` yet.** There is no cook step that reads a level's placed
  objects (WPART-08 says the same of HLOD sources); the tests cook payloads by hand. A cook
  processor that writes them from a level's static mesh objects is world partition's. Filed as WPART-35, with the header-cell check.
- **No game client calls `sync` yet.** The engine has no streaming client loop; a game wires it
  as the crate docs show.
- REND-32 and REND-34 (GPU memory) and REND-33 (the precision row, `bench_rebase`) as split below.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` board was not updated: its MCP server does not connect in this container.

Person check:
- (Delegated, Decision Maker, 2026-12-08: approved, `MSTM` version 1 as built; renumbering the renderer's flags or any layout change bumps the version, batch41-ruling-b R2.) The `MSTM` format (version 1, 88 bytes a mesh, `f64` positions) before a cook writes it.
- (Delegated, Decision Maker, 2026-12-08: carried to VER-23, batch41-ruling-b R2.) A run on real GPU hardware; the tests ran on lavapipe only. No golden is added.

**Split.** REND-10 left four things. This WP is the client path. Shaders reading the compact
records in place (the GPU memory) is REND-32: it changes every feature crate's shaders. The
module spec's precision row as written and `bench_rebase` are REND-33: renderer tests and a
benchmark, independent of both.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-b.md` R2, #619 (`724abe9a`) read on main; `MSTM` v1 approved; the real-GPU run carried to VER-23; filing: WPART-35; record `reviews/done-sweep/REND-31.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### REND-32 Shaders read compact static instances in place

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-10 | done |

**Goal.** Every shader in the engine reads a GPU scene instance through accessor functions in
`SCENE_WGSL`, never through the per-instance bindings, so the scene can change how it stores an
instance without touching a feature crate. This is the first of two pieces (see Split below):
the shaders move onto the accessors here, and REND-34 then stores a static instance as its
32-byte record alone, read in place by the same accessors, which drops the 160 expanded bytes a
static instance still costs on the GPU.

**Read first.** Module spec: GPU scene, Data formats (the compact layout). REND-10 and REND-31
above (their Built paragraphs). `euc_renderer/src/shaders.rs` (`SCENE_WGSL` and every shader
in that file), `src/visbuffer.rs`, `src/scene.rs` (group 1, `instance_buffers`),
`src/static_instance.rs` (`STATIC_EXPAND_WGSL`), `tests/static_instances.rs`. Geometry build
spec: the Built paragraphs of GEOM-15 (instance cull), GEOM-19 (per-instance cull data),
GEOM-23 (meshlet cull), GEOM-24 (impostor handoff) and GEOM-25 (impostor cross-fade): each
reads instance data in its shaders. World partition: WPART-27 (the HLOD feature, which
prepends `SCENE_WGSL`). `euc_materials/src/shader.rs` and `compile.rs` (the module hash).

**Change.** `euc_renderer`: `src/shaders.rs`, `src/visbuffer.rs`, `src/scene_readback.rs`
(new), `src/lib.rs`, `tests/scene_accessors.rs` (new), `tests/static_instances.rs`.
`euc_geometry`: `src/culling.rs`, `src/meshlet.rs`, `src/impostor.rs`, `src/instancing.rs`,
`src/skinning.rs`, `tests/skinning.rs`. `euc_materials`: `src/shader.rs`, `src/compile.rs`
(the pinned module hash and a test's names). No Rust API of a feature crate changes; no
buffer, binding number or upload changes.

**API.**

```wgsl
// SCENE_WGSL: the per-instance bindings are renamed scene_transforms, scene_prev_transforms,
// scene_bounds, scene_info and scene_overrides, and only these functions read them.
struct InstanceTransform { r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32> };
fn instance_transform(slot: u32) -> InstanceTransform;
fn prev_instance_transform(slot: u32) -> InstanceTransform;
fn instance_sphere(slot: u32) -> vec4<f32>;   // centre from the scene origin, radius
fn instance_info(slot: u32) -> vec4<u32>;     // geometry, material, flags, palette or NO_SKIN
fn instance_geometry(slot: u32) -> u32;
fn instance_material(slot: u32) -> u32;
fn instance_flags(slot: u32) -> u32;
fn instance_palette(slot: u32) -> u32;
fn instance_tint(slot: u32) -> vec4<f32>;
fn instance_emission(slot: u32) -> vec3<f32>;
// instance_point, prev_instance_point, instance_normal, instance_tangent and
// instance_mirrored keep their signatures and read through the accessors.
```

```rust
pub struct GpuInstance {
    pub transform: [f32; 12], pub previous: [f32; 12], pub sphere: [f32; 4],
    pub info: [u32; 4], pub tint: [f32; 4], pub emission: [f32; 3],
}
impl GpuScene {
    pub fn read_instances(&mut self, device: &Device) -> Result<Vec<GpuInstance>, RenderError>;
}
```

**Steps.**
1. Add the accessors to `SCENE_WGSL` and rename its five per-instance bindings with a `scene_`
   prefix, so a shader that still indexes a column fails to compile instead of reading the
   wrong thing after REND-34.
2. Move every site onto them: the renderer's own shaders (vertex placement, the G-buffer
   pixel, material drops, the debug views, the default translucent material, the visibility
   buffer's classify and resolve), geometry's instance cull and its occlusion pass, the meshlet
   cull, the impostor handoff's placement fetch, the batch keys of instanced draws and
   skinning, and the material graph's G-buffer, decal and translucent stages.
3. `GpuScene::read_instances`: one compute dispatch of `SCENE_WGSL` with a small entry point
   that calls each accessor for every slot and writes the results, then a blocking read. The
   static instance tests read the GPU through it instead of the raw buffers, so they keep
   checking what a shader sees when REND-34 changes the storage.

**Tests.** `tests/scene_accessors.rs`:
`no_shader_outside_the_scene_prelude_reads_a_column` (no source file under `engine/crates`
other than `shaders.rs` names a per-instance binding); `the_accessors_give_what_the_scene_stored`
(compact and full instances 100 km out, a mirrored one, flags, a material, overrides and a
moved instance: every accessor's result equals the column bit for bit, and the flags, tint and
emission what the CPU holds). `tests/static_instances.rs` unchanged in what it asserts, reading
through `read_instances`. Every existing renderer, geometry and materials test, goldens
included, passes unchanged: the pictures are byte-identical.

**Settings.** None.

**Done when.** `cargo test -p euc_renderer -p euc_geometry -p euc_materials` and
`cargo run -p xtask -- ci`.

**Review.** No shader outside `SCENE_WGSL` names a per-instance binding. No binding, buffer,
upload or golden changes. Every material module's hash changes (the prelude is in every
module): cooked PSO payloads must be cooked again.

**Built (review).** As above. Provisional on: nothing (REND-10 is done). Bytes per static
instance on the GPU are unchanged by this piece: 192 (the 32-byte record and the 160 expanded
bytes: 48 transform, 48 previous transform, 16 bounds, 16 info, 32 overrides), and 160 for a
full instance; REND-34 is the piece that changes them. Storage buffers a stage are unchanged
(nine in group 1; the visibility-buffer cull still binds 19). Choices made here:
- **Split in two, the shaders first.** The outline put the accessors, the site moves and the
  storage change in one WP. Moving 25 sites in five crates is mechanical and checkable on its
  own (the pictures and every golden stay byte-identical, and a test keeps new sites off the
  columns); the storage change is then confined to `euc_renderer` and reviewable as a memory
  layout, with its own numbers. Every material module's hash changes in each piece, which
  costs one more re-cook of PSO payloads than one WP would; none is shipped yet.
- **Accessors return whole values (`InstanceTransform`, the info `vec4`), plus field
  helpers.** A compact record decodes its rows together, so a call site that wants all three
  rows asks once; a site that wants one field (`instance_material`) says so, and REND-34 can
  read one word for it.
- **The bindings are renamed, not hidden.** WGSL has no private module scope; a `scene_`
  prefix makes any missed or new site fail to compile once REND-34 removes a column, and the
  source test catches one before that.
- **`read_instances` runs the accessors on the GPU** rather than reading buffers, so tests and
  tools see what a shader sees whatever the storage. It needs compute and one storage buffer a
  stage beyond the scene's; it is not on any frame path.
- Character rendering, terrain, HLOD, VFX and iso had no site: they place instances through
  `instance_point` and its kin, or keep their own instance data.

Still open:
- REND-34 (below): records read in place, the expansion removed, the bytes per static
  instance measured before and after (built).
- The `eucalyptus` board was not updated: its MCP server does not connect in this container.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-C.md P6 (a game's repository re-cooks its PSO payload, `euc-materials pso-payload`, when it moves to this commit or later). Every material module's hash changed (the standard opaque module's is pinned
  again in `euc_materials`): cooked PSO payloads must be cooked again before they are used.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-C.md P7. A run on real GPU hardware; the tests ran on lavapipe only. No golden is added
  or changed.

**Split.** The outline is two WPs: this one (the shaders read through accessors) and REND-34
(the scene stores a static instance as its record alone, read in place).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, with #648 retro-reviewed and clear (`reviews/done-sweep/retro-REND-32.md`); P6 met (a game re-cooks its PSO payload when it moves to this commit); carry: a real GPU run to VER-20 (P7); record `reviews/done-sweep/REND-32.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### REND-34 Compact static instances stored and read in place

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-32 | done |

**Goal.** A compact static instance costs 32 bytes on the GPU, its record and nothing else:
`SCENE_WGSL`'s accessors (REND-32) decode it in place from its cell's entry wherever a shader
reads it, and the expansion pass and its 160 expanded bytes per static instance are gone. An
origin move writes the cell table and the full instances only.

**Read first.** REND-10, REND-31 and REND-32 above (their Built paragraphs). Module spec: GPU
scene, Data formats (the compact layout). `euc_renderer/src/scene.rs` (slots, `full`, the
upload, `rebase`, group 1), `src/static_instance.rs` (the record, `cell_entry`,
`STATIC_EXPAND_WGSL`, whose decode moves into the accessors), `src/shaders.rs` (`SCENE_WGSL`),
`tests/static_instances.rs`, `tests/scene_accessors.rs`. Geometry's `culling.rs`
(`VIS_CULL_STORAGE_BUFFERS`, which counts the scene group's buffers).

**Change.** `euc_renderer`: `src/scene.rs`, `src/static_instance.rs`, `src/shaders.rs`,
`src/lib.rs`, `tests/static_instances.rs`, `tests/scene_accessors.rs`. `euc_geometry`:
`src/culling.rs` (the storage buffer count and its test). `euc_materials`: `src/compile.rs`
(the pinned module hash). No feature crate's shader changes.

**API.**

```rust
pub const SCENE_STORAGE_BUFFERS: u32 = 7;   // group 1's storage buffers
pub const FULL_INSTANCE_BYTES: u64 = 144;   // a full instance's data, besides its record
impl GpuScene {
    pub fn instance_buffers(&self) -> [Buffer; 3]; // records, full instances, cells
}
// Removed: STATIC_EXPAND_WGSL, GpuScene::expand_static_on_cpu (doc-hidden, tests only),
// SceneStats::expanded_slots. VIS_CULL_STORAGE_BUFFERS is 17 (was 19).
```

```wgsl
// SCENE_WGSL group 1: 0 scene_records (2 vec4<u32> a slot), 1 scene_full (9 vec4<f32> a full
// instance), 2 scene_cells (2 vec4<f32> a cell), 3 materials, 4 geometries, 5 palette,
// 6 prev_palette. The REND-32 accessors keep their signatures; instance_compact(slot) is new.
```

**Steps.**
1. Records: every slot's 32 bytes on the GPU. A compact instance's are its `StaticInstance`; a
   full instance's are its index in `full`, palette offset, flags (with `FLAG_MIRRORED`), then
   geometry and material in the words a compact record keeps them, and all ones in the 20 cell
   bits, which no cell index uses.
2. Full data: per full instance, by its index in `full`, the transform and previous transform
   rows, the bounding sphere, the tint and the emission, in one 144-byte entry. Removing a full
   instance moves the last one into its index, so that one's record and data are written again.
3. The upload writes the records of changed slots and the data of changed full instances, each
   in coalesced ranges, and the cell table when a cell or the origin changed. `rebase` marks the
   cell table and the full instances; no static instance is touched.
4. `SCENE_WGSL`: the accessors read a slot's record; a compact one is decoded with the
   expansion's arithmetic (the same step centring, smallest-three rotation and scale), its
   previous transform is its transform, its sphere the geometry's sphere through it, its info
   from the record with no skin, its tint one and its emission zero. A full one reads its entry.
5. Remove `STATIC_EXPAND_WGSL`, its pipeline, list and dispatch, and the CPU expansion. A device
   with compute is no longer needed for compact instances; the scene needs seven storage
   buffers a stage, not nine.

**Tests.** `tests/static_instances.rs`, through `read_instances`: every REND-10 test as before
(positions 100 km out against `f64`, the origin move, a moved-back origin restoring the same
bits, changes a record cannot hold, sixty random steps with the setting on and off, the frame
of an origin move byte-equal to a renderer's that never moved, the compact and full layouts
drawing the same picture); `a_static_instance_uploads_32_bytes` (now 32 a compact instance and
176 a full one); `a_static_instance_holds_32_bytes_on_the_gpu` (buffer sizes after 32,000
static and 100 full instances). `tests/scene_accessors.rs`: the accessors against the CPU (full
values bit for bit, compact ones within an `f32` step) and the source check over the new
binding names. `euc_geometry`'s storage buffer count test (14 without records, 17 with).

**Settings.** None. `r.scene.compact_static` keeps its meaning.

**Done when.** `cargo test -p euc_renderer -p euc_geometry -p euc_materials -p euc_world_render`
and `cargo run -p xtask -- ci`.

**Review.** No shader outside `SCENE_WGSL` changes. A compact slot holds no bytes but its
record; nothing expands. An origin move writes no static instance. Every material module's
hash changes again: cooked PSO payloads must be cooked again.

**Built (review).** As above. Provisional on: REND-32 (review). Measured on lavapipe:
- **Bytes per instance on the GPU.** A static instance 32 (192 before: its record and 160
  expanded bytes); a full instance 176 (160 before: it gains a record that holds its index).
  32,000 static and 100 full instances hold 1.09 MB with power-of-two headroom and the cell
  table, 32.8 bytes a static instance (6.3 MB at the same capacity before).
- **Bytes uploaded.** 32 a new or changed static instance (36 before, with its slot number for
  the expansion); 176 a full one; an origin move one 32-byte cell entry per cell plus the full
  instances, and no dispatch.
- **Pictures.** The frames of 80 compact instances 100 km out (deferred and visbuffer
  pipelines, two frames each) are byte-identical to REND-32's expanded path; the REND-10
  picture tests pass unchanged (1 pixel of 4,182 differs between the compact and full layouts,
  3 change across an origin move, and the frames of and after the move equal a renderer's that
  never moved).
- **Precision.** As REND-10: 27.8 µm worst against `f64` 100 km out, 34 µm across a 1.1 km
  origin move.

Choices made here:
- **The record is the slot-to-full table.** The outline asked for the full columns indexed
  through a slot-to-full-instance table. A full slot's record holds that index, so no buffer
  is added, and geometry and material sit in the same words for both kinds, so
  `instance_geometry` and `instance_material` read one word without a branch.
- **A full instance's data in one entry, not four columns.** Transforms, sphere and overrides
  of a full instance are written together and read through one index, so they share one
  binding: group 1 drops from nine storage buffers to seven, which lets a device with wgpu's
  default eight bind the scene, and brings the visibility-buffer cull from 19 to 17 (still one
  past D3D12 binding tiers 1 and 2's 16, so those cull without records as before).
- **Decoded per use, not cached per frame.** Every read of a compact instance's transform
  decodes it (about 40 ALU operations and three loads more than a full instance's three). A
  per-frame cache of decoded transforms would bring back the memory this WP removes; the cost
  is measured on real hardware first (Person check).
- **Branches, not selects.** An accessor branches on the record kind and loads only that
  kind's data. Within a draw every vertex is the same instance, so the branch is uniform there.
  The loads are storage loads, not the uniform loads under an empty mask GEOM-27 found lavapipe
  mishandles; every renderer, geometry and materials test passes on lavapipe.
- **The expansion's arithmetic, moved.** The decode is the expansion shader's, operation for
  operation, so frames are byte-identical on lavapipe; another compiler may fuse differently,
  within the same `f32` step.
- **A full instance costs 16 bytes more** (176 against 160): its record. Full instances are the
  few that move or are skinned; static instances are most of a streamed world.

Still open:
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The `eucalyptus` board was not updated: its MCP server does not connect in this container.
- Person check (delegated, Decision Maker, 2026-11-29): the run Carried to VER-23 (reviews/done-sweep/batch33-ruling.md P1); the decode cost Carried to VER-20 (reviews/done-sweep/batch33-ruling.md P2). A run on real GPU hardware, including the cost of decoding compact instances
  in vertex shaders against the expanded path (lavapipe only here; no golden added or changed).
- Person check (delegated, Decision Maker, 2026-11-29): approved, reviews/done-sweep/batch33-ruling.md P8: cooked PSO payloads are cooked again, for the release note. Every material module's hash changed again (the standard opaque module's is
  pinned again in `euc_materials`): cooked PSO payloads must be cooked again before use.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (GPU scene, static instances).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 11, with `reviews/done-sweep/retro-b33-prs.md`; the material hash change approved (P8); carries: the real-GPU run to VER-23 (P1), the decode cost to VER-20 (P2); record `reviews/done-sweep/REND-34.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### REND-33 Static instances: the precision row and `bench_rebase`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REND-10, REND-34 | done |

**Scope.** Split from REND-31. The module spec's precision row as written: a 1 mm checker 100 km
from the world origin against the same checker at the origin (FLIP ≤ 0.005), and no jitter over
0.1 px across 600 frames of camera motion with origin moves. `bench_rebase` built as a `bench_*`
test and logged; its budget is checked on real hardware (VER-20).

**Re-scoped (after REND-34).** The outline's `bench_rebase` (16M compact instances, the rebase's
GPU time) measured a pass that no longer exists. Since REND-34, an origin move:
- writes one 32-byte entry per static cell, and the full instances again;
- does nothing per compact instance, on the CPU or the GPU;
- costs the GPU only the copy of those bytes.

So the benchmark measures what a move does cost: CPU time and upload bytes for N cells and M full
instances. The budget row's "How measured" is restated to match. The precision row is stated with REND-10's and
REND-34's numbers (27.8 µm worst against `f64` 100 km out) and measured as written.

**Goal.** The precision row is measured, gated and stated: the checker against the origin
render, jitter over 600 frames with origin moves, and the positional error. An origin move's cost
is a benchmark the perf gate reads.

**Read first.**
- The Built paragraphs of REND-10 and REND-34 above.
- Module spec: Precision (D11), RENDER-D5, Testing (the precision row) and Performance budgets.
- In `euc_renderer`: `tests/static_instances.rs`, `src/scene.rs` (`rebase`, `upload`), and `src/view.rs` (`ViewUniforms`).
- `euc_world`'s `origin.rs`: `OriginConfig`'s defaults, a 1 km snap and a 2 km rebase distance.
- `euc_verify_harness::bench`.

**Change.**
- `euc_renderer`:
  - new `tests/precision.rs` and `tests/bench_rebase.rs`;
  - `src/scene.rs`: a move rewrites the full instances' data, not their records, which do not depend on the origin;
  - `tests/static_instances.rs`: the bytes of a move;
  - `Cargo.toml`: `euc_verify_harness` as a dev-dependency (not checked by `layers.ron`).
- Docs: the module spec's Testing and budget rows, its Implementation status, and `progress.md`.

**API.** None public. `GpuScene::rebase` keeps its signature; the next upload after it writes
`STATIC_CELL_STRIDE` a cell plus `FULL_INSTANCE_BYTES` a full instance (was
`FULL_INSTANCE_BYTES + STATIC_INSTANCE_BYTES`).

**Steps.**
1. Checker. 16 by 16 compact cubes of 1 mm in two materials, seen from 17 mm at 128 pixels
   (about 7 pixels a millimetre).
   - The reference is the checker at the world origin, with the origin on it.
   - The test is the same checker 100 km out, with the origin where a rule puts it.
   - Compare them with `euc_verify::flip`.
2. Jitter. A camera flies 6 km in 600 frames past posts beside its path, 100 km out. The origin is
   moved by the default policy's rule.
   - Each frame, project every post on screen twice: from the GPU's instance data (read back after
     every move) with the frame's `f32` `ViewUniforms`, as the vertex shader does, and in `f64`.
   - The error is the difference. The jitter is its change from one frame to the next.
3. `bench_rebase`: moves back and forth between two grid points over 4,096 cells, 262,144 compact
   and 16,384 full instances.
   - Time `rebase` and the upload.
   - Record the bytes as `bench_rebase_bytes`.
   - `bench_rebase_cells` measures the cells alone.

**Tests.**
- `a_millimetre_checker_100_km_out_draws_what_it_draws_at_the_origin`: FLIP mean ≤ 0.005 with the
  origin at the camera.
- `the_checker_against_the_camera_distance_from_the_origin`: the FLIP curve from 16 m to 2 km and
  at the policy's grid point, each under a measured limit.
- `nothing_jitters_over_600_frames_with_origin_moves`: at least two moves; jitter ≤ 0.1 px at
  2560×1440.
- `an_origin_move_costs_per_cell_and_moves_nothing`: six cell entries and forty full instances'
  data.
- `bench_rebase` and `bench_rebase_cells`: ignored; run with `--release -- --ignored`.

**Settings.** None.

**Done when.** `cargo test -p euc_renderer` and `cargo run -p xtask -- ci`.

**Review.** The benchmark measures CPU and bytes, not GPU time, and the row says so. The FLIP part
of the row holds as written only with the origin near the camera: read the curve.

**Built.** As above. Provisional on: REND-34 (done). Measured on lavapipe and the
2.1 GHz container:
- **Checker.** FLIP mean 0.0046 (p99 0.13) with the origin at the camera. Against the camera's
  distance from the origin:

  | Distance | FLIP mean |
  |---|---|
  | 16 m | 0.0041 |
  | 64 m | 0.0069 |
  | 256 m | 0.018 |
  | 1 km | 0.024 |
  | 2 km | 0.061 |
  | The policy's grid point, 387 m away | 0.037 |

  At 2 km the `f32` step is 0.12 mm, an eighth of a tile at 7 pixels a millimetre.
- **Jitter.** Three origin moves in 600 frames. 191,400 post samples on screen at 2560×1440. The
  worst error against `f64` is 0.015 px. The worst jitter is 0.014 px (the row: 0.1).
- **Position.** As REND-10 and REND-34: 27.8 µm worst against `f64` 100 km out, and 34 µm across
  a 1.1 km move.
- **`bench_rebase`.** 4,096 cells, 262,144 compact and 16,384 full instances:
  - 2.49 MB a move (3.01 MB before this WP stopped rewriting full records), none of it per
    compact instance;
  - median 4.4 ms (5.1 ms before);
  - about 265 ns a full instance: two matrices from `f64` poses and 144 bytes.

  `bench_rebase_cells`: 128 KB in 21 µs.

Choices made:
- **The row's FLIP part is measured with the origin at the camera**, where the renderer's own rule
  moves it. That is the best an origin-relative `f32` scene can do. The curve is pinned, not
  hidden.
- **Jitter is measured on projections, not pixels.** A 0.1 px bound cannot be read from rasterised
  edges. Projecting the GPU's own instance data with the frame's own `f32` uniforms covers
  everything up to the rasteriser.
- **A move leaves full instances' records alone.** They hold an index, flags, geometry and
  material, none of which depends on the origin. Their data is written in one range.
- **The budget row's "How measured" is restated** for CPU time over cells and full instances.
  Its metric name and numbers (≤ 1.5 ms, 3 ms hard) are kept, so the protected baseline in
  `verify/baselines/reference/euc_renderer.json` is unchanged.

Still open:
- (Delegated, Decision Maker, 2026-12-08: decided, the row restated for the origin at the camera with the policy's 2 km figure beside it; the rebase distance and frames unchanged, batch41-ruling-b R3.) **Person check (the row).** With world partition's default policy (moves at 2 km), a 1 mm
  checker seen at 7 pixels a millimetre has a FLIP mean up to 0.061, not 0.005. Either restate
  the row for the policy's distance, lower the client's rebase distance, or make cell entries
  and the camera relative to each view (128 KB a view a frame for 4,096 cells; full instances
  would follow). The jitter part holds as written.
- (Delegated, Decision Maker, 2026-12-08: carried to VER-20, batch41-ruling-b R3.) **Person check (the budget).** The restated `bench_rebase` row on reference hardware (VER-20).
  The container's 4.4 ms is over the 3 ms hard limit, almost all of it for the 16,384 full
  instances. Writing full instances relative to their cells as well would make a move
  per-cell only.
- (Delegated, Decision Maker, 2026-12-08: met, batch41-ruling-b R3.) Person check: `layers.ron` is unchanged; `euc_verify_harness` is a new dev-dependency of
  `euc_renderer` (dev-dependencies are not checked).
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` board was not updated: its MCP server does not connect in this container.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (Testing, Performance budgets).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-b.md` R3, #659 (`69801dfe`) read on main; the row decided; `bench_rebase` carried to VER-20 and the precision tests on a real GPU to VER-23; record `reviews/done-sweep/REND-33.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### REND-35 Vertex colours on static meshes and a baked ambient occlusion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | done |

**Goal.** Filed from a game's engine request. Static meshes had no vertex colour, so a game could
not tint vertices or bake contact shading into a mesh without a texture per mesh. Add an RGBA
vertex colour to static meshes, multiplied into the material's base colour, with its alpha as
ambient occlusion, and a CPU ambient-occlusion baker that fills it.

**Tests.** `euc_renderer` `static_vertices_carry_colours_and_default_to_white` (the 60-byte
layout, white when none is given, the wrong count, non-finite values and colours on a skinned
mesh refused) and the `bake` unit tests (`an_l_shapes_inner_corner_bakes_darker_than_its_open_edge`,
`a_ground_occluder_darkens_a_boxs_lower_edges`, `bakes_are_deterministic_and_seeded`,
`five_thousand_triangles_bake_in_a_reasonable_time`);
`euc_client` `tests/look.rs` `baked_vertex_occlusion_darkens_contact_edges_and_colours_tint`
(baked AO darkens a box's bottom rim against the ground; a red vertex colour tints its top).

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (Implementation status).

**Built.** `MeshData::colors: Vec<[f32; 4]>` (empty is white), stored as `unorm8x4` at
`STATIC_COLOR_OFFSET` (56) of a 60-byte static vertex (`STATIC_STRIDE`); skinned meshes take
none. The deferred material shaders read it at location 5 (`MatVsOut` location 8) and the
visibility buffer from fetch word 14 (`VIS_STATIC_WORDS` 15): `rgb` multiplies the base colour
and `a` the material occlusion, which darkens ambient light only, as the G-buffer's occlusion
does; the forward (translucent) path multiplies by the colour. `euc_renderer::bake`:
`ambient_occlusion(&MeshData, &AoBakeOptions) -> Vec<f32>` casts cosine-weighted rays from each
vertex against the mesh and optional occluding triangles through a BVH (`rays` 64, `max_distance`
1 m, `bias`, `seed`, `strength`; `with_ground(y, half)` adds a ground quad), and
`MeshData::set_occlusion` writes it into the colours' alpha. The bake validates the mesh (a
`Result`), uses its own `sin` and `cos` from basic arithmetic so it is the same bits on every
platform, and reuses one traversal stack per job. `ambient_occlusion` runs on the caller's
thread; `ambient_occlusion_on(&JobSystem, ..)` splits the vertices into jobs of 64 on the
kernel's pool (no threads of its own, README §8.2), and since each vertex depends only on its
index and seed the result has the same bits (the timing test checks it). Measured in release in
a 4-vCPU cloud container: 5,000 triangles (2,601 vertices, 64 rays) in about 85 ms on one
thread and about 25 ms on 4 workers; the request's 10 ms is not met. A change from the request: the bake
is a library call for tools and games to run at build or load time, not a cook step, since the
engine has no mesh cook option for it yet.

Still open:
- The bake's 10 ms for 5,000 triangles (measured about 25 ms on 4 workers): a faster traversal or
  fewer rays near open ground, if a game bakes at load time.
- Every surface material multiplies by the vertex colour, so a graph that also wires the vertex
  colour into its base colour gets it twice.
- Vertex colours on skinned meshes.
- A cook-time option for the bake in the asset pipeline.
- (Delegated, Decision Maker, 2026-12-08: carried to VER-23, batch41-ruling-b R4.) Person check: a run on real GPU hardware.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-b.md` R4, #720 (`f2587eff`) with its merge-time review `reviews/look-pr720-review.md`, whose should-fixes S1 to S3 are on main; the real-GPU run carried to VER-23; record `reviews/done-sweep/REND-35.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). It has no dependencies.

### REND-36 TrueType text on the pixel canvas

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | done |

**Goal.** Filed from a game's engine request. The canvas drew text only in the 8x8 bitmap font,
so a game's titles, dialogue and HUD could not use its own typeface. Draw TrueType and OpenType
text on the canvas at any size, with an outline, a shadow and a box behind it, in the same
frame and batches as the canvas's sprites.

**Tests.** `euc_renderer` `canvas::ttf` unit tests `text_is_shaped_packed_and_measured`,
`outlines_and_shadows_scale_with_the_size_and_boxes_cover_the_text`,
`huge_glyphs_are_refused_before_their_mask_is_made`,
`sizes_round_to_whole_pixels_and_reach_is_capped`,
`the_atlas_stops_at_its_page_cap_and_still_draws`,
`an_oversize_mask_never_churns_the_atlas`,
`a_mask_too_big_for_an_empty_page_is_refused_without_churn`,
`the_empty_page_check_agrees_with_placing_on_a_cleared_page` and
`text_bigger_than_every_page_leaves_out_what_it_cannot_keep`, and `tests/canvas.rs`
`truetype_text_draws_with_an_outline` (golden `tests/goldens/canvas_ttf_text.png`: "Hello" at 24
and 48 px in `content/fonts/Ubuntu-Light.ttf`, outlined, over the clear colour).

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (Pixel canvas, Implementation
status).

**Built.** `Canvas2d::add_font(bytes) -> Result<CanvasFont, String>` loads a TTF or
OTF through `swash` (MIT OR Apache-2.0). `CanvasFont` is cheap to clone and shareable;
`metrics(size)` gives ascent, descent and line height, `measure(text, size)` the drawn size, and
`CanvasFrame::text(&font, text, top_left, size_px, &TextStyle)` draws it with the bitmap font's
`TextStyle`: its tint, its effect (outline or shadow) and its background box; `\n` starts a
line. Glyphs are shaped, rasterised once per font, glyph and size
(sizes clamp to 4..256 px and round to whole pixels, so animated sizes reuse glyphs) into
1024x1024 atlas pages with a shelf packer, and drawn as white-with-coverage quads tinted per
vertex, so text batches with sprites; the outline and shadow reach `round(size / 16)` px, from 1
to 4 (an outline is at most 68 copies of each glyph). A glyph's outline bounds are checked
against the page before its mask is allocated, so a malformed font's huge glyph is skipped. A
font keeps at most `MAX_FONT_PAGES` (8) pages; when they are full it forgets every glyph and
packs again from the first page (text laid out across the clear is laid out again; text
that needs more than every page leaves out the glyphs packed before the last clear rather than
drawing other glyphs' texels, and a mask no empty page could hold never clears them). A page that
could not be made is not remembered against the glyph, so a later draw retries it. Changes from the request: wrapping to a
width and right-to-left text are the game's, and the 8x8 bitmap font is unchanged.

Still open:
- Eviction is all at once: text drawn earlier in the frame that clears the pages can show the
  wrong glyphs for that frame. A least-recently-used page would avoid it.
- Each dirty page uploads all of its 4 MiB; a dirty rectangle would upload less.
- `euc_renderer` links `swash` even for clients that draw no TrueType text; a feature could
  leave it out of 2D-only and wasm builds.
- Wrapping to a width, and bidirectional text.
- (Delegated, Decision Maker, 2026-12-08: carried to VER-23, batch41-ruling-b R5.) Person check: the golden's look on a real GPU.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-b.md` R5, #721 (`17a58533`) and #724 (`59c7023b`) with their reviews `reviews/look-pr721-review.md` (clear at :234) and `reviews/look-pr724-review.md`; the golden's look carried to VER-23; record `reviews/done-sweep/REND-36.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). It has no dependencies.

### REND-37 Meshes with several materials

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** Filed from a game's engine request. A mesh drew with one material, so a model with a
painted body and glass windows had to be split by hand. Let one mesh carry its material ranges
and spawn with a material per range.

**Tests.** `euc_renderer` `mesh::tests::submeshes_split_into_parts_with_their_own_vertices`
(ranges validated: non-empty, whole triangles, in range; each part keeps only its own
vertices) and the `euc_client` `tests/scene_spawn.rs` tests (KERN-30), which draw one mesh's
two parts in two colours.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (GPU scene, Implementation status).

**Built (review).** `MeshData::submeshes: Vec<Range<u32>>` (index ranges; empty is one part),
`MeshData::parts()` and `split_parts()`, `MeshPool::upload_parts(device, &mesh) -> Vec<GeometryId>`
(one geometry per part, its vertices compacted), and
`GpuScene::spawn_parts(InstanceDesc, &[(GeometryId, MaterialId)]) -> Vec<InstanceId>`, which
spawns one instance per part at the same pose and despawns what it spawned on an error.
`GpuScene::pose(id)` reads an instance's pose. A change from the request: `InstanceDesc` keeps one
geometry and one material (it stays `Copy` and every existing caller is unchanged), so a model is
one instance per part rather than one instance with a material list; each part culls and sorts
on its own.

Still open:
- Parts share vertices only by copy: a vertex on a material seam is uploaded once per part.
- `validate` does not refuse overlapping ranges (drawn twice) or indices no range covers
  (dropped by `upload_parts`).
- Parts are one-LOD geometries: multi-material models have no LOD chain yet.
- One shared model transform for a model's parts is REND-38.
- One instance per part costs a GPU-scene slot each; a model with many materials uses many.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, reviewed in `reviews/look-pr721-review.md` (recheck clear); record `reviews/done-sweep/REND-37.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### REND-38 One model transform shared by a multi-material model's parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-37 | done |

**Goal.** Filed from PR #721's review. A multi-material model (REND-37) is one GPU-scene
instance per part, so each part is its own slot, culling test and transform upload, and moving
a model is one `set_transform` per part. That gives back much of the prop-budget gain the
game's request asked multi-material meshes for. Let parts reference one shared model transform
(a parent slot), so a model moves with one call and uploads one transform, without changing
`InstanceDesc` (it stays `Copy` with one geometry and one material).

**Tests.** A model of three parts moves with one call and uploads one transform a frame; its
parts cull as one; a bench of many three-part props against the same props as one part each.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (GPU scene).

**Read first.** REND-37 (`spawn_parts`, `GpuScene::pose`); the GPU scene's slots, transform
upload and culling; KERN-30's `SceneInstance::set_transform`, which would use it.

**Built (review).** A full-layout entry (`scene_full`: transform, previous transform, bounding
sphere, tint, emission; and the joint palette) can now be drawn from by several slots. A slot's
`SlotKind::Full` holds a `Part` (the entry's index, and the part's own geometry, material and
flags), and an entry lists the slots drawn from it. `GpuScene::spawn_parts` spawns the first
part and adds the rest with the new `GpuScene::spawn_part(model, geometry, material, flags)`,
which any instance can take (a compact static one moves to the full layout, and the part joins
its static cell, so `remove_static_cell` takes it too). `GpuScene::model_parts(id)` lists a
model's parts. `set_transform`, `teleport`, `set_skin` and `set_overrides` on any part act on the
shared entry: a move writes the entry and one record (every part's record only when a mirroring
scale flips `FLAG_MIRRORED`), a teleport is no motion for every part and copies the shared
palette, and `end_frame` catches the model up once. The entry's sphere is the union of its parts'
geometry spheres (`sphere_union`; a one-part entry keeps its geometry's sphere bit for bit), so
the parts cull, pick LODs and cull shadows as one. Parts despawn one by one; the entry goes with
its last part, and a move made through a part despawned in the same frame is still caught up.
`SceneStats::uploaded_transforms` counts entries written. In `euc_client`, `SceneInstance`'s
`set_transform` makes one call per node, and `SceneInstance::teleport` is new.

Tests: `euc_renderer` `scene::tests::a_models_parts_move_with_one_call_and_upload_one_transform`
(one entry for three parts; a move through any part writes one entry and one record; on the GPU
every part reads one transform, previous transform and sphere covering all three, each with its
own geometry and material; an ordinary instance's sphere is unchanged),
`a_teleport_or_a_snap_moves_every_part_with_no_motion` (a teleport after a move: previous equals
current for every part on the CPU and the GPU, one shared palette; the next move's previous is
the snap's place), `a_mirroring_move_flags_every_part`,
`parts_despawn_one_by_one_and_the_model_goes_with_the_last` (bounds shrink, a move made through a
despawned part is caught up, GPU and CPU agree after slots and entries move),
`a_part_of_a_static_instance_joins_its_cell`, `spheres_union_to_the_smallest_around_both`;
`tests/bench_model_parts.rs` `shared_parts_upload_one_transform_a_prop` and the ignored
`bench_model_parts_{shared,separate,single}`; `euc_client` `tests/scene_spawn.rs`
`overrides_replace_a_material_by_name_and_the_scene_moves_as_one` (now also: a node's parts are
one model, and `SceneInstance::teleport` moves them with no motion).

Measured (`bench_model_parts`, release, 4-vCPU cloud container, lavapipe): moving 4,096 three-part
props every frame costs 0.70 ms of CPU and 983 KB a frame shared, against 4.6 ms and 2.16 MB as
three separate instances each and 0.58 ms and 721 KB as one part each. The shared row writes 32
bytes for each part between moved records because the upload coalesces records closer than 8
slots.

Provisional on: REND-37 (review) and REND-34 (done), whose record and full-layout split this
uses.

Choices:
- **Share the entry, not a parent slot.** A part's record already named its full-layout entry by
  index, so pointing several records at one entry needs no shader, binding, pipeline or material
  change: no PSO or material hash changed, the visibility-buffer cull binds the storage buffers
  it did, and `bench_frame_steady_state` is unaffected (no new per-frame work or allocation on an
  unchanged scene). A parent-transform slot would have added a level of indirection to every
  instance read.
- **`InstanceDesc` unchanged**; parts are still `InstanceId`s, so per-part material, geometry,
  flags (such as `FLAG_HIDDEN`) and despawn keep working, and the model is any of its parts.
- **Overrides and the palette are shared** with the transform, since they live in the same entry:
  a tint or hit flash applies to the whole model, and a skinned model's parts share one skeleton.
- **Each part keeps its slot and record.** Each draws with its own material, so each needs a
  visible-list entry; the cull tests each slot against the shared sphere, so all parts get one
  answer, but the per-slot GPU work is the same as before.
- **`spawn_parts` changed behaviour** rather than adding a second call: every caller (the client's
  scene spawn) wanted the parts to move together, and moving each part one by one still works.

Still open:
- Characters' parts (CHAR-19's `set_part_materials`) still spawn as separate instances that
  `Characters::set_transform` and `teleport` move one by one; they could use `spawn_part`, but the
  shared palette and overrides need checking against the character features (CHAR-20, now on
  main, gives parts their own coverage and keeps them separate).
- A part cannot have its own tint or emission: overrides are per model.
- One slot and one 32-byte record per part remain; a model with many materials still uses many
  slots.
- Person check (delegated, Decision Maker, 2026-12-02): the real-GPU run: Carried to VER-23 (reviews/done-sweep/batch34-ruling.md P1); per-model overrides decided as the default, reviews/done-sweep/batch34-ruling.md P8. The change on real GPU hardware, and whether per-model overrides are the wanted
  default.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 8, with `reviews/done-sweep/retro-b34-prs.md` §6; per-model overrides decided (P8); carry: the real-GPU run to VER-23 (P1); record `reviews/done-sweep/REND-38.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### REND-46 A view no longer drawn frees its per-view state

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | ENV-29 | done |

**Goal.** Filed by the #896 review (`reviews/p4m-b19-pr896-review.md`, ENV-29). ENV-29's lavapipe test (`fog_off_and_an_undrawn_view_free_their_fog`, `euc_env_render` tests/fog.rs) draws two views and then one. The second view's fog is freed, but 5 textures and 2 buffers of the renderer's and the other features' own per-view state stay live for the rest of the run. That state is keyed by the view id: its view uniform, targets and histories. A game that makes a view per split-screen player, capture or portal, and stops drawing it, keeps those resources forever. Find each holder, and free its entry for a view id absent from the frame's views, as ENV-29 does for the fog. Consider a grace of a few frames for a view drawn round-robin, so its history survives.

**Tests.** Draw two views, then one, several times on lavapipe. The device's live textures and buffers return to the one-view counts. With a grace, a view drawn every other frame keeps its history.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (views), ENV-29.

**Built.** The renderer records the frame each view was last drawn in (the caller's and those features add). A view no frame has drawn for `VIEW_KEEP_FRAMES` frames is gone: at the start of the next frame, before any `prepare`, the renderer destroys its view uniform, forgets its previous camera and output, drops its graph history pairs (`ResourcePool::forget_view`), and calls the new `RenderFeature::forget_view(device, view)` on every feature, enabled or not; the default does nothing. Ids are freed in sorted order.
- **Grace.** `VIEW_KEEP_FRAMES` = 8, a named constant beside the trait, equal to the graph pool's `POOL_KEEP_FRAMES` (now `pub`), so a gone view's own state goes in the same frame as its pooled transients and histories would have, and a view drawn at least once every 8 frames (every other frame, a cube's six faces one a frame, alternating split-screen views) keeps everything. Not a setting: no game has asked to tune it, and a value below the pool's would free state while its transients stayed.
- **Holders found and freed.** The renderer: `view_buffers`, `previous_cameras`, `outputs`, and the pool's history pairs. `VisBufferFeature`: cluster records and classification parameters. `euc_env_render`: the sky uniform (`env.view<id>`), atmosphere view tables (2 textures), cloud targets (2 textures, 1 buffer), any fog left, and the shared `outputs`, `fog_outputs`, `cloud_outputs` entries. `euc_post`: each view's exposure, flags, params and grade buffers, grading and authored LUTs, material blocks, stage captures and their copies, `view_stack`; `Upscaler::forget_view` (new, default no-op), which FSR answers with its params buffer. A camera's own overrides stay: the game set them. `euc_vfx`: gather and sort buffers and their bind groups, queued draws, smoke and media buffers. `euc_geometry`: culling's cull and batcher params, stats, frozen lists, `VisReader` record space and the meshlet path's buffers; impostors' GPU cull params and stats. `euc_lighting`: its stage captures and the volume grid entry (its view buffers and shadow maps already went two frames after a view's last build).
- **Measured** (lavapipe). In ENV-29's rig (renderer, environment with fog), one view settles at 19 textures and 31 buffers, two views at 26 and 37. Before this change one view after two settled at 19 and 33 for the rest of the run: the 5 textures were pool transients the pool frees after 8 frames anyway, the lasting part was `renderer.view7` and `env.view7`. Now it returns to 19 and 31. Without each feature's `forget_view`, a gone view keeps: post 6 textures and 5 buffers (FSR's alone, 1 buffer); culling with meshlets 7 buffers; VFX 4 buffers.
- **Tests.** `tests/gone_views.rs` (euc_renderer): `a_view_no_longer_drawn_frees_its_state_after_the_grace` draws two views then one, three times, on the deferred and visbuffer pipelines with a test feature that keeps a history pair per view: through the grace the view keeps its previous camera, the frame past it calls `forget_view` once and frees its buffers, and the next frame (the pool keeps exported outputs a frame longer) the device is back to its one-view counts. `a_view_drawn_round_robin_keeps_its_state_and_history` draws the second view every 2nd and every 8th frame: never forgotten, the same history pair, the device makes no texture or buffer after the first two rounds. Per feature: `an_undrawn_view_frees_the_renderers_and_the_environments_state` (`euc_env_render` tests/fog.rs), `an_undrawn_view_frees_posts_state` (`euc_post` tests/gpu.rs, FSR on), `an_undrawn_view_frees_the_culls_state` (`euc_geometry` tests/meshlets.rs), `an_undrawn_view_frees_its_particle_buffers` (`euc_vfx` tests/particles.rs). Mutation-checked: without the renderer's sweep, with no grace, and with the environment's, post's, FSR's, culling's or VFX's `forget_view` emptied, its test fails. ENV-29's `fog_off_and_an_undrawn_view_free_their_fog` is unchanged and passes.
- **Checks.** `cargo fmt --all`; `cargo clippy -p euc_renderer -p euc_env_render -p euc_post -p euc_geometry -p euc_vfx -p euc_lighting --all-targets -- -D warnings`: clean; `cargo test` of those six crates: all pass; `cargo run -p xtask -- check-plan`. Log: `ci-logs/p4m/batch5-rend46-tests.log`. The full `xtask ci` was not run here.
- Provisional on: ENV-29 (done). `plan --ready --allow-review` lists no person check open on ENV-29; the VOX-08d and VOX-08e checks it prints belong to REPL-41, not to this WP.

**Still open:**
- Person check, approved (Decision Maker, delegated, `reviews/p4m-pr929-review.md`): `RenderFeature::forget_view` and `Upscaler::forget_view` are new public trait methods with defaults; `graph::POOL_KEEP_FRAMES` is now public and `VIEW_KEEP_FRAMES` is exported. No feature outside this repository breaks, but a game's feature that keys GPU state by view should answer `forget_view` (its `docs/engine-improvements.md`).
- Ruled not blocking (`reviews/p4m-pr929-review.md` check 2), filed as REND-50: ENV-29 still frees an absent view's fog in the same frame, so a view drawn round-robin rebuilds its fog volumes and loses fog history; moving the fog onto this grace would change ENV-29's test, so it is left for a ruling. Lighting's view state, translucency's lists and VFX's smoke and media buffers keep their own two-frame grace, so a view drawn less often than every other frame still rebuilds those.
- Ruled out of scope (`reviews/p4m-pr929-review.md` check 3; a WP only when a game needs it): a pair two frames old is still not `previous_valid` in the graph, so a view drawn every other frame keeps its history textures and previous camera but its temporal effects restart each time; whether that should change is outside this WP.
- The impostor and lighting `forget_view` paths have no test of their own: filed as REND-51 (`reviews/p4m-pr929-review.md` F2). The environment, post, VFX, geometry and lighting module specs' Implementation status each name what their `forget_view` frees (C1).
- Not a person check: the agent board was not updated; the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-a.md` A5: MARK; record `reviews/done-sweep/REND-46.md`, built in #929 (`626f2247`), merged tree = #929's head (`ci-logs/p4m/batch5-de9de059-ci.log`; `reviews/p4m-pr929-review.md`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### REND-47 3D pipelines settle on a page

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | RHI-35 | done |

Marked done: `reviews/done-sweep/p4w-batch-a-ruling.md` (delegated, Decision Maker, 2026-12-02). Merged as c978a574 (#908).

**Goal.** Filed by the RHI-35 audit (`plans/p4w-rhi35-audit.md`, its addendum; ruling `reviews/p4w-rhi35-plan-ruling.md`
Q6 to Q9). On a WebGPU page every pipeline is `Pending` until a later poll (RHI-34), but the 3D
path makes its pipelines through `deferred::ready_pipeline` and its copies, which treat anything
but `Ready` as an error: 92 call sites outside tests in 13 crates, so `Renderer::new` fails at its
first pipeline there. A native run, and so the WebGPU profile, cannot see it.
- The renderer's fixed pipelines (those `Renderer::new` and each feature's `add` make) may be
  `Pending`; creation fails only on `Failed`. `Renderer::ready()` says whether all have settled,
  and the client neither draws nor presents a 3D frame until it is ready (a page keeps its loading
  line). Natively they settle at once and nothing changes.
- After that, a feature whose pipelines are still `Pending` (added in play, hot-reloaded, or on a
  recovered device) is left out of that frame's graph whole, never pass by pass, and the frame
  report counts it (`pending_features`, beside the PSO `fallback_draws`). Material pipelines keep
  their per-domain fallbacks.
- `Failed` stays an error wherever it is today. `ready_pipeline` and its copies become one helper
  that returns the handle on `Ready` or `Pending`; readiness is collected per feature.
- First change (K1, `reviews/p4w-pr901-review.md`): `Device::simulate_page`, and
  `PageWaits::pretend_page` under it, become `#[cfg(any(test, feature = "test-support"))]`, with
  `test-support` a non-default euc_rhi feature. Crates enable it only under `[dev-dependencies]`
  (euc_lighting now, euc_renderer here), and `xtask check-server` or the layers check fails if a
  `[dependencies]` entry enables `euc_rhi/test-support`. Until then nothing outside tests calls
  `simulate_page`. **Done:** euc_rhi's `test-support` feature gates both; euc_rhi's own integration tests
  and euc_lighting turn it on under `[dev-dependencies]`, and the layers check in `xtask
  check-deps` refuses a test-only feature of an engine crate turned on by a normal or build
  dependency, or by a feature that is not itself test-only
  (`a_test_only_feature_outside_dev_dependencies_is_refused`), and by a crate's own test-only
  feature named bare from a feature that is not (`default = ["test-support"]`; the #908 review's
  C2), but for `euc_renderer`'s `tools = ["test-scene"]`, allowed with its reason.
- **Built (review):** as the module spec's REND-47 paragraph says. `deferred::create_pipeline`
  replaces `ready_pipeline` and the copies in `euc_renderer_vt` and `euc_iso`; `Renderer::ready`,
  features held whole with `FrameReport::pending_features`, the client's ready gate and the
  page's loading line, `IsoGpu::ready`, `PipelineCache::released`. Tests: `tests/page_pipelines.rs`
  (three), the released asserts in `released_pipelines_wait_for_their_last_submit`.
- **#908 review (F2 to F5):** `RenderFeature::pipelines` (the materials feature's pinned
  fallbacks), `Renderer::pending_features` and the client's one report after about 10 s,
  `Renderer::settled` and the client's off-screen frames until a frame holds nothing, the
  deferred and lighting features' shading-model pipelines made in `prepare`, `build` recorded
  too, and the recording's drop guard with its once-per-label line on a page. Test:
  `euc_client`'s `tests/page_ready.rs`.
- **#908 second review (G1 to G4):** `Renderer::settled` is one-way; the deferred and lighting
  shading-model rebuilds keep the old pipelines until the replacements are `Ready`
  (`deferred::replacing`, `adopt`, `replacement_status`), which amends the first review's
  answer to Q6, and `Renderer::settled` waits for them (`RenderFeature::rebuilding`); a pipeline that fails during warm-up is said once and named on the loading
  line; and a materials stage fallback that fails at a page's poll refuses its stage as a native
  add does (the materials spec). The renderer asks the pipeline cache whether a recorded handle
  was released (`PipelineCache::released`) while it holds features; releases happen on the
  render thread today, and a single locked `settled(handle)` query is the fix if releases ever
  move off the render thread. Tests: the fourth case of `tests/page_pipelines.rs`, and
  `euc_materials`' `a_failed_stage_gives_back_its_pipelines_natively_and_on_a_page`.
- **#908 third review (H1, H2):** `FrameReport::rebuilding_features` names the features
  `RenderFeature::rebuilding`; the client's 10 s line names them when nothing is held, and
  `page_ready` asserts that the first warm frame held or rebuilt one. The materials runtime
  checks only the stages added while a fallback was `Pending`, until they settle
  (`MaterialCounters::unsettled_stages`, 0 natively), so a native frame does no work there.

**Tests.** On a device under `Device::simulate_page`, a `Renderer` with its pipelines `Pending`
reports `ready()` false and presents nothing; after a poll it is ready and its first frame matches
the native image; a feature added later is left out whole until it settles, and is counted.

**Spec.** [renderer.md](../../modules/rendering/renderer.md), [rhi.md](../../modules/rendering/rhi.md) (RHI-34).

### REND-48 The scene group within WebGPU's storage budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | RHI-35, REND-47 | done |

Marked done: `reviews/done-sweep/p4w-batch-a-ruling.md` (delegated, Decision Maker, 2026-12-02). Merged as c144f777 (#912); filing D1 is in VER-42.

**Goal.** Filed by the RHI-35 audit (`plans/p4w-rhi35-audit.md`; ruling `reviews/p4w-rhi35-plan-ruling.md` Q1 and Q2). WebGPU
guarantees 8 storage buffers per shader stage. The scene group's seven (`SCENE_STORAGE_BUFFERS`)
are visible to every stage, so every pass that binds it starts at 7, and 87 pipelines go over 8
(the audit's pass 4). The target is 8 for every pass a lit 3D frame needs; a variant over 8 is
allowed only as a fast path chosen from `Caps` whose ≤8 fallback gives the same image within the
module's tolerance and is what the profile run tests. There is no separate web 3D path.
- The scene group uses at most 3 storage buffers in any one stage, leaving 5 for a pass's own:
  each binding visible only to the stages that read it, and packing where needed. The budget is
  recorded in the renderer spec beside `SCENE_STORAGE_BUFFERS` and asserted in a test.
- One PR changes every place that declares or counts the scene group (materials' generator,
  geometry, characters) at once.
- The renderer's own passes over 8 are in this WP: the translucent forward passes (fragment 11),
  `vis_raster` (11), `vis_resolve` (12) and `vis_classify` (compute 11).
- It must not regress the native path: the renderer's budgets and benches in `xtask ci` hold.
- It recounts every pipeline the audit listed and records the counts, which size GEOM-28, MAT-24
  and CHAR-24. Its entries leave VER-42's allow-list.

**Tests.** The renderer's GPU tests pass under `EUC_RHI_WEB_PROFILE=1`; the budget test; VER-42's
ratchet shows the renderer's entries gone.

**Built.** Packing, no stage visibility: group 1 is `scene_data` (records from entry 1, full
instances, static cells and both palettes after a 16-byte header that says where each starts),
`materials` and `geometries`, all visible to every stage, so `SCENE_STORAGE_BUFFERS` is 3 and
`SCENE_STORAGE_BUDGET` is 3. `tests/scene_accessors.rs` asserts the budget per stage and that the
prelude declares what the layout has; the binding and its table readers stay private to the
prelude, with `scene_palette` and `scene_prev_palette` the joints' accessors. A table that
outgrows its room lays the buffer out again, written whole from the CPU's copy. One layout,
`euc_renderer::scene_layout_desc`, which the materials generator calls; geometry's
`VIS_CULL_STORAGE_BUFFERS` is the scene's count plus ten. No vertex-stage storage read was added.
Recount (REND-48, `ci-logs/p4w/rend48-recount-counts.log`): the audit's pass 4 rerun with the scene at three storage buffers, all 178 test targets of the 16 crates passing, finds 6 pipelines over 8 in a stage, from 87: `geometry.cull.vis`, `geometry.cull_late.vis` and `geometry.vis_late_begin` (compute 13), `geometry.cull` and `geometry.cull_late` (10) and `geometry.meshlet_cull` (9). VER-42 is not built yet, so there is no allow-list to shrink: its list
starts from these 6. Five standard material module hashes change (the prelude is in them), so
their PSO payloads are cooked again; the constants in `compile.rs` record the old values.

Review conditions (`reviews/p4w-pr912-review.md` C1 and C2). The packed buffer is held to the
device's limit for one storage binding (`min(max_storage_buffer_binding_size, max_buffer_size)`):
every spawn, static cell, move to the full layout and palette allocation checks the room it needs
first, and fails with `RenderError::SceneTooLarge`, naming each table's bytes and the limit, when it
would not fit, leaving the scene drawing as it was. A table that outgrows its room doubles while
that fits and then grows to exactly what it needs; a new layout creates its buffer before the old
one goes. `plan_tables_doubles_then_stops_at_what_fits_then_refuses` tests the arithmetic against a
small limit, and `a_spawn_past_the_data_limit_is_refused_and_the_scene_draws_on` the scene.
`every_table_grows_in_turn_and_the_gpu_follows_the_cpu` grows the records, full instances, cells
and palettes in turn with the others populated, checks what the GPU reads against the CPU's copy
after each, and pins a palette growth's uploaded bytes at every table whole (REND-49 takes it down).

**Spec.** [renderer.md](../../modules/rendering/renderer.md).

### REND-49 Carry the packed tables over on the GPU when the layout changes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | REND-48 | done |

**Goal.** Filed by the REND-48 review (`reviews/p4w-pr912-review.md` C2). Since REND-48 packs the
scene's per-instance tables into one buffer, any table that outgrows its room lays the whole buffer
out again and re-encodes every slot from the CPU, where before only the grown table was rewritten:
about 10 MB for a character spawned into a world of 262k compact and 16k full instances, and
hundreds of MB near `r.max_instances`.
- When the layout changes, copy each unchanged table from the old buffer to its new offset on the
  GPU (`copy_buffer`, then `destroy_buffer`, which already waits for submitted work).
- Write only the header and the grown table from the CPU.

**Tests.** `every_table_grows_in_turn_and_the_gpu_follows_the_cpu` still passes, and its palette
growth's uploaded bytes drop to the palettes plus the header.

**Spec.** [renderer.md](../../modules/rendering/renderer.md).

**Built.** `GpuScene::lay_out` creates the new buffer, submits one copy of each of the
five tables from the old buffer to its new offset (tables only grow, so each fits), then destroys
the old buffer and writes the 16-byte header. It no longer marks every slot, the cells or the
palettes dirty: what changed since the last upload is still dirty and is written after the copy,
since a submit runs the uploads pending before it first. `SceneStats::copied_bytes` counts the
copy, and `uploaded_bytes` now counts a new layout's header. In
`every_table_grows_in_turn_and_the_gpu_follows_the_cpu`, the palette growth's upload falls from
every table (1290 records, 257 full instances, 17 cells and the palettes, 472,048 bytes) to the
header, the palettes and the reskinned instance's record and transforms (16 + 393,216 + 32 + 144
bytes), the copy is every old table, and the GPU still reads back what the CPU holds after each
growth. Still open:
- Renderer review (delegated, 2026-12-08): approved, `reviews/done-sweep/batch42-ruling-b.md` REND-49.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-b.md` REND-49, a retro read of #927 (`b524dbd6`) on main against `reviews/p4-pr927-postmerge-review.md`; record `reviews/done-sweep/REND-49.md`.

### REND-52 Renderer, GpuScene and ResourcePool free their GPU resources on drop

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REND-08 | done |

**Goal.** Filed by the REND-08 done ruling (`reviews/done-sweep/batch35-ruling-rhi.md`, F1); the follow-up of `reviews/rend08-async-timestamps-review.md`'s recheck, which REND-08's entry calls "a follow-up for a later WP". On main, `Renderer`'s `Drop` (renderer.rs:274) frees only its two timestamp pools, so a tool, the studio or REND-48's re-layout that builds renderers on one shared device leaks GPU memory per renderer. Make `Renderer`, `GpuScene` and `ResourcePool` free every GPU resource they made when dropped. Once they do, the `render_*` agent tools can keep one device across calls. Carry the review's three small items:
- `wait_pass_timings` can return a frame twice;
- the debug view's uniform is shared across views;
- subtract the u64 ticks before the conversion to f64.

**Tests.** Build and drop N renderers (with a scene and a pool) on one device and compare `Device::labelled_bytes` before and after: equal. A test for each of the three items. `euc_rhi` is not changed; if it must be, that part needs the architect's sign-off.

**Spec.** [renderer.md](../../modules/rendering/renderer.md), REND-08.

**Built.** Dropping a renderer returns its device to where it was before the renderer was made:
- `Renderer`'s `Drop` calls `forget_view` on every feature for every view it still knew, then a
  new hook, `RenderFeature::destroy(&mut self, device)` (default: nothing), once on every
  feature, then destroys the view uniforms and the two timer pools.
- `GpuScene` keeps its device and frees on drop the mesh pool's four buffers, its data and
  material buffers, its bind group, the forward light buffer and the forward fallbacks (buffers,
  the textures behind their views, three samplers).
- `ResourcePool` keeps the device it first made something on and frees on drop its pooled
  textures and buffers, its history pairs and its kept bind groups. A pool that never made
  anything drops with nothing to do.
- The renderer's features answer `destroy`: direct draws, deferred (light, tonemap, timings
  buffers), translucency (its lists), the visibility buffer (its per-view buffers); the sprite
  feature drops its `SpriteRenderer`.
- The review's three items: `wait_pass_timings` returns a frame once (`None` until a newer one
  lands); the GPU timings view has a bar uniform per view (`renderer.gpu_timings.view<id>`, freed
  in `forget_view`); pass and frame times subtract their `u64` ticks before converting to `f64`.

Tests (all on lavapipe): `dropped_renderers_return_the_device_to_where_it_was` and
`a_dropped_scene_and_pool_free_what_they_made` (`tests/drop.rs`: labelled bytes and the counts of
textures, buffers, views, samplers and bind groups equal before and after, for `forward2d`,
`deferred` and `visbuffer`, three rounds each and two renderers at once; before the change one
`forward2d` renderer left 10.5 MB in 9 textures, 18 buffers, 3 views, 4 samplers and a bind
group), `waiting_for_pass_timings_returns_each_frame_once` (fails with the old return),
`every_view_has_its_own_gpu_timings_bars`, and the unit test
`pass_spans_subtract_their_ticks_before_converting` (2^60 + 1000 ticks of 1 ns reads 0.001 ms).

Choices made:
- **`forget_view` for every view before `destroy`**, so per-view state in every feature crate
  (environment, post, VFX, culling, lighting) goes on drop with no change there. Feature-wide
  resources of features outside `euc_renderer` (their pipelines' buffers, lookup tables) wait
  for each crate to answer `destroy`; this WP names the renderer, the scene and the pool, and
  the test uses the renderer's own pipelines.
- **The pool learns its device lazily** rather than `ResourcePool::new` taking one, so the
  public constructor is unchanged.
- **Bind group layouts and pipelines are not freed**: the device interns them and every
  renderer on the device shares them.
- The `render_*` agent tools still open a device per call; keeping one across calls is now
  possible and left for a later change.

Still open:
- Person check: (Delegated, Decision Maker, 2026-12-09: signed off, `reviews/p4-batch957-965-architect.md` §1.) the architect's sign-off on the `euc_rhi` change. Two additive pieces were
  needed: `TimestampReadback::try_take_ticks`, `wait_ticks` and `period_ns` (the ticks were only
  available as `f64` nanoseconds, so the subtraction could not happen first), and
  `SpriteRenderer`'s sampler held in a shared owner that destroys it with the last clone (the
  sprite renderer is `Clone` and its sampler was never freed).
- The feature-wide resources of the feature crates outside `euc_renderer`, and one device across the `render_*` agent tools' calls: REND-55.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 13: MARK WITH FILING (REND-55); built in #958 (`81064cd0`); `euc_rhi` signed off in `reviews/p4-batch957-965-architect.md` §1, retro read in this ruling; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

### REND-50 Every per-view grace on the renderer's eight frames

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | REND-46, ENV-29 | done |

**Goal.** Filed by the #929 review (`reviews/p4m-pr929-review.md` F1, REND-46). REND-46 frees a
view's state once the renderer has not drawn it for `VIEW_KEEP_FRAMES` (8) frames, but some
features still free per-view state on their own, shorter clock:
- ENV-29 frees an absent view's fog in the same frame;
- lighting's view state, VFX's smoke and media buffers, translucency's lists and the denoiser
  keep a two-frame grace.

A view drawn round-robin (a cube capture one face a frame, split-screen views alternating) then
rebuilds its fog, lights or particles every few frames while it keeps its history. Move each of
them onto `VIEW_KEEP_FRAMES` and `RenderFeature::forget_view`, so one grace governs all per-view
state. ENV-29's `fog_off_and_an_undrawn_view_free_their_fog` changes with it.

**Tests.** A view drawn every 8th frame keeps its fog, light and particle state (no new
allocations, the same handles); two views then one still return the device to the one-view
counts after the grace.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (views), ENV-29, REND-46.

**Built.** Every per-view state the WP names is now freed only by `RenderFeature::forget_view`,
on the renderer's one grace (`VIEW_KEEP_FRAMES`, 8):
- fog (`euc_env_render`): only fog off frees all of it at once; a gone view's fog goes in
  `forget_view`;
- lighting's view state, froxels and forward and volume records (`euc_lighting`), whose
  two-frame sweep is gone;
- the denoiser's parameters: `TemporalAtrous::retain_since` is replaced by `begin_frame` and
  `forget_view`, called from lighting's `forget_view`. `euc_lighting::denoise` is public, so a
  game that drove the denoiser itself must rename its call; nothing in this repository did;
- VFX's smoke, smoke draws and media buffers (`euc_vfx`);
- translucency's sorted lists (`euc_renderer` `translucency.rs`).

Tests, on lavapipe:
- `fog_off_frees_the_fog_and_an_undrawn_view_keeps_it_through_the_grace` (ENV-29's test, changed
  as the WP says) and `a_view_drawn_every_eighth_frame_keeps_its_fog` (`euc_env_render`
  `tests/fog.rs`);
- `a_view_drawn_every_eighth_frame_keeps_its_lighting_state` (`euc_lighting`
  `tests/gone_views.rs`, SSR on, so the denoiser runs);
- `a_view_drawn_every_eighth_frame_keeps_its_smoke_buffers` and
  `a_view_drawn_every_eighth_frame_keeps_its_particle_buffers` (`euc_vfx`);
- `a_view_drawn_every_eighth_frame_keeps_its_translucent_list` (`euc_renderer`
  `tests/translucency.rs`): the same live counts and nothing new made over three cycles, then
  back to the one-view buffer count after the grace. It fails with the old two-frame retain
  put back (one buffer made per cycle) and with `forget_view` emptied (one buffer too many).

The lighting, smoke and both fog tests fail on the code before this WP; the particles test does
not (that scene has no smoke). Gate: `ci-logs/p4w-large/rend50-aud22-gate.log`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 15: MARK; built in #1001 (`263d2f6c`); reviewed in `reviews/p4w-pr1001-review.md` (its conditions met); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

### REND-51 GPU tests for the impostor and lighting `forget_view`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | REND-46 | done |

**Goal.** Filed by the #929 review (`reviews/p4m-pr929-review.md` F2, REND-46). REND-46's
`forget_view` for the impostors (`euc_geometry` `impostor.rs`) and for lighting
(`euc_lighting` `feature.rs`) has no test of its own.

**Tests.** On lavapipe, with impostors and with lighting on, two views then one, three times:
the device's live textures and buffers return to the one-view counts after the grace, and
emptying either `forget_view` fails its test.

**Built.** Two GPU tests, each on lavapipe with two views then one, three times, back
to the one-view counts of live textures and buffers after the grace, with no validation error:
- `a_view_no_longer_drawn_frees_its_impostor_buffers` (`euc_geometry` `tests/impostor.rs`):
  impostors on the GPU cull path (`with_gpu_cull_min(0)`), so each view gets cull parameters
  and statistics.
- `a_view_no_longer_drawn_frees_its_lighting_state` (`euc_lighting` `tests/gone_views.rs`): a
  floor and a block in the shared lighting rig, which captures four textures per view; two
  views raise both counts.
- Mutation-checked: with either `forget_view` returning at once, its test fails on the first
  round (impostors 20 textures and 32 buffers; lighting 40 textures and 37 buffers left).
- Checks: `cargo clippy -p euc_geometry -p euc_lighting --all-targets -- -D warnings` clean;
  both tests pass.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (views), REND-46.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-b.md` B8: MARK; record `reviews/done-sweep/REND-51.md`, built in #939 (`d34b9a5f`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Reviewed in `reviews/p4-pr939-review.md` (APPROVE). Every dependency is `done`.

### REND-53 The steady frame without heap allocations: feature executors and the graph's structure

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REND-30, REND-11, RHI-32 | done |

**Goal.** Filed by the REND-30 done ruling (`reviews/done-sweep/batch41-ruling-b.md` R1, F1).
The renderer's invariant 8 and its Known-traps gate ("zero heap allocations in
`bench_frame_steady_state`") hold today only for what REND-30 and RHI-32 own: the deferred
frame's executors bind kept groups, and recording allocates only `wgpu`'s 33 a frame. The rest
of a steady frame still allocates: build 70 and compile 48 (the graph's per-frame pass boxes,
resource names and dump), prepare 85 and submit about 100 (443 to 453 a frame at 356e91b5), and
every other crate's executors call `bind_transient` each frame (lighting, geometry,
environment, VFX, post, terrain, materials, and this crate's `visbuffer.rs` and canvas). After
this WP each executor binds through `PassContext::bind`, the graph keeps its per-frame structure
across frames that hit REND-11's cache, and the bench limits every zone at its measured figure,
with what is left named and why (the backend's own work).

**Read first.** Module spec: Invariants item 8, Known traps. REND-30's, REND-11's and RHI-32's
Built paragraphs. `euc_renderer` `src/bind_cache.rs`, `src/graph.rs`, `src/renderer.rs` and
`tests/bench_frame_steady_state.rs`; each feature crate's `bind_transient` call sites.

**Tests.** `bench_frame_steady_state` with limits on build, compile, prepare and submit; a
second steady-state frame in the same bench (or its own `harness = false` binary) with the
shipped 3D features on (lighting, environment, post, VFX, terrain foliage), asserting no
transient bind group and the same allocation count on every frame.

**Done when.** `cargo test -p euc_renderer --test bench_frame_steady_state` and the feature
crates' tests; `cargo run -p xtask -- ci`.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (Invariants, Known traps).

**Built.** Every pass executor in the engine binds through `PassContext::bind`,
`bind_sequential` or `bind_desc` (new: a description made ahead, kept like any other): lighting
(shadow maps, captures, the surface cache and card capture, probes, lightmaps), geometry
(culling and its batcher, impostors, skinning, meshlets, the visibility buffer, debug),
environment, VFX, post and FSR, terrain and ground cover, materials, characters, world
partition's HLOD proxies, the UI's occluded draw, and this crate's `visbuffer.rs` and canvas.
Recorders that also run in a submit of their own (the surface cache, card capture, the UI's
`record_occluded`) take `impl Recorder` (new, `bind_cache.rs`): a `PassContext` binds kept
groups, a bare `CommandEncoder` binds a transient group as before. `MapCasterPass` (geometry)
holds the map's `PassContext` and its view entry instead of an encoder and a description, with
`bind_view`; `ImpostorCasterKit::bind` replaces `bind_group`. The graph keeps its per-frame
structure across frames: `RenderGraph::reusing(&mut GraphCache)` starts from the last
compiled graph's lists (resources, passes, name maps, declaration order, pass infos and their
access lists) and its name strings, so declaring the same graph allocates no name and grows no
list; `FrameReport::alias` is the schedule's `Arc<AliasReport>` (`CompiledGraph::alias_report_shared`);
the graph dump is written into a kept string (`CompiledGraph::write_json`); the kept report
reuses its lists (`Renderer::last_report`); a pass's attachment list moves into its context
instead of being cloned.

Measured with `bench_frame_steady_state` (lavapipe, 4-vCPU cloud VM, 100 frames after 20):

| Zone | Before, debug | After, debug | After, release | Limit |
|---|---|---|---|---|
| prepare | 85 | 85 | 13 | 85 |
| build | 70 | 14 | 6 | 14 |
| compile | 48 | 22 | 22 | 22 |
| execute (record included) | 143 | 138 | 134 | 138 |
| record | 33 | 33 | 33 | 33 |
| submit | 97..107 | 75..85 | 47..57 | 95 |
| whole frame | 443..453 | 334..344 | 222..232 | |

`Renderer::render` takes 0.38 ms of CPU in release (median of 100; 0.47 ms at REND-30). The
bench now asserts every zone against `LIMITS` on every frame, and build, compile and record
the same on every frame. `bench_frame_features` (`euc_terrain_render/tests`, new, no harness)
runs the steady frame with materials, lighting and the sun's shadows, the sky and fog, a
particle fountain, post, terrain and ground cover (36 passes, 60 frames after 40) and asserts
that no bind group is made once frames repeat, none falls back to a transient one, build,
compile and record allocate the same on every frame, and no source under `crates/rendering`
or `crates/gameplay` calls `bind_transient` outside a named list of non-executor paths. Its
figures, debug: prepare 130, build 412 (706 before the graph's reuse), compile 143 (241),
execute 1,510 with record 796, submit 78..149.

Provisional on: nothing (REND-30, REND-11 and RHI-32 are `done`).

Choices:
- **`Recorder` for shared recorders.** The surface cache, card capture and the UI's occluded
  draw also record in a submit of their own outside any frame; a trait over both keeps one
  body, and the bare encoder's transient bind is only ever outside a steady frame.
- **Reused strings, not interned names.** The graph's names stay `String`s (its public types
  hold them); spares start at 64 bytes, so a reused string rarely grows.
- **The limit on what is left.** The literal zero is not reachable without changing types this
  WP does not own: what is left is named per zone in the bench's docs.

Still open:
- What is left in the base bench: build's boxed setup per pass and compile's boxed executor per
  pass (the graph's closure shape); compile's new `FrameReport` (returned by value, its pass
  names new strings each frame) and the frame's origin and executor lists; execute's resolved
  handle maps, per-pass barrier lists, `ExecutedGraph::recorded` names and exported map, and
  `wgpu`'s `CommandEncoder::finish` (about 60); prepare's and submit's RHI staging and
  retiring. Each needs a public type or the RHI to change. Filed as REND-56.
- In the features bench, record's 796 are mostly executors building descriptions each frame
  (`view_group(..)` helpers and setup-built `BindGroupDesc`s, now bound through `bind_desc`) and
  `ComputePassDesc`'s label `String` (`euc_rhi`); build's are the features' closures and their
  captured lists. REND-56.
- Not executors, so still transient: clouds' shadow map and noise bake, the GPU wind volume,
  the atmosphere's table rebake, ground cover's scatter and interaction field (prepare-time
  submits of their own), `gpu_bc6h_encode_nudging` (a tool), and `euc_iso`'s renderer, which
  records outside the render graph.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 14: MARK WITH FILING (REND-56); built in #1003 (`8f2b0a5e`); retro read in this ruling; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

### REND-54 A frame whose recording the backend refused fails

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | — | done |

**Goal.** Filed by `reviews/terr34-scope-ruling.md` (C9). `CommandEncoder::bind_transient`
(`euc_rhi/src/command.rs`) gets `Err` from `create_raw_bind_group`, logs it to the device's
validation log as `InvalidHandle`, skips the dispatch and bumps `EncoderStats::validation_errors`;
every bind-group path ends there. `Renderer::render` never reads the encoder stats or the log, and
`FrameReport` has no field for either, so a frame whose passes were refused returns `Ok`. TERR-34
found it with `forest_dense`'s cull bind groups past lavapipe's binding (now refused earlier, by
the cull's `check_draw_lists`); any other pass can still fail the same way.

**Scope.**
- `Renderer::render` returns `Err`, with a typed variant naming the pass, the bind group label
  and the backend's message, when any encoder in the frame skipped commands because the backend
  refused a resource; at minimum a transient bind group that failed to be created.
- `FrameReport` gains the frame's validation-record count, summed from the encoders'
  `EncoderStats::validation_errors`.
- `bind_transient` stops logging a backend refusal as `InvalidHandle`; that kind stays for
  handles that really are invalid, and the stable codes are unchanged.
- The device's log and its readers (`take_validation_errors`, agents) are not drained or changed.

**Tests.** A feature that binds a buffer past the binding limit gets `Err` from `render()` naming
its pass and label; a correct frame reports 0 records; the full `xtask ci` passes. Any production
path that now fails a frame is fixed here or filed by number in Built, never quietly allow-listed.
It blocks neither TERR-34 nor GEOM-30. `DirectDrawFeature` sizes its args the same way as the
cull (by slot); the author may bound it while here.

**Spec.** [renderer.md](../../modules/rendering/renderer.md); `reviews/terr34-scope-ruling.md`.

**Built.** `CommandEncoder::bind_transient` now records a failed transient bind group as a refusal: `EncoderStats::refused` counts it, and the first is kept as a `BackendRefusal` (the pass being recorded, from its breadcrumb, the group's label and the backend's message), read through `CommandEncoder::refusal` and `CommandList::refusal`. It is logged as `Backend` (code 7), or as `InvalidHandle` only when the error is a handle that was never made or was destroyed; the stable codes are unchanged. `Renderer::render` sums every list's `validation_errors` into the new `FrameReport::validation_records`, submits and ends the frame as before (so the renderer's state moves on), and then returns `RenderError::Refused { pass, label, message, refused }` for the first refusal. The device's log and `take_validation_errors` are not drained or changed. Test: `euc_renderer/tests/refused_frame.rs` (a feature binding a storage buffer 256 bytes past `max_storage_buffer_binding_size` gets `Err` naming `view0/test.oversized` and its group; a correct frame before and after reports 0 records; the log holds one `Backend` record). Per the project's CI policy the full `xtask ci` was not run in this PR: `euc_renderer`, `euc_geometry`, `euc_rhi`, `euc_post` and `euc_world` tests ran with `EUC_REQUIRE_GPU=1`, and the next full CI on main is the check that no other production path fails a frame; any that does gets a WP by number. `DirectDrawFeature` was not bounded here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep4-ruling.md` row 2: MARK; built in #1057 (`58b090058`), reviewed in `reviews/p4w-pr1057-review.md` (APPROVE WITH CONDITIONS; its conditions met: C1 by the segmented gate below, C2 by the browser net smoke there and `ci-logs/p4w/batchA-web-net-gateway-adeab88.log`, `refused_datagram_size=0`); `refused_frame.rs` passes in the base; the full pipeline, every crate's tests with `EUC_REQUIRE_GPU=1` and the GPU steps ("foliage forest_dense gate", "web storage", the browser smokes) with this change, found no other production path that fails a frame, so none is filed; the #1057 review's F6 (the test's skip branch) is a hardening that does not hold it; on the green base ci at #1057's head `adeab886b`, segmented (`reviews/done-sweep/sweep4-ruling.md`, "The base"): `ci-logs/p4w/batchA-affected-adeab88.log` (`xtask ci --affected --base origin/main` with `EUC_REQUIRE_GPU=1`; a change outside the crates, so every crate tested; every step from lockfile through the build plan check passed, the test step with the Khronos validation layer on; Miri skipped as not installed, which `xtask miri` allows when the change touches none of its paths; it stopped at the provenance check, which needs the full history, in a shallow clone), then `ci-logs/p4w/batchA-tail-adeab88.log` (provenance check through wasm tests at the same HEAD, each step's own ok line; browser smoke and browser net smoke in Chrome, 37 wasm tests) and `ci-logs/p4w/batchA-deny-adeab88.log` (cargo deny: advisories, bans, licences and sources ok); main `58b090058`'s tree differs from `adeab886b`'s only by #1058's docs, whose readers the marking's gate ran. Every dependency is `done`.

### REND-55 Every render feature frees its GPU resources when its renderer drops

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REND-52 | done |

**Goal.** Filed by the REND-52 done ruling (`reviews/done-sweep/sweep-all-d-ruling.md` row 13).
REND-52 made `Renderer`, `GpuScene`, `ResourcePool` and `euc_renderer`'s own features free what
they made (`forget_view`, then `RenderFeature::destroy`, whose default does nothing). The
feature crates outside `euc_renderer` (environment, lighting, post and its upscalers, VFX,
geometry's culling and impostors, terrain and ground cover, materials, characters, world
partition's HLOD proxies, virtual texturing) still take the default, so their feature-wide
buffers, textures, samplers and tables leak with every renderer built on a shared device: the
studio, the tools and REND-48's re-layout, which REND-52's Goal named. Afterwards every shipped
feature frees what it made, and the `render_*` agent tools keep one device across calls
(`agent_surface.rs` opens `Device::headless()` per call today), as REND-52's Goal foresaw.

**Read first.** REND-52's WP and Built paragraph (`RenderFeature::destroy`, `forget_view`, what the device interns); `euc_renderer/src/feature.rs` (`destroy`'s contract); each feature crate's `RenderFeature` impl and the GPU objects it keeps in fields; `euc_renderer/src/agent_surface.rs` (`RenderSurface`, `device()`).

**Change.** `destroy` on the features of `euc_materials` (with `Drop` for `MaterialRuntime`), `euc_lighting` (with `ProbePages::destroy`, `TemporalAtrous::destroy`), `euc_env_render` (`WindGpu`, `AtmosphereGpu`, `FogGpu`, `CloudGpu`), `euc_post` (with `Upscaler::destroy`, FSR's), `euc_vfx`, `euc_terrain_render` (terrain and ground cover), `euc_geometry` (culling with `MeshletPath::destroy`, impostors, skinning), `euc_char_render`, `euc_world_render` (HLOD) and `euc_renderer_vt` (with `VtGpu::destroy`); `RenderSurface` keeps one device.

**API.** `RenderFeature::destroy` overridden by each shipped feature (no new trait method). Additive: `Upscaler::destroy(&mut self, &Device)` with a default that does nothing; `VtGpu::destroy(self, &Device)`; `ProbePages::destroy`, `TemporalAtrous::destroy`; `destroy(self, &Device)` on the environment GPU parts; `RenderSurface::device()` and `RenderSurface: Clone` (a clone shares the device). No `euc_rhi` change.

**Steps.** Each feature crate's `RenderFeature` answers `destroy` with every GPU resource it
made that is not interned by the device (bind group layouts and pipelines stay interned, as
REND-52 chose). The `render_*` agent tools keep one device across calls. No `euc_rhi` change is
expected; if one is needed, it takes the architect's sign-off.

**Tests.** A renderer with the shipped 3D features (the set `bench_frame_features` builds:
materials, lighting with the sun's shadows, sky and fog, particles, post, terrain and ground
cover), built, drawn and dropped three times on one device, returns `Device::labelled_bytes`
and the counts of textures, buffers, views, samplers and bind groups to where they were.
N `render_*` tool calls leave the device's labelled bytes where the first call left them.

**Settings.** None.

**Done when.** `cargo test` of the touched crates on lavapipe; `cargo run -p xtask -- check-plan`;
`cargo run -p xtask -- ci`.

**Review.** Nothing a feature hands to the renderer's pool or scene is destroyed twice; shared handles (material bindings, VT binding table, ground cover handle) are cleared so a clone held elsewhere does not keep a freed handle; a lost device is replaced on the next tool call.

**Spec.** [renderer.md](../../modules/rendering/renderer.md); REND-52's Built paragraph (Choices).

**Built (review).** Every shipped feature crate now answers `RenderFeature::destroy`, so a renderer dropped on a shared device gives back every buffer, texture, view, sampler and bind group its features made: materials (and `Drop` for `MaterialRuntime`: instance, terrain, foliage, volume and particle-fallback groups, decal and virtual-texture placeholders, built-in textures, samplers, the parameter buffer), lighting (probe pages, the temporal denoiser, light and probe buffers, the capture array and pool, lightmaps, surface cache and screen probes), environment (wind, atmosphere, fog and cloud GPU parts), post and its upscalers (`Upscaler::destroy`, default nothing; FSR's parameters), VFX (heap, field texture, GPU jobs and dummies), terrain and ground cover, geometry (culling's meshlet path, impostor atlases and pool, skinning), characters, HLOD proxies and virtual texturing (`VtGpu::destroy`: atlas, sampler, tables, parameters and groups; the feedback buffer and retired ones). Shared handles a clone can hold (the material bindings, the VT binding table, the ground cover handle) are cleared. The `render_*` agent tools draw on one device for the surface's life (`RenderSurface::device()`, replaced if lost; `RenderSurface` is `Clone` and a clone shares it). Tests: `euc_terrain_render/tests/feature_drop.rs` (the shipped 3D set, three rounds on one device: labelled bytes and every count back to the start; about 234 MB a round leaked before), `euc_renderer_vt` `the_feature_frees_its_atlas_and_tables_when_the_renderer_drops` (fails without the destroy), `euc_engine_mcp` `rendering_calls_share_one_device_and_leave_nothing_behind` (five rounds of capture, dump and timings). Geometry, characters and HLOD have no drop test of their own: no shipped test builds them together on one device, and they are noted for review. No `euc_rhi` change; the size was larger than S (eleven crates).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 14: MARK; built in #1071 (`35b42a676`). Retro read. `the_shipped_features_free_what_they_made_when_the_renderer_drops` (three rounds on one device, back to the start), `the_feature_frees_its_atlas_and_tables_when_the_renderer_drops` and `rendering_calls_share_one_device_and_leave_nothing_behind` pass on lavapipe. Geometry, characters and HLOD free their resources with no drop test of their own, as the Built paragraph says. No `euc_rhi` change. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### REND-56 The steady frame's last allocations

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REND-53 | done |

**Goal.** Filed by the REND-53 done ruling (`reviews/done-sweep/sweep-all-d-ruling.md` row 14),
so the module spec's gate (Known traps: "zero heap allocations in `bench_frame_steady_state`")
and invariant 8 keep an owner. REND-53 brought the base bench to 334..344 allocations a frame in
debug (222..232 in release) and the features bench to 2,288..2,359, each zone limited at its
measured figure, and named what is left, each needing a public type or `euc_rhi` to change:
build's boxed setup and compile's boxed executor per pass (the graph's closure shape); compile's
`FrameReport`, returned by value with new pass-name strings each frame; execute's resolved handle
maps, per-pass barrier lists, `ExecutedGraph::recorded` names and exported map; the features'
executors building `BindGroupDesc`s each frame (record 796 in the features bench) and
`ComputePassDesc`'s label `String`; prepare's and submit's RHI staging and retiring. Afterwards
each of these is gone, or shown to be `wgpu`'s own work with the figures, and both benches'
limits are lowered to what is reached.

**Scope.** The graph's passes kept across frames that hit REND-11's cache (no box per pass per
frame); `FrameReport` reused or borrowed rather than returned by value; execute's maps and lists
kept with the graph cache; executors' descriptions made at setup and kept; in `euc_rhi`, pass
labels that need no allocation and reused staging and retiring lists (a protected path: the
architect signs off). Public API changes are listed in the PR. No limit is loosened. If the
literal zero is out of reach because of `wgpu`'s own work, say so with the figures for a person
to rule; do not mark the module spec's gate met unless the bench shows it.

**Tests.** `bench_frame_steady_state` and `bench_frame_features` with their limits lowered to the
measured figures, debug and release.

**Done when.** `cargo test -p euc_renderer --test bench_frame_steady_state` and
`cargo test -p euc_terrain_render --test bench_frame_features` (debug and `--release`);
`cargo run -p xtask -- ci`.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (Invariants item 8, Known traps);
REND-53's Built paragraph and Still open.

**Ruling.** The architect approved the `euc_rhi` part as option A with one change (`Cow<'a, str>`
labels with a lifetime on the pass descriptions, not `Cow<'static, str>`), and nine conditions (the PR 1084 review adds the release runs and the rhi.md sketch and grep):
every label reaches `wgpu`, breadcrumbs, crash reports and validation messages unchanged, with a
CTS test; no per-frame `to_string` or `format!` label left; the PR lists the public API changes;
the Vulkan backend gets the same retire fix or a WP; new allocation tests for labels and
retiring; both benches' limits lowered, none raised; the spec, `progress.md` and this text
updated and the full CI run.

**Built.** In `euc_rhi`: `RenderPassDesc<'a>` and `ComputePassDesc<'a>` take `Cow<'a, str>`
labels, so the renderer's pass descriptions borrow the graph's pass name
(`PassContext::pass_name` now returns `&'a str`) and lighting's nine per-frame
`ctx.pass_name().to_string()` labels, its other per-frame `to_string` labels and the visibility
buffer's `format!` classify labels are gone; `tests/cts/labels.rs` checks that a borrowed label
names the pass's breadcrumb, the crash report and its validation error. The device's
`collect_garbage` fills a list it keeps (in place of a partition each frame); the staging and
readback rings' `retire`, and the staging core's `begin_submit` and `end_submit`, fill lists their
callers keep; `euc_rhi_vulkan`'s resources and staging do the same (condition 4).
`tests/label_retire_alloc.rs`: recording 16 compute passes costs the same with borrowed run-time
labels as with literals, and a warm `collect_garbage` that frees a sampler allocates 0 times
(freeing a buffer adds `wgpu`'s own destroy, 3 allocations, printed). In `euc_renderer`:
`Renderer::render` returns `&FrameReport`, the report filled in place over the one before last
(`last_report` is the same report); `CompiledGraph::execute` keeps its resolved handle maps,
each pass's barrier list and the final barriers with the pool, and an `ExecutedGraph` given back
through `ResourcePool::recycle` is filled in place (recorded names, and the exported map, whose
keys are kept); the compiled graph's per-pass lists (origins, executors, attachments) come back
through `GraphCache::recycle`; colour targets move into a pass's context held inline, so the pass
info keeps its list; history lookups reuse one key string; the view uniforms are written into a
kept list (`ViewUniforms::write_bytes`), the deferred light and tonemap blocks are arrays, and
the forward light is set in place (`DirectionalLight::set_forward_light`,
`GpuScene::forward_light_mut`). `bench_frame_steady_state` (debug, lavapipe) went from 224..234
allocations a frame to 175..185, its limits lowered from 85, 14, 22, 138, 33, 95 to 7, 6, 5, 111,
33, 56: prepare's 7 are `wgpu`'s staging writes, build's 6 and compile's 5 the graph's boxed
setups and executors, record's 33 and execute's other 78 `wgpu`'s recording and
`CommandEncoder::finish` (traced), and submit's `wgpu`'s submit and retiring plus the RHI's
breadcrumb ring until it has seen 64 submits. `bench_frame_features` had no limits; it now has
them at its measured figures (debug: prepare 20, build 268, compile 67, execute 1,222, record
636, submit 121), 1,634..1,705 a frame.

**Review (PR 1084, `reviews/p4-pr1084-review.md`).** Answered on this branch, on wgpu 31
(RHI-43, merged in first):
- `PassRecord` no longer holds the executor: the caller takes it from the compiled graph and
  passes it to `record_pass`. `GraphLists.executors`, the list kept with the graph cache, has the
  one new `pending: SCRIPT-32b` row in `ci/code-pins/allow.ron`, with `pending_max` 195 for that
  row only.
- `RenderPassDesc::into_owned` and `ComputePassDesc::into_owned` give a `'static` description.
  `tests/cts/labels.rs` runs each label check with the label borrowed and owned.
- The readback ring keeps its lists: the chunks `sync_maps` and a released read unmap, the chunks
  `take_chunks` destroys (retired or trimmed), the chunks a submit or frame end maps, and the
  core's `end_submit` and frame-end lists. Each is taken out while its work runs outside the
  ring's lock and put back empty.
- `tests/label_retire_alloc.rs` adds a frame with one read: taking it allocates its bytes alone
  (1, was 2), and the `collect_garbage` after it allocates 0. Freeing a buffer is 2 of `wgpu`'s
  own on wgpu 31.
- `euc_renderer/tests/pass_labels.rs` reads every crate's sources and fails on a render or
  compute pass label made with `format!`, `to_string` or `to_owned`. None is left; the
  `format!` and `to_string` labels that remain are pipeline and bind group labels made at
  creation.
- Both benches were re-measured on wgpu 31, in debug and `--release`. The two builds count the
  same figures, so one set of limits holds both. `bench_frame_steady_state` is 158..168 a frame,
  with limits lowered from 7, 6, 5, 111, 33, 56 to 7, 6, 5, 95, 29, 55; wgpu 31's submit
  allocation is inside them. `bench_frame_features` is 1,527..1,598 a frame, with limits 21,
  272, 67, 1,113, 604, 118. Execute, record and submit are lowered (1,222, 636, 121 before).
  Prepare and build rise by 1 and 4: main's TERR-06 added the virtual texture composer's passes
  to that bench's scene after this WP's first measure. A person rules on those two.
- The RHI spec has the pass descriptions and `into_owned` in its API sketch.

**Still open (REND-57).** The literal zero is out of reach in this WP for reasons that are not all
`wgpu`'s, so a person rules. Left, and filed as REND-57: the graph's closure shape (a boxed setup
and executor per pass per frame: 11 of the base frame's allocations, most of the features
bench's build and compile); feature executors building `BindGroupDesc`s each frame (102 in the
features bench, in `BindGroupDesc::sequential`'s label and entries) and uniform bytes in new
lists (lighting's `f32_bytes`, VFX's `bytes_of`, about 120); lighting's and post's GPU timers'
labels (25). `wgpu`'s own share (recording, `finish`, submit) needs `wgpu` changes or the native
backends.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-19): `reviews/done-sweep/sweep9-ruling.md` row 10: built in #1084. `reviews/p4-pr1084-review.md` answered; ruling: the features bench's prepare 21 and build 272 accepted; "seven conditions" reads "nine (the PR 1084 review adds the release runs and the rhi.md sketch and grep)"; the stale "release not re-measured" line removed; the `--release` benches pass at `40dede62e` (`ci-logs/dm/sweep9-rend56-40dede62.log`). The rest is REND-57. Base: main `40dede62e`'s full `xtask ci` (`ci-logs/dm/main-40dede62-full-ci.log`: all 71 steps at that commit and tree, resumed after container restarts and once after a full disk, on the 1.3.275 validation layer, 0 SIGSEGV, 0 VUID, Miri and cargo-deny run; one timing flake in `euc_verify` passed on the test step's rerun and is VER-69; `ci ok`, exit 0). Every dependency is `done`.

### REND-57 Feature passes kept across frames

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REND-56 | todo |

**Goal.** Filed by REND-56 (its Still open), so invariant 8 keeps an owner. After REND-56 what a
steady frame allocates outside `wgpu` is the feature side: every pass's boxed setup and executor
each frame (the graph's closure shape), executors that build `BindGroupDesc`s and uniform bytes
each frame, and the features' GPU timers. Afterwards none of these allocates once frames repeat,
and both benches' limits are lowered to what is reached.

**Scope.** A way to declare a pass whose setup and executor are kept across frames that hit
REND-11's cache (for example a pass object registered once, or executors held by the feature and
borrowed by the graph), moved to by every feature crate; executors' bind group descriptions made
at setup and kept, or bound through a call that takes a borrowed label and entries; uniform bytes
written into fixed-size arrays or kept lists; timer labels borrowed. Public API changes are listed
in the PR. No limit is loosened.

**Tests.** `bench_frame_steady_state` and `bench_frame_features` with their limits lowered to the
measured figures, debug and release.

**Done when.** Both benches (debug and `--release`); `cargo run -p xtask -- ci`.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (Invariants item 8, Known traps);
REND-56's Built and Still open.

### REND-58 The model id 15 escape

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | S | REND-15 | todo |

**Scope.** Once ids 1..=14 are all assigned, model word id 15 means the real id is in
`gbuffer.extended`: bits 24..32 of `y` hold it (16..=255), the word keeps its 7 parameter bits,
and an escaped model has at most 7 extra bytes. The registry accepts ids 16..=255 only with the
target, and lighting dispatches on the real id. The WP decides what an escaped model draws on a
device without the target. Filed by the REND-15 ruling (reviews/rend15-extended-gbuffer-ruling.md).

**Spec.** Materials spec, "4-bit shading models" (a v3 change owned by the renderer).

### REND-59 Fading by view

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | REND-07, GEOM-26, CHAR-20 | review |

**Goal.** Filed from engine feedback by a game built on the engine: what comes close to the camera, or
stands between it and the player, fills the screen, and only a character could be faded, one by one, by
the game. Afterwards any scene instance can opt in to fading by distance to the camera and by whether it
hides something the camera follows.

**Scope.** Two instance flags, `FLAG_NEAR_FADE` and `FLAG_SIGHT_FADE`; `View::fade` (`ViewFade`:
`NearFade`, `SightFade` with up to `MAX_SIGHT_TARGETS` targets), carried in the view uniforms; one test,
`view_faded_out` in `VIEW_WGSL`, called by every pass that draws scene instances in a main view: the
default G-buffer and translucent stages, both id rasters, `euc_materials`' raster stages and
`euc_char_render`'s character stages. The test is per pixel, so a wall opens only where it is in the way
and nothing is sorted, ray cast or drawn twice. Shadow views fade nothing. Switches:
`Characters::set_fade_flags`, `SkinnedCharacter::fade_flags`, `Crowds::set_fade_flags`,
`CrowdCharacter::fade_flags`, `FoliageTypeDraw::fade_flags`,
`euc_client`'s `SceneOptions::fade_flags` and `Camera::with_fade`. Not in scope: impostors and HLOD
proxies (never close), ground cover, voxel chunks, terrain, and features' own particles.

**Tests.** `view_fade.rs` (`euc_renderer`): `both_pipelines_fade_the_pixels_the_twin_does`,
`an_orthographic_view_opens_the_same_hole_its_twin_does`,
`the_dots_hold_still_without_jitter_and_move_with_it`, `a_translucent_pane_fades_too`; the unit tests of
`view_fade`; `a_view_fade_takes_the_same_pixels_from_culled_records_and_the_raster` (`euc_geometry`);
`graph_drawn_surfaces_fade_in_every_domain` (`euc_materials`);
`a_character_fades_by_the_view_only_with_its_flags`,
`a_crowd_member_fades_by_the_view_only_with_its_flags` and
`an_ecs_crowd_members_fade_flags_follow_its_component` (`euc_char_render`).

**Settings.** None: the distances are the game's, a view at a time.

**Done when.** The tests above; `cargo run -p xtask -- ci`.

**Review.** A view that fades nothing pays one uniform read a pixel and no storage read. Every pinned
shader hash that moved has its reason beside it.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (Views).

**Built (review).** As scoped. The dots hold still unless the view is jittered, when they move every
frame for temporal anti-aliasing to blend: a game without it, as on a phone, gets steady dots and no
shimmer. The hole keeps its size on screen wherever the wall stands, since the distance from a target is
measured where the pixel's ray passes it.

### REND-60 Shapes from code, joined

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | REND-35 | review |

**Goal.** Filed from engine feedback by a game whose maps are built from code when a run starts:
`MeshData` made a cube and a plane, and nothing joined many small still shapes, so each was a draw.

**Scope.** `MeshData::cylinder`, `cone`, `tapered_cylinder`, `tube` (a path, mitred, open or a loop) and
`rounded_box` (a ball at its limit), each with outward normals, UVs and tangents; `MeshData::colored`, so
shapes of several colours share a white material; `MeshData::append`; `MeshJoiner`, which joins by key
(the material) and by square block of the map, each block with an origin of its own; `JoinedMesh::spawn`
and `JoinedInstance::despawn`. Not in scope: cutting shapes out of each other, levels of detail for a
joined mesh, and collision shapes, which stay the game's.

**Tests.** The unit tests of `shapes` (closed surfaces, volumes, facing, UVs, tangents, loops, bad input)
and `join` (mirroring, missing attributes, refusals, blocks, places far from the world origin);
`joined_shapes_draw_what_separate_ones_do` (`view_fade.rs`).

**Settings.** None.

**Done when.** The tests above; `cargo run -p xtask -- ci`.

**Review.** The same shapes in the same order give the same meshes; a refused shape changes nothing.

**Spec.** [renderer.md](../../modules/rendering/renderer.md) (GPU scene).

**Built (review).** As scoped.

### REND-61 Ask only for the draws a list holds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | REND-16, VER-75 | review |

**Goal.** A browser has no draw count buffer (`MULTI_DRAW_INDIRECT_COUNT`), so there a pass over the
draw lists asked for every draw each bin had room for: 1,024 draws in each of 8 bins, for the default
pass and each of the town's 8 materials, or 73,728 `drawIndexedIndirect` calls a frame, nearly all of
them empty. The browser checks each one. On the Pixel 6 (VER-75) that left 62 ms a frame with almost
nothing drawn.

**Built.**
- `RenderGraph::set_draw_counts` says how many draws each bin of a list holds. `renderer.direct_draws`
  makes its lists on the CPU, so it says so every frame.
- Every pass over the scene's lists asks for that many, and leaves out a bin that holds none, with its
  pipeline and bind groups. A list whose maker says nothing is drawn as before.
- `EncoderStats::indirect_draws` and `FrameReport::indirect_draws` count the indirect draws asked for.

VER-75's town now asks for 27 a frame.

**Not covered (REND-62).** Lists the GPU culls: only the GPU knows their counts. The web client does
not run that culling.

**Tests.** `passes_ask_only_for_the_draws_the_lists_hold`; `web_phone`'s `tests/town.rs` holds every
phase under 500 indirect draws. `xtask web-3d`'s picture is past its golden's limit (mean 0.01) with or
without this: 0.0163 before it and 0.0186 with it and RHI-46, on Chrome 159 against a golden from
Chrome 158. The two differ at edges and in shadow noise. With this alone the run timed out (RHI-46).

**Ruling (the Decision Maker, 2026-12-24, not Ollie).** Approved, `RenderGraph::set_draw_counts` and
`EncoderStats::indirect_draws` signed off; the golden does not change here.

**Spec.** Renderer spec, "Implementation status".

### REND-62 Fewer empty draws after GPU culling without a count buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | S | REND-61 | todo |

**Scope.** On a device without `MULTI_DRAW_INDIRECT_COUNT`, a pass over lists the GPU culled still asks
for every draw a bin has room for. Bound it by what the CPU knows before culling, such as the
instances or meshes in each bin. It matters once a page runs `euc_geometry`'s culling; no page does
yet. Filed by REND-61.

**Spec.** Renderer spec, "Implementation status".

## Module rules for implementers

1. No feature names another; shared resources go through `uses`.
2. Everything after extraction reads the render world, never the ECS.
3. Goldens on the software driver are the regression gate; a golden changes only with a reason in
   the PR.
4. Game code reaches the renderer through features and handles, never its internals.

### REND-64 Cards: many small pictures in the world

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | REND-41 | review |

**Goal.** From a game's feedback list, entry 8. Muzzle flashes, pickups, blood, tracers and health bars needed hundreds of small quads a frame, and the game drew each as a mesh with a material of its own.

**Built (review).** `euc_renderer::CardFeature` draws `Card`s from `CardAtlas`es, instanced, as few draws
as their order allows. A card has a place, a size, a turn, a facing (`CardFacing`: the camera, upright, a
direction it stretches along, or a fixed rotation), a cell, a linear colour that may go past 1, and
switches for adding, depth test and scene light. `Cards::set` replaces an atlas's list each frame. Cards
of every atlas sort back to front together, with the scene's other transparent surfaces.
The client has it on as `WorldFeatures::cards`.

**Limits.** Cards cast no shadow, write no depth and
no motion vector. `lit` takes one light level for the whole card, not a light for each pixel.

**Tests.** `euc_renderer`'s `tests/cards.rs` (facing, turning, order, adding, light, depth) and the unit
tests of `cards.rs`.

**Decided (the Decision Maker, 2026-12-25, not Ollie).** See `reviews/engine-feedback-5-ruling.md`.

**Spec.** [renderer.md](../../modules/rendering/renderer.md).

### REND-65 Change a mesh's vertices each frame

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | REND-38 | review |

**Goal.** From a game's feedback list, entry 9. A ribbon, a rope or a wobbling body had to be spawned again as a new mesh each frame.

**Built (review).** `GpuScene::update_mesh(device, handle, &MeshData)` writes new vertices and indices
over a mesh in place, bounds included. The counts must be those it was made with; another count is an
error that leaves the mesh as it was. The instances, their materials and their order stay.

**Limits.** Movement inside the mesh has no motion vector, so a fast one smears under temporal smoothing
(REND-67). A mesh with coarser levels of its own keeps them as they were, so give it none.

**Tests.** `a_rewritten_mesh_draws_its_new_shape_and_bounds` in `tests/cards.rs`.

**Decided (the Decision Maker, 2026-12-25, not Ollie).** See `reviews/engine-feedback-5-ruling.md`.

**Spec.** [renderer.md](../../modules/rendering/renderer.md).

### REND-66 Lens shift

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | REND-59 | review |

**Goal.** From a game's feedback list, entry 11. A character on a menu screen stood in the middle of the picture. Turning the camera to move them also turned the perspective.

**Built (review).** `View::with_lens_shift([right, down])` and the client's `Camera::with_shift` move the
picture by a fraction of the screen, up to half of it, without turning the camera. The shift is part of
the projection every pass reads, so culling, shadows, water, sky, picking and temporal smoothing agree.

**Tests.** `tests/lens_shift.rs` in `euc_lighting`: a lit, shadowed scene shifted by a tenth is the same
picture moved.

**Decided (the Decision Maker, 2026-12-25, not Ollie).** See `reviews/engine-feedback-5-ruling.md`.

**Spec.** [renderer.md](../../modules/rendering/renderer.md).

### REND-67 Motion vectors for a mesh that changes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | REND-65 | todo |

**Scope.** Outline; expand before starting. Keep the last frame's positions of a mesh `update_mesh` wrote, and
give the motion pass both.

**Spec.** [renderer.md](../../modules/rendering/renderer.md).

### REND-68 Each material records its own draws only

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | REND-06, GEOM-03 | review |

**Goal.** From a game's feedback list, entry 32. On the `deferred` pipeline the material pass recorded every draw of
the scene once for each material, and the vertex shader threw the other materials' instances away. With 63 materials
and about 400 things a real game made 20,000 indirect draws a frame.

**Built (review).**
- `material_sort.rs`: three compute passes sort the visible instances by material after the culling. Each material
  then records one draw for each mesh, level of detail and bin it is on. The CPU's lists are sorted the same way.
- The table of which material is on which mesh is made on the CPU, when a thing is spawned or removed or its
  material, mesh or mirrored side changes. Moving things does not remake it.
- Masked materials beside the visibility buffer go the same way, so each costs its own things and not the scene.
- The game's saved `r.pipeline` now chooses between `deferred` and `visbuffer`. `VisBuffer` or
  `Forward2d` named in the game's `ClientDesc` wins, with a line in the log; `Deferred`, the starting value, takes a
  saved `visbuffer`.
- The client says once in the log when the materials take more than 4,000 draws in a frame.
- Counters of `materials.surface`: `raster.draws` and `sort.tables`.

**Measured.** 400 things with 63 materials at 128 x 128 on lavapipe, whole frame with its readback, middle of 15:

| Lists from | Draws before | Draws now | Frame before | Frame now |
|---|---|---|---|---|
| The GPU culling | 8,064 | 467 | 39.6 ms | 22.7 ms |
| The CPU | 1,008 | 467 | 57.2 ms | 19.5 ms |

These times say which is faster, not what a graphics card gains. No real graphics card has run it.

**Limits.** A device with no compute shaders or no first instance in indirect draws records as before.
A game that spawns or removes a thing every frame remakes the whole table every frame. In the same test build on
lavapipe a frame of 400 things went from 14.4 to 16.4 ms with that, and one of 10,000 things from 14.5 to 25.6 ms.
`deferred` stays the default: the sort removes the cost that made the visibility buffer the better choice for many
materials, and a new default could change a game's picture a little (one game saw up to 0.08% of pixels differ).

**Tests.** `tests/sorted.rs` in `euc_materials`: the picture is byte for byte that of the old way, from both kinds of
list and beside the visibility buffer, and after a material, mesh or mirrored side changes and things come and go.
`bench_many_materials` there prints the table above. `the_saved_pipeline_setting_chooses_the_pipeline` in
`euc_client`.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-9-ruling.md`.

**Before `done`.** Play a scene with many materials on a real graphics card and compare the frame time.

**Spec.** [renderer.md](../../modules/rendering/renderer.md).

### REND-69 Instance and material flags kept for the game

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | REND-32 | review |

**Goal.** From a game's feedback list, entry 36. The game marked things for its own shaders with three instance flag
bits the engine happened not to use, and nothing said the engine never would.

**Built (review).**
- `FLAG_USER_0`, `FLAG_USER_1` and `FLAG_USER_2` (512, 1024 and 2048, the bits the game uses) are the game's. The
  engine never sets or reads them. Twelve bits fit a static instance's packed record, and 64, 128 and 256 stay free
  for the engine.
- They are set when a thing is made: `user_flags` on `CharacterDesc`, `CrowdDesc`, `SkinnedCharacter`,
  `CrowdCharacter`, `FoliageTypeDraw` and `SceneOptions`, and `InstanceDesc::flags`. Later,
  `GpuScene::set_user_flags`, `Characters::set_user_flags` and `Crowds::set_user_flags` change them and nothing else.
- The same bits on a material, with `GpuScene::set_material_user_flags`, mark everything that wears it.
- In WGSL, `user_flags(slot)` gives an instance's bits and its material's together, beside `INSTANCE_USER_0` to
  `INSTANCE_USER_2`. They are in `USER_FLAGS_WGSL`, not `SCENE_WGSL`, so no material's shader changed and cooked
  materials stay valid.

**Limits.** Terrain, ground cover, impostors and far proxies write no instance id, so a full-screen pass finds no flags
there. Translucent things write none either, so it finds the flags of what is behind them. A material's flags are set
on the scene, not in a material file.

**For a game that updates.** One that builds any of the six types field by field, without `..new()`, must add
`user_flags`. `BuildContext` gained a public `read` field.

**Tests.** `the_games_flags_are_the_engines_nowhere_and_leave_its_own_alone` and
`scene_wgsl_flags_match_the_rust_constants` (`euc_renderer`),
`a_character_carries_the_games_flags_on_every_part` and `an_ecs_crowd_members_fade_flags_follow_its_component`
(`euc_char_render`), and `tests/graded.rs` in `euc_post`, whose shader reads them.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-10-ruling.md`.

**Spec.** [renderer.md](../../modules/rendering/renderer.md).

### REND-70 A graph says how big a window's picture is

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | REND-01 | review |

**Goal.** From a game's feedback list, entry 34. `texture_desc(OUTPUT)` gave a size offscreen and `None` in a window,
so a feature that worked in every screenshot drew nothing in the real game.

**Built (review).** `RenderGraph::texture_desc` and `PassBuilder::texture_desc` describe a texture from outside the
graph too: its size, format, mips and layers. `RenderGraph::alias_texture` gives a texture a second name in its view
(POST-42 uses it).

**Tests.** `a_feature_changes_the_finished_picture_in_a_window_and_offscreen` (`euc_post`) draws the same frames into a
picture the test owns, handed over as a window's is, and offscreen, and compares them. No test opens a real window.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-10-ruling.md`.

**Spec.** [renderer.md](../../modules/rendering/renderer.md).
