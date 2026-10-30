# Renderer build spec (`euc_renderer`)

| | |
|---|---|
| Module spec | [rendering/renderer.md](../../modules/rendering/renderer.md) |
| Crates | `euc_renderer` (L3); `euc_renderer_vt` is specified, not built |
| Level now | v1 partial: render graph, GPU scene, deferred path, pixel canvas |
| Next level | v1 complete (M1 and P3a), v2 for the streaming world (P4), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 9,958 lines, 48 tests. `graph.rs` (ordering, culling, hazards, transient aliasing, split barriers,
  heap limit), `view.rs` (reverse-Z, `ViewUniforms`), `scene.rs` (`GpuScene` with delta uploads),
  `mesh.rs` (`MeshPool`, discrete LODs), `feature.rs` (`RenderFeature` with `uses` and
  `order_features`), `deferred.rs`, `canvas.rs` (`Canvas2dFeature`, `BitmapFont`), `preview.rs`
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
- Forward lighting v2 (LGT-14, review): `forward_light.rs`, the forward-lighting contract
  (six `forward.*` graph names, `ForwardViewLight`, `ForwardLocalLight`, group 2 bindings 2..=9,
  `ForwardLightReads` with fallbacks from `GpuScene::forward_bindings`) and its CPU twin.
- GPU scene deltas fill the RHI staging ring in place (`Device::write_buffer_with`); `FrameReport::staging`
  carries the ring's stats (RHI-06).
- The `visbuffer` pipeline (REND-06, review): `visbuffer.rs` with `VisBufferFeature`, the id raster,
  GPU tile classification and the default material's resolve; `classify_tiles` is its CPU twin.
  A feature that creates `vis.ids` produces the ids instead, and the renderer classifies them;
  geometry's culling does, with culled instances and meshlets (GEOM-13, review).
- Two-sided default materials (REND-16, review): `DRAW_BINS` is 8, bins 4 to 7 cull nothing,
  and default translucent two-sided materials draw their back faces first.
- **Missing:** `forward3d`, a translucency queue across features, async compute, compact static instances, virtual texturing,
  remaining debug views, the `render.*` agent surface, tangents on skinned vertices, the game
  client handing the renderer the kernel's job pool. Settings: 12 keys, 5 live.

## Work packages

### REND-01 Use `euc_math` matrices

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | MATH-01 | review |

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

### REND-02 Record passes in parallel

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | KERN-03 | review |

**Goal.** Independent passes record into separate command lists on kernel jobs and submit in graph
order, cutting render-thread CPU time on scenes with many passes.

**Read first.** `src/graph.rs` execution; `euc_rhi::CommandList`; KERN-03 `scope`.

**Tests.** `parallel_record_matches_serial` (byte-identical capture of a 12-pass test graph);
`record_order_is_graph_order`.

**Settings.** A `r.graph.parallel_record` toggle (add it to `renderer.settings.ron`, live).

**Done when.** `cargo test -p euc_renderer`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Submission order never depends on job timing.

### REND-03 Extract into an owned render world

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | ECS-03 | review |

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

### REND-05 Tangents on skinned vertices

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | review |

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
- Person check: approval into `goldens` (a protected area; `qa-lead` owns it) of the character
  golden with a normal map that Tests asks for. The golden does not exist yet and cannot until
  character rendering's draw uses normal maps; making it is agent work, and approving it is this
  check. Under Ollie's delegation, a delegated reviewer can give the approval. Passing is a recorded
  approval naming the golden.

### REND-06 Visibility buffer and material binning

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | XL | REND-03, GEOM-02, MAT-03, REND-13 | review |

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

### REND-07 Translucency and the forward pass

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | REND-13 | review |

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

### REND-08 Debug views, graph dump and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | DIAG-05 | review |

**Goal.** Remaining debug views (wireframe, mip level, GPU timings overlay), a graph dump, and
`render.*` tools (capture a view, list passes and timings, set a debug view) with contract tests.

**Done when.** `cargo test -p euc_renderer -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Tools are read-only except debug view selection.

**Implementer notes.** Non-blocking timings needed `Device::read_timestamps_async` in `euc_rhi`, a protected path. The graph dump lists barriers per pass, not as one top-level list. `r.debug_view` stays without `live: true`: the renderer takes `DebugView` from code and the agent tool, not from settings. While pass timing is on, frames record on one encoder and parallel recording is skipped. After review: `read_timestamps_async` takes `(pool, first, count)` like the blocking read and returns nanoseconds through `TimestampReadback`, with one tick decoder in `euc_rhi`; the renderer keeps one timestamp pool across frames and frees it on drop; the `render_*` tools cache the adapter's caps for the debug view tools and make a device per rendering call, since `Renderer` and `GpuScene` do not free their GPU resources on drop (a follow-up for a later WP).

### REND-04 Virtual texturing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | REND-06, IO-02 | todo |

**Scope.** `euc_renderer_vt`: feedback pass, page table, physical atlas, streaming through `euc_io`,
for terrain and mip streaming. Gate: the drive test.

**Spec.** Task slicing step 12.

### REND-09 Async compute scheduling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-11 | todo |

**Scope.** The graph assigns compute passes to the async queue on native backends with cross-queue
barriers. Gate: GPU time at least 8% lower on the benchmark.

**Spec.** Task slicing step 9.

### REND-10 Compact static instances and origin rebasing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MATH-06 | todo |

**Scope.** A compact layout for static instances and renderer-side handling of world partition's
`OriginShift`. Gate: precision tests.

**Spec.** Task slicing step 11.

### REND-11 Topology cache

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-06 | todo |

**Scope.** Compile the graph once per topology and reuse it while only parameters change. Gate:
compile budgets.

**Spec.** Task slicing step 13.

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

### REND-14 Translucency queue

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REND-07 | todo |

**Scope.** `renderer.translucency` becomes a queue that orders translucent work across features per
object: modules submit sortable items with sort keys (VFX per emitter, water, hair), with fixed
layers around it (water and refraction before, the low-resolution composite after). OIT and
low-resolution translucency (VFX-13) plug into the queue. Fixes glass always drawing before
particles. Decided in `reviews/rend07-scope-decisions.md` item 4.

**Spec.** Renderer spec, translucency; `reviews/rend07-translucency-forward.md` planning note 4.

### REND-15 Extended G-buffer target

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-02 | todo |

**Scope.** `gbuffer.extended` holds a model's `extra_gbuffer_bytes` (0..=8; `Rg32Uint` or
`Rgba8Uint`, the WP decides). It is created only when a registered model needs it and one of its
materials is resident, never cleared; pipelines without extra bytes write it with mask 0, and
lighting reads it only for ids that declare extra bytes. Model id 15 means "the real id is here".
The WP solves the 32 B/sample colour attachment floor one of three ways: require adapters that
report more bytes per sample, with each model's thin encoding as its fallback; write the target
from a compute visibility-buffer resolve as a storage texture, outside the attachment limit; or
repack the thin G-buffer toward the spec's denser layout. MAT-11 and CHAR-10 depend on it; CHAR-03
only if eyes need a separate iris normal, CHAR-11 only if cloth is anisotropic.

**Spec.** Renderer spec, Data formats (thin G-buffer); `reviews/char02-skin-gbuffer-decision.md`,
Follow-up WP.

### REND-16 Two-sided default materials

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | REND-13 | review |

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

### REND-17 Render interpolation of ticked transforms

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | KERN-07 | todo |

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

### REND-18 Canvas at its own resolution and quad transforms

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | KERN-17 | doing |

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

### REND-19 Canvas blend modes, ink layers and grade

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | REND-18 | todo |

**Scope.** Per-quad blend modes (alpha, additive, multiply) for glows, flashes and darkening; ink
layers: stamps (any texture, transformed by REND-18's quad transform, such as a built-in disc or a
baked shadow sheet) max-composited into a canvas-sized coverage mask and then drawn once in an ink
colour at a chosen point in the draw order, so overlapping shadows never darken twice; a built-in
soft disc texture; and a canvas grade (multiply and add) applied before the quads marked as HUD.
Adds `Multiply` and `Max` to `euc_rhi::BlendMode` (the RHI's protected area: its review signs that
part off). Replaces the per-frame CPU work a 2D game does today for shadows and its tint-based
grade.

**Spec.** The renderer spec's pixel canvas section. Background (optional, outside this
repository): 2D notes 10, 11 and 12.

### REND-20 Canvas lighting: ambient, 2D lights and emissive masks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | L | REND-19 | todo |

**Scope.** A light buffer at canvas resolution: an ambient colour plus point lights (position,
radius, colour, falloff) and emissive-mask quads added into it, multiplied with the canvas's lit
quads; unlit quads (HUD, text) draw after. A sprite takes an optional emissive mask beside its
colour texture. Pixel snapped, nearest, no normal maps in this WP. Replaces the per-frame CPU work
a 2D game does today for night lighting (walking on-screen sprite pixels).

**Spec.** The renderer spec's pixel canvas section. Background (optional, outside this
repository): 2D notes 11 and 12.

### REND-21 Palette-animated canvas textures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | REND-18 | todo |

**Scope.** A canvas texture whose texels are indices into a small palette texture the game
animates (palette cycling), so water, lights and signs shimmer by updating a 256-entry palette
instead of uploading a full-view texture each frame. Replaces the per-frame CPU work a 2D game does
today for water shimmer (a full-view overlay upload). Custom canvas shaders stay out of scope.

**Spec.** The renderer spec's pixel canvas section. Background (optional, outside this
repository): 2D note 11.

### REND-22 Sprite sheets and a built-in debug font

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | REND-18 | todo |

**Goal.** A sprite sheet type picks a facing and a frame and knows each frame's opaque bounds, and
a built-in debug font prints text on the canvas with no font file.

**Read first.** `euc_renderer/src/canvas.rs` after REND-18 (`CanvasQuad`, `BitmapFont`,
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

## Module rules for implementers

1. No feature names another; shared resources go through `uses`.
2. Everything after extraction reads the render world, never the ECS.
3. Goldens on the software driver are the regression gate; a golden changes only with a reason in
   the PR.
4. Game code reaches the renderer through features and handles, never its internals.
