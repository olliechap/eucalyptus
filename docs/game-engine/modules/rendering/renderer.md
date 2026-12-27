# Renderer (`euc_renderer`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-25 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | rendering |
| Layer | L3 World and systems |
| Crate(s) | `euc_renderer` (render graph, views, GPU scene, frame orchestration), `euc_renderer_vt` (virtual texturing sub-crate) |
| Depends on | [runtime-kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [ecs](../core/ecs.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md), [platform](../core/platform.md), [asset-database](../assets/asset-database.md), [io-streaming](../assets/io-streaming.md), [asset-pipeline](../assets/asset-pipeline.md) (processor registration only; the cooked records through `euc_asset_format`, APIPE-21), [rhi](rhi.md), [world-partition](../world/world-partition.md) (peer: `OriginShift`, `CellId`, `StreamingSource`) |
| Used by | [geometry](geometry.md), [materials-shaders](materials-shaders.md), [character-rendering](character-rendering.md), [lighting-gi](lighting-gi.md), [environment](environment.md), [post-upscaling](post-upscaling.md), [vfx](vfx.md) (`euc_vfx`, and `euc_vfx_canvas` through the canvas's quads), [terrain-foliage](../world/terrain-foliage.md), [ui-runtime](../gameplay/ui-runtime.md), editor-shell (studio), world-editor (studio), [verification](../ai-tooling/verification.md) |
| Phase first needed | P1 (stub 2D), v1 render graph by P2, v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `RenderGraph` takes passes at named insertion points, per view. It orders them by their reads and writes, culls passes nothing uses, versions resources and reports hazards, aliases transient textures with disjoint lifetimes (with an `AliasReport`), computes per-pass barrier lists with split halves, enforces `r.graph.transient_heap_mb`, imports textures and buffers, keeps per-view history pairs, and records everything into one RHI encoder. `View` covers main, shadow, capture and editor views with reverse-Z matrices (`euc_math::Mat4`; `euc_renderer::math` adds the reverse-Z projections with an optional far plane, the view and instance matrices, `look_rotation` and the `Mat4Ext` helpers for GPU rows, bytes and frustum planes) and a 512-byte `ViewUniforms` block; positions are measured from a scene origin the renderer moves to the main camera. `GpuScene` keeps transforms, previous transforms, bounds, geometry, material, flags and joint palettes in storage buffers and uploads only changed instances in coalesced ranges, up to `r.max_instances`. Instances carry `FLAG_NO_DECALS` (instance bit 4) and materials `MATERIAL_FLAG_NO_DECALS` and `MATERIAL_FLAG_NO_DECAL_NORMALS` (material bits 8 and 16), published to shaders as `SCENE_WGSL`'s `INSTANCE_NO_DECALS`, `MATERIAL_NO_DECALS` and `MATERIAL_NO_DECAL_NORMALS`, which materials' decals read (MAT-07). `GpuScene::transform` returns an instance's world matrix, `bounds` its world sphere and `material_of` its material, for features that cull on the CPU. `GpuScene::set_overrides` gives one instance a tint and an emitted colour (`InstanceOverrides`, binding 8 of the scene group; the tint's alpha multiplies a translucent surface's opacity), and `remove_material` frees a material entry for reuse once no instance draws with it (MAT-04). `MeshPool` stores static and skinned meshes from plain `MeshData` with a first-fit suballocator and groups them into discrete LODs. A static vertex is 56 bytes: position, normal, UV, a tangent with the bitangent sign in `w` in glTF's convention, and a second UV set; a skinned vertex is 80 bytes: position, normal, UV, joints, weights, the second UV set (MAT-02), then a tangent that skins with the normal, so a skinned mesh's normal maps use its own frame (REND-05). A mesh without a second UV set stores a copy of the first. A mesh without tangents stores zeros, so older mesh data still loads. A mirroring instance transform flips the sign. Mirrored instances (REND-13): `GpuScene` sets `FLAG_MIRRORED` (instance bit 8, `SCENE_WGSL`'s `INSTANCE_MIRRORED` and `instance_mirrored`) whenever an instance's scale has a negative product, on spawn and on every transform change; `spawn` and `set_flags` cannot set it, and `GpuScene::is_mirrored` reads it. `DRAW_BINS` is 8: static and skinned (`bin_of`, `bin_is_skinned`, `bin_is_mirrored`), each upright and mirrored, each one-sided and two-sided (bins 4 to 7, `bin_is_two_sided`, REND-16). The mirrored bins draw with clockwise front faces (`bin_front_face`; `BinPipelines` holds one pipeline per bin), so a mirrored instance shows its outer faces and `front_facing` is right for two-sided materials; the two-sided bins cull nothing (`bin_cull`), so a default material with `MATERIAL_FLAG_TWO_SIDED` draws its back faces with the normal turned to the viewer. Pipelines that cull nothing share one pipeline across windings (`any_winding`), and pipelines that depend only on winding share one across sides (`either_side`, over the first `WINDING_BINS`), so the cooked PSO list does not grow. `renderer.direct_draws` and geometry's cull put an instance in a two-sided bin from its material's uploaded flags. `renderer.direct_draws` adds `draws.mirrored` and `draws.two_sided` counters. `RenderFeature` lets a crate add passes, extract from the ECS world, find resources by name and read settings. `Renderer::extract` clears the owned `RenderWorld` and runs each feature's `extract(world, out)`, the only hook that sees the `World`; features put owned records in typed slots (`insert`, `get`), and `prepare` and `build` read them from `PrepareContext::render_world` and `BuildContext::render_world`, so the `World` may change or be dropped before `render`. A frame rendered without an extract reuses the last one's records. `RenderFeature::update_scene` runs before the GPU scene upload with the scene and the render world, so a feature can spawn or change instances for what it extracted and have them draw that frame. The old `extract_to_scene` hook stays, deprecated, for one release (REND-03). A feature declares the graph resources it shares with other features through `RenderFeature::uses`: a `ResourceUse` names an insertion point, a resource and a `UseKind` (`Create`, `Fallback`, `Write`, `Modify` or `Read`). `order_features` sorts features so that at one point and resource a fallback builds before a write, a write before a modify and a modify before a read, and a feature that creates a resource builds before every use of it. The renderer keeps its features in that order, so they can be added in any order; features that share nothing keep the order they were added in. `add_feature` refuses a feature whose uses contradict the others with `RenderError::FeatureOrder`, naming both features and the resource. No feature names another. Built-in features: CPU direct draws (one instanced indirect draw per mesh), the deferred path (thin G-buffer, one directional light and ambient into HDR, ACES tonemap), shadow depth for shadow views, sprites, and debug views (albedo, normals, roughness and metal, depth, motion vectors, emissive, instance, LOD and material IDs, overdraw, material occlusion) selected by `DebugView` or `r.debug_view`. The renderer no longer imports `euc_post` or `euc_materials`. With a job pool (`Renderer::set_jobs`) and `r.graph.parallel_record` on, `CompiledGraph::execute_parallel` cuts the executed passes into about one run per worker plus one, records each run into its own command list on a kernel job, and submits the lists in graph order, so the order never depends on which job finishes first; a split barrier whose halves land in different lists becomes one full barrier at its end. `FrameReport::command_lists` counts the lists. The game client does not hand the renderer the kernel's pool yet, so games record on one thread (REND-02). `upload_cooked_texture` (`texture.rs`, APIPE-01) uploads a cooked texture's (`euc_asset_format::CookedTexture`, APIPE-21) mips in their own format (BC7, BC5, RGBA16F, RGBA8) and decodes to RGBA8 on the CPU only when the adapter lacks BC support or the size is not whole blocks; `UploadedTexture` says which, and whether a BC5 map needs its Z rebuilt. `Renderer::capture` reads a view back headless, and `Renderer::start_capture` starts the same read without waiting, as a page needs (RHI-35); `GpuScene::start_read_instances` does the same for the instance readback. The CPU `draw_mesh` preview the studio uses is unchanged. `PrepareContext::views` gives a feature the frame's views, as passed in, before render scale and jitter, for once-per-frame work over every view such as skipping characters no view sees (CHAR-05). `PrepareContext` and `BuildContext` carry `paper_white_nits`: post's `r.post.paper_white` on a float (scRGB) output and `None` on an SDR one (`Renderer::paper_white_nits`), which the UI draws its white at (UI-08). GPU scene deltas fill the RHI staging ring in place (`Device::write_buffer_with`), and `FrameReport::staging` carries the ring's stats (RHI-06). When culling creates the late draw lists (`LATE_DRAW_ARGS`, `LATE_DRAW_COUNTS`, `LATE_DRAW_VISIBLE`, laid out like the first ones), `renderer.gbuffer_late` draws them over the G-buffer at `MaterialResolve`, before material features; without them it declares nothing and is culled (GEOM-03's two-pass occlusion). `PassBuilder::latest` gives a handle captured at build time, such as a history texture's `current`, at the version earlier passes left it. `r.pipeline` (`forward2d`, `deferred`, `visbuffer`), `r.max_instances` and `r.graph.transient_heap_mb` are live.

**Done (pixel canvas).** `Canvas2dFeature` and its `Canvas2d` handle (`canvas/`) draw 2D games on the `forward2d` pipeline, where they replace the sprite feature. A game uploads RGBA textures once (`add_texture`, `update_texture`, `remove_texture`) and submits a `CanvasFrame` each frame: quads cut from those textures, placed in canvas pixels at a fixed logical resolution (such as 160 by 144), with flips and linear tints, drawn in order in one pass batched by texture. `CanvasScale` fits the canvas to the window by whole pixels with borders (`Integer`, the default), by aspect (`Fit`) or stretched; `canvas_viewport` is the CPU reference. Sampling is nearest, so pixel art stays sharp. The canvas writes the whole output at the UI point, so the UI still draws on top. `BitmapFont` lays text out as quads from a grid of fixed-size glyphs, with the `euc_math::GlyphGrid` layout the UI's bitmap fonts share. A GPU test checks scaled pixels, borders and transparency. The canvas can also draw over a 3D world: `Canvas2dFeature::over_world` declares a `Modify` of the output instead of a `Write`, so it loads what post wrote. **Overlay insertion point (REND-23, done).** Every canvas pass and the canvas's use of the output are at `InsertionPoint::Overlay`, between `Post` and `Ui`, so the canvas draws after post and under the UI whatever order the features are added in, and neither names the other. The client tests `a_client_with_both_draws_the_canvas_over_the_world_or_instead_of_it` and `canvas_overlay_survives_recovery_over_the_world` check the executed pass order, and `the_canvas_draws_under_the_ui_whatever_order_they_are_added` adds a UI stand-in before and after the canvas, as a full frame and over a world. A frame marked `CanvasFrame::overlay` (`over_world()`) loads the output and draws only its quads, with no background and no borders; a frame that is not an overlay still covers the world, so one game switches between a 2D view and a 3D view with 2D text boxes and menus on top. `GpuScene::set_geometry` swaps an instance's geometry in place, as an animated figure swaps meshes per frame. The `Canvas2d` handle keeps a CPU copy of each live texture (RAM equal to the textures' size, freed by `remove_texture`; an add or update moves the game's buffer, with no copy), so the canvas survives a device loss: `Canvas2dFeature::with_canvas` and `over_world_with` draw through an existing handle and `Canvas2d::reupload_all` queues every live texture again (KERN-17, done). Recovery uploads every live texture in one frame, which stalls in proportion to their bytes; it is a rare event. Possible follow-ups: a per-texture opt-out of the copy for textures the game sends every frame, reloading from disk on `take_device_lost` instead, and reporting the bytes held. **Canvas at its own resolution (REND-18, done).** The quads draw into a canvas-sized graph transient (`renderer.canvas2d.target`, in the output's format), and a second pass (`renderer.canvas2d.scale`) draws it to the output by `CanvasScale` with nearest sampling and clears the borders, so a rotated or squashed quad stays on the canvas's pixel grid. `canvas_viewport` stays the CPU reference for that pass. A full frame's target starts from the border colour and draws its background and quads with straight alpha, so at integer scale axis-aligned quads at integer positions and integer size ratios capture as they did when the quads drew straight into the output. An overlay frame draws into a transparent target with premultiplied alpha and composites with `BlendMode::Premultiplied`, with no borders. `CanvasQuad` carries a 2x2 `transform` (column-major) applied about a `pivot` in pixels from its top-left (its centre by default; `sized` moves it to the new centre), built with `rotated` (radians from +x toward +y, so clockwise as seen), `scaled`, `transformed` and `pivoted`; corners are computed on the CPU, and the identity gives the old corners exactly. `window_to_canvas` maps the cursor to a canvas pixel (`None` in the borders) and `canvas_to_window` maps back. The target is a transient, so a device loss rebuilds it with the graph. Quads are clipped to the canvas rectangle: a quad past the canvas's edge no longer reaches the borders, or the world outside the viewport on an overlay frame. The canvas's size must fit the device's largest 2D texture, since the target is one texture. **Sprite sheets and the debug font (REND-22, done).** REND-22's `SpriteSheet` (`canvas/sheet.rs`) held frames of one size in a canvas texture: `directions` rows per clip (1, 2, 4, 8 or 16), frames along each row, clips stacked down the texture; since REND-24 that grid is `new`, one constructor over the frame table below. `new` checks that the frame divides the texture, that the rows are whole clips and that the grid has at most `MAX_GRID_FRAMES` (2²⁰) frames before it builds the table; `with_bounds` scans the RGBA for each frame's opaque bounds (alpha above 0), which `opaque_bounds` returns from the frame's top-left; `quad` places a frame's `anchor` pixel (the feet) on a canvas pixel and turns about it; `direction_for` picks the row nearest a heading, with rows splitting the circle evenly and centred on their angles. `DirectionOrder` gives row 0's angle and whether rows turn clockwise as seen, in the 2D convention (radians from +x toward +y, y down); `DOWN_CCW` (S, SE, E, NE, N, NW, W, SW) is the one named order. **Frame table (REND-24, done).** The sheet is a table: `SheetFrame`s (a rect in the texture and an anchor each) and `SheetClip`s (a name and one run of frame indices per direction index, every run in a clip the same length). `from_table` builds any packed layout and `new` is the grid's constructor over it, with unnamed clips; the fields are private, read through `texture`, `directions`, `order`, `clips`, `clip_named`, `frame_count`, `frame_index`, `frames` and `clip_table`, and `with_texture` swaps the texture for a recoloured copy. Rects must lie inside the texture, anchors stay within `MAX_SHEET_ANCHOR` (2²⁴), and `with_bounds` scans each distinct rect once and refuses rects whose areas sum past `MAX_BOUNDS_COVERAGE` (4) times the texels. `opaque_bounds` is `None` for a frame past its run, while `quad` clamps to the run's last frame. `SpriteSheet::from_ir` (APIPE-17, done) builds a sheet from the cooked `SpriteSheetIr` (`euc_asset_format`, APIPE-21), a grid through `new` and a packed table through `from_table` (APIPE-20, done), after the record's own `check`. It names the clips from the IR, uploads the texture and runs `with_bounds`, removing the texture again if that fails. The table check itself (`check_sheet_table`) lives in `euc_asset_format` with the record, and `check_table` calls it; `SheetFrame`, `SheetClip` and `MAX_SHEET_ANCHOR` live there too and are re-exported here. APIPE-20 keeps a packed Aseprite layout through `from_table` instead of regridding it. `BitmapFont::debug` (`canvas/font.rs`) uploads the built-in 8x8 ASCII face, space to `~`, from `font8x8`'s public-domain basic table (the crate is MIT, reached only from `euc_renderer`, which `deny.toml` enforces): 95 glyphs in one 128x48 texture, 16 to a row, white ink to tint. **Blend modes, ink layers and grade (REND-19, done).** A `CanvasQuad` takes a `CanvasBlend`: `Alpha` (the default), `Additive` (glows and flashes) or `Multiply` (darkening); batches break on texture and blend, and a frame of only `Alpha` quads records the batches it did before. An `InkLayer` (`CanvasFrame::ink` or `inks`) max-composites its stamps (any texture, with the quad transform) into a canvas-sized coverage mask, then draws once in its colour at its index in the quad order, so overlapping shadows darken once; a frame draws at most `MAX_INK_LAYERS` (8), and layers past it are skipped with one log line. `CanvasFrame::begin_hud` (`hud_from`) marks the HUD quads, which draw after `CanvasGrade` (a multiply, then an add, in linear RGB; the identity adds no draw). `Canvas2d::soft_disc` adds the built-in 32x32 soft disc (`soft_disc_rgba`) as an ordinary texture, once. `CanvasBlend` derives `Serialize`, `Deserialize` and `Reflect`, so data such as a canvas particle kind can carry it (VFX-19, done). The frame order and the overlay rules are in [Pixel canvas](#pixel-canvas). **Canvas lighting (REND-20, done).** `CanvasFrame::lighting` (`CanvasLighting`: an ambient colour and `CanvasLight`s, each with a centre snapped to its pixel's centre, a radius, a linear colour, a `falloff` exponent (2 by default) and optional `bands` for a posterised look) multiplies the quads before the HUD by a canvas-sized `Rgba16Float` light buffer (`renderer.canvas2d.light`). `CanvasQuad::with_emissive` names a mask beside the colour texture that adds light under the quad. `light_at` is the CPU reference for the buffer before masks. A frame without lighting adds no pass and no draw. Tests: `light_at_falls_off_and_bands`, `lights_snap_to_pixel_centres`, `lit_canvas_matches_light_at`, `emissive_mask_lights_its_pixels`, `hud_draws_unlit`, `no_lighting_adds_no_pass`, `overlay_lighting_keeps_the_world`, `hud_and_mismatched_masks_are_ignored`. `lighting_survives_device_loss` sits beside REND-18's recovery test in `euc_client`. **Tick interpolation for 2D entities (REND-29, done).** `canvas/interp.rs`: `Pose2d`, `TickPose2d` (record, set, snap, shift, `drawn(alpha)`, exact at the endpoints), `TickRecorder2d` for every `TickPose2d` component of an ECS world, and `TickAlphaHold`, physics' pause rule for a client without physics; see [Pixel canvas](#pixel-canvas). At a 60 Hz tick and 240 frames a second a sprite moving four pixels a tick is drawn one pixel further every frame (`a_sprite_at_constant_speed_is_drawn_evenly_spaced`), and alpha 1 draws the current pose's quad exactly (`alpha_one_draws_todays_pixels`). Nothing in the engine calls it yet; a 2D game adopts it in its loop. **Palette-animated textures (REND-21, done).** `Canvas2d::add_palette` keeps up to `PALETTE_ENTRIES` (256) sRGB colours as a 256x1 texture, padded with transparent entries, so indices past a palette's length draw nothing; index 255 reads the last entry. A `src` that reaches past its texture reads the edge texel, as the RGBA path's clamp-to-edge sampler does. `add_indexed_texture` adds an `R8Unorm` texture of indices drawn with a palette, and `CanvasQuad::with_palette` draws it with another one. `update_palette` writes 1 KB into the existing palette texture and never re-uploads a texture. `cycle_palette` rotates a range of colours. `remove_palette` frees a palette; quads still drawn with it are skipped. Indexed quads have their own pipeline per blend, which reads the index and the palette with `textureLoad`, so they are nearest by construction and a turned quad stays on the grid. The shader takes the texel from the UV, which the CPU insets inside the quad's `src`, and clamps it to the texture, not to `src`; the vertex layout is unchanged. Batches break on texture, palette and blend. Ink stamps and emissive masks read RGBA textures only and skip an indexed one. The handle keeps palettes and indices beside the texture copies, so `reupload_all` restores them. Tests: `cycle_palette_rotates_a_range`, `palettes_and_indexed_textures_are_checked`, `palette_update_queues_one_small_write`, `batches_break_on_palette`, `reupload_restores_palettes_and_indexed_textures`, `stamps_and_masks_skip_indexed_textures`, and GPU `indexed_texture_draws_its_palette`, `palette_update_changes_the_next_frame`, `quad_palette_overrides_the_textures_own`, `rotated_indexed_quad_stays_on_the_grid`, `indexed_quads_blend_like_rgba`, `indices_past_the_palette_are_transparent`, `turned_atlas_frames_never_show_their_neighbour`, `indexed_src_past_the_texture_reads_the_edge`; `palettes_survive_device_loss` sits beside REND-20's recovery test in `euc_client`.

**Done (render scale, POST-03).** A view has a render size and an output size. Before it asks for jitter, the renderer asks each feature `RenderFeature::render_scale` (main and editor views only; the first finite answer above 0 wins, at most 1), and for the frame `View::width`/`height` become the render size from `scaled_size` (rounded per axis, at least 1) while `output_width`/`output_height` keep the view's own size. So everything that draws the scene (G-buffer, lighting, VFX, culling, the exposure histogram) runs at the render size with no change, and only output-side code reads `output_size()`: the output texture, the fallback tonemap, the canvas and the UI. `aspect()` uses the output size, so rounding never distorts the image and a scale change is not camera motion. `ViewUniforms` gains `output` (output size and the render-to-output ratio). The renderer never reads `r.post.scale`; post answers the hook. The geometry debug views (`GeometryDebugFeature`) skip a scaled view, since they draw into the output against the G-buffer depth. For dynamic resolution (POST-05, done) a feature can ask for the whole frame's GPU time (`RenderFeature::wants_gpu_frame_time`, or `Renderer::set_frame_timing`): the renderer then submits one command list with a timestamp before the frame's lists and one after them, reads both back without blocking, and hands the newest finished frame's time to every feature as `PrepareContext::gpu_frame` (`GpuFrameTime`; `Renderer::gpu_frame_time`, `wait_gpu_frame_time` for tests). Unlike pass timing it keeps parallel recording. Test: `frame_timing_measures_the_whole_frame_a_feature_asks_for`. Tests: `render_scale_sizes_scene_textures_and_keeps_the_output`, `no_answer_renders_native`, `fallback_tonemap_covers_the_output_at_any_scale`, `canvas_lays_out_at_the_output_size`, `scaled_size_rounds_per_axis_and_never_reaches_zero` and `render_scale_keeps_the_projection`.

**Done (visibility-buffer contract, MAT-03, done).** `euc_renderer::vis` holds the contract the visibility-buffer passes share: the graph names `vis.ids`, `vis.clusters`, `material.bins` and `material.tiles`; the 32-bit id `((cluster + 1) << 7) | triangle`, 0 for empty; 16-byte cluster records and `clusters_of` (128-triangle runs of a mesh range); 16-byte material bins (non-indexed indirect draws of tile quads) and 8 × 8 tiles packed `x | y << 16`; and the two group 2 layouts. `VIS_FETCH_WGSL` fetches records, vertices and indices and reconstructs perspective-correct barycentrics and their screen gradients by 2D homogeneous rasterisation, right for triangles that cross the camera plane; `vis::barycentrics` is its CPU twin, term for term. `VIS_RESOLVE_WGSL` reads the id texture and the tile list. The static and skinned vertex pools and the index pool bind as storage. `MATERIAL_FLAG_RESOLVED` and `MATERIAL_FLAG_TWO_SIDED` mark materials a feature resolves and two-sided ones, for id rasters. The `test-scene` feature (never in a shipping build) holds the shared test scene of the visibility-buffer work (`test_scene::SharedScene`), which MAT-03's tests use and REND-06 and GEOM-02 test against. Geometry's meshlet cull draws the id raster for meshes with meshlets (GEOM-02).

**Done (visibility buffer and material binning, REND-06, done).** `r.pipeline = visbuffer` (`PipelineKind::VisBuffer`) starts the deferred features plus `VisBufferFeature` (`visbuffer.rs`). Per view it builds cluster records for every visible instance whose material an id raster draws (`id_raster_draws`: not translucent, and a default material or one a feature resolves this frame), grouped one-sided, mirrored and two-sided (`raster_clusters`). `renderer.vis_raster` draws them into `vis.ids` and `gbuffer.depth` at `MaterialClassify`, after every pass that draws into the G-buffer at `VisibilityBuffer`, so characters' depth hides what is behind them and no resolve writes over them. `renderer.vis_classify` bins every 8 × 8 tile once per material with a pixel in it, in three compute dispatches (count with a per-tile dedupe in workgroup memory, a prefix sum, write); bin `material_slots` holds the tiles with any pixel of a default material. `renderer.vis_resolve` draws that bin's tiles first at `MaterialResolve` and writes the default material's G-buffer texel from the barycentrics with `GBUFFER_PIXEL_WGSL`, the same text the raster's fragment shader uses, so the two paths agree within rounding on the shared test scene (bins are indexed by `MaterialId` up to `GpuScene::material_slots`, so a removed material leaves a hole, not a shift); materials resolve their own bins (MAT-03), and the material feature turns its resolve on while the pipeline runs. The deferred G-buffer pass only clears then and draws nothing late; shadow views and the debug redraws keep the draw lists. `classify_tiles` is the CPU twin of the classification. Counters: `clusters`, `clusters.mirrored`, `clusters.two_sided`. Every feature asks `visbuffer_active` before it builds: it is false without compute and indirect draws with a first instance (`DeviceCaps::gpu_driven`), and then the deferred raster draws the scene and the material feature leaves its resolve alone. A feature that declares it creates `vis.ids` (`BuildContext::creates`, from the features' `uses`) builds first and may produce: it draws every instance an id raster draws into `vis.ids` and `vis.clusters` at `MaterialClassify`, before the classification. When the view's graph then holds both, `VisBufferFeature` skips its own records and `renderer.vis_raster` and classifies and resolves the producer's ids (counter `produced`); otherwise its own raster draws (`a_feature_that_declares_the_ids_but_makes_none_leaves_the_raster_on`). Geometry's `CullingFeature` is that producer, with culled instances at their chosen LODs and meshlet survivors, both occlusion passes (GEOM-13); without a producer the id raster draws every instance at LOD 0 without culling, as the client's deferred path does. `visbuffer_classifies_the_ids_another_feature_produces` checks the contract with a producer that draws nothing. The deferred raster honours `MATERIAL_FLAG_TWO_SIDED` on default materials as the id raster does (REND-16), and `two_sided_default_materials_draw_both_faces` checks the two agree on the shared scene with the sign two-sided.

**Done (translucency, REND-07, done).** `TranslucencyFeature` (`renderer.translucency`, `translucency.rs`) modifies `scene.hdr` at `Translucency`, built in after the deferred path, and reads `gbuffer.depth`. Per view it culls the translucent instances against the frustum on the CPU and sorts them back to front by distance, then `InstanceId` (`translucency::order`, never slot order), writes the sorted slots to a per-view list buffer, merges adjacent one-sided draws of the same mesh and pipeline into one instanced draw (`runs`), draws a two-sided material's back faces before its front faces for each instance, default materials included (REND-16: `renderer.translucent.*.back`, culling front faces), and blends premultiplied with a read-only depth test. With no translucent instance it adds no pass. `MATERIAL_FLAG_TRANSLUCENT` (material bit 32, `SCENE_WGSL`'s `MATERIAL_TRANSLUCENT`) marks a translucent material: the G-buffer, depth and shadow pipelines drop its instances before raster (`vs_*_opaque`, `drop_feature_drawn`), and nothing else does; id rasters must skip it too. The feature draws only from `GpuScene::uploaded_material_flags`, the flags on the GPU this frame. A material feature registers `TranslucentDraw`s (`set_translucent_draws`: group 3 and per-bin pipelines, with back-face pipelines for two-sided materials); an instance without one draws with the default translucent pipelines (`renderer.translucent.{static,skinned}[.mirrored]`) from its `MaterialParams` and the default options (lit, alpha, preserve specular). `ForwardLight` is what forward passes are lit by: up to four directional lights (`MAX_FORWARD_DIRECTIONAL`) and the sky's two hemisphere radiances, set in `prepare` (`set_forward_light`; the deferred feature writes `DirectionalLight::forward_light`, lighting then writes its own) and uploaded once per frame to a 176-byte uniform (`forward_light_buffer`) at group 2 binding 2 of `translucent_layout_desc`, whose bindings 3 and up are reserved for forward lighting v2. `FORWARD_LIGHT_WGSL` declares it and `TRANSLUCENT_WGSL` shades a `TranslucentSurface` with it (`translucent_shade`: the deferred BRDF, the sky's irradiance and radiance, the alpha, additive and preserve-specular options); `translucency::twin` is its CPU copy term for term, the goldens' reference. Glass always draws before particles, by feature order. Limits: sun and sky only, unshadowed; no fog, motion or reactive mask; translucent instances cast no shadows; LOD 0; a CPU scan per view. Tests in `tests/translucency.rs`: `glass_over_a_lit_scene_matches_the_cpu_twin`, `translucent_sorted_back_to_front`, `opaque_output_is_unchanged_by_translucent_instances`, `translucency_builds_before_later_translucent_features` `mirrored_and_skinned_translucent_instances_draw` and `two_sided_default_translucent_boxes_draw_their_far_faces_first`, plus unit tests of the order, the runs, the twin and the packing.

**Review (translucency queue, REND-14).** `renderer.translucency` draws a per-view queue that orders translucent work from every feature per object (`translucency.rs`). `BuildContext::translucent` is the view's `TranslucentQueue`: a feature that declares `UseKind::Modify` on `TRANSLUCENT_QUEUE` at `Translucency` builds before the translucency feature (which declares `Read`) and submits `TranslucentItem`s (a layer, `Before`, `Sorted` or `After`; a depth from `SortView::depth`, the squared distance from the eye or, in an orthographic view, the view depth; a tie; an optional batch; a payload) with a `TranslucentSetup` that declares its reads in the queue's pass and returns its `TranslucentRecorder`. The translucency feature submits glass as source 0 (one item per instance, tie the `InstanceId`, batch its draw key when one-sided), orders every item by layer, depth (sorted layer only, far first), tie, source and index (`queue_order`), merges adjacent items of one source with one batch into spans (`queue_spans`; for glass alone exactly REND-07's runs), and records the spans in one pass with `scene.hdr` loaded and `gbuffer.depth` read-only. The queue's order restricted to glass is REND-07's, so glass's image is bit-identical. With no item it adds no pass. The renderer empties the queue before each view's features build and counts what no pass drew (a feature that did not declare the queue, or a shadow view) in `FrameReport::translucent_late`. Counters `translucent.queue_items`, `queue_sources`, `queue_spans`. Particles are a source since VFX-26 (done): a source may also ask, with `submit_ordered`, to be told its spans (their payloads, in draw order) in the queue feature's build, so passes of its own before the queue's can lay out work for them; water and hair submit when they exist; fog on a translucent item is its own shader's (ENV-19, below).

**Review (forward fog, ENV-19).** The forward contract has a fog part at group 2 bindings 10..=12, separate from the lighting part's 2..=9: `forward_fog_layout_entries` (10 the `ForwardFog` uniform, the integrated volume's grid; 11 the volume, a filterable 3D float texture of in-scatter and transmittance to each froxel slice's far side; 12 the renderer's linear clamping sampler), `ForwardFogReads` (declares `forward.fog` and `forward.fog_volume` when the view has them, else binds `ForwardBindings`' fallbacks: a zero uniform and a 1³ volume of (0, 0, 0, 1)) and `FORWARD_FOG_WGSL` (`fwd_fog_at(pixel, view_depth)`, `fwd_fog_apply(premultiplied, position, pixel)`, which returns `(T·c + a·S, a)` and its input unchanged when no fog is published; `forward_light::twin::fog_apply` is the twin). The environment publishes; the translucent layout and glass's group 2 bind it, and `fs_translucent_default` applies it. With no fog the glass image is bit-identical to before (hashed against the previous code on lavapipe).

**Done (participating media, ENV-18).** `media.rs` holds the media contract: a publisher (the environment) imports per view a target on its fog's froxel grid under `media.target` (four `u32` a froxel, fixed point at `MEDIA_FIXED_PER_M` units a metre: extinction and scattering r, g, b) and the grid under `media.grid` (`MediaGrid`, 48 bytes, with the frame's jitter), clears the target at `PreDepth` and reads it at `Lighting`; a writer declares `MediaWrites` (a read and a write of the target, so the graph keeps the clear) at `MaterialResolve` and adds with `MEDIA_WGSL`'s `media_add` at `media_froxel_point`, the fog's sample point (`MediaGrid::froxel_point` is the twin). `media_frame()` loads the grid and view once before any branch. VFX's smoke is the first writer.

**Done (forward lighting v2, LGT-14).** `forward_light.rs` holds the forward-lighting contract: six graph names (`forward.view_light`, `forward.lights`, `forward.froxel_grid`, `forward.froxel_lights`, `forward.probes`, `forward.cascades`), `ForwardViewLight` (432 bytes: the froxel grid's parameters, up to four sun cascades with their filter, and the probe grid, with flags for what is present) and `ForwardLocalLight` (64 bytes, the light record). A feature publishes them per view by importing its resources under those names; the renderer names no feature. Translucent group 2 keeps binding 0 (the visible list) and adds bindings 2..=9 (`forward_light_layout_entries`: the `ForwardLight`, the view light, lights, froxel grid and list, probes, the cascade array and the comparison sampler), with 10 and up reserved. `ForwardLightReads` declares the reads in setup and resolves them in the executor, each to its published resource or to the fallback from `GpuScene::forward_bindings` (zero buffers, an empty one-layer cascade array), so with nothing published every flag is 0 and the shade is v1's. `FORWARD_LIGHT_WGSL` gives `fwd_direct` (directional lights, the first through the cascades, then the froxel's local lights unshadowed, area lights as points), `fwd_ambient_irradiance`, `fwd_ambient_radiance` and `fwd_pixel_of`, which particles can use too. Lit particles (VFX-07) are its second consumer, binding the contract in a vertex stage. `translucent_shade` takes the fragment's position and pixel and lights with them; the `translucent.forward_lit` counter counts views that were published, and `twin::shade_with` is its CPU twin, term for term. Translucent pipelines use 13 storage buffers in the fragment stage. Tests: `forward_view_light_packs_like_the_wgsl`, `forward_local_light_is_64_bytes_in_field_order`, `forward_constants_match_the_wgsl`, `forward_layout_is_bindings_2_to_9`, `twin_froxel_matches_the_resolve_rule`, `twin_cascade_index_and_probe_blend`, `twin_local_light_kinds`, `twin_shade_with_none_is_shade`, `forward_bindings_are_the_fallbacks`, and the GPU tests `published_forward_lighting_matches_the_cpu_twin` and `missing_forward_inputs_fall_back_per_binding`.

**Built (the sun occlusion map in the forward-lighting contract, ENV-26, done).** The lighting part gains binding 16, `forward.sun_occlusion` (`R32Float`, read with `textureLoad`), and `ForwardViewLight` (now 464 bytes) the map's frame (`ForwardSunOcclusion`: centre, extent, direction to the light, fade) under `FORWARD_FLAG_SUN_OCCLUSION`. `fwd_direct` multiplies light 0's cascade visibility by `fwd_sun_occlusion`, lighting's `sun_occlusion` over the forward binding; `fwd_sun_shadow` is unchanged. `ForwardBindings::sun_occlusion` is a 1×1 fallback of 1 and `ForwardLightReads` binds the published map, so every existing forward pass takes it with no source change; with no map every pixel is as before. Every pipeline that includes `FORWARD_LIGHT_WGSL` changes its hash. `twin::sun_occlusion` is the CPU copy.

**Built (the probes' sun shadow in the forward-lighting contract, LGT-23, done).** `forward.probes` documents coefficients 1 to 4's `w` as the probe volume's static shadow channels, and `ForwardViewLight::probe_sun_shadow` packs `FORWARD_FLAG_PROBE_SUN_SHADOW` (16) while the probes are live: coefficient 1's `w` is then directional light 0's visibility past the static casters the cascades leave out under lighting's `r.shadow.method = baked`, and `fwd_direct` multiplies light 0 by `fwd_probe_sun`, its blend over the valid probes (a point up to half a spacing outside the grid takes the nearest probes; 1 without the flag). No binding or layout changes, but every pipeline that includes `FORWARD_LIGHT_WGSL` changes its hash. `twin::probe_sun` is the CPU copy.

**Built (the lighting volume part of the forward-lighting contract, LGT-16, done).** Beside the lighting part, a forward pass can read a lighting feature's coarse lighting volume at group 2 bindings 13..=15 (`forward_volume_layout_entries`: the 32-byte `ForwardVolume` uniform under `forward.volume`, the `Rgba16Float` 2D array under `forward.lighting_volume`, and the renderer's linear clamping sampler, the fog part's `fog_sampler`). `ForwardVolumeReads` declares and resolves the reads, with fallbacks in `ForwardBindings` (a zero uniform, a 4 × 1 two-layer texture of zeros). `FORWARD_VOLUME_WGSL`, after `FORWARD_LIGHT_WGSL`, gives `fwd_volume_irradiance` (diffuse irradiance on a normal: the directional lights, the first times the volume's visibility, plus the volume's L0 and L1) and `fwd_volume_isotropic` (the mean radiance), each the directional lights unshadowed and the forward ambient when nothing is published; `forward_light::twin` has their CPU copies and the exact filter (`volume_sample`). It is opt-in: no existing layout or WGSL changed, the translucent layout stays below binding 13, and the renderer names no feature. Tests: `forward_volume_packs_and_nothing_without_one`, `forward_volume_layout_is_bindings_13_to_15`, `volume_wgsl_declares_the_twin_functions`, `volume_twin_is_exact_for_the_sun_and_l1`, `volume_sample_filters_within_blocks_and_between_layers`; lighting's `tests/volume.rs` runs the reader on the GPU.

**Built (reflection captures in the forward-lighting contract, LGT-17, done).** The lighting part gains bindings 17..=19: `forward.captures`, a view's `CaptureBlock` (uniform, 1,552 bytes: a count and up to `MAX_VIEW_CAPTURES` = 16 `GpuCapture` records, each a position, an oriented box, a blend margin, a cube slot and a last mip), `forward.capture_cubes` (a filterable float cube array) and the renderer's linear, mip-linear, clamping sampler. `CAPTURE_WGSL` (also included by lighting's own passes) holds the records and `refl_capture_weight` and `refl_capture_dir` (the parallax-corrected lookup), and `FORWARD_LIGHT_WGSL` gains `fwd_specular_radiance`, which `translucent_shade` uses for its reflected light: each capture's share in turn, then the probes or the sky, exactly as before where nothing is published. `GpuCapture::weight`, `GpuCapture::lookup_dir`, `CaptureBlock::specular` and `translucency::twin::shade_with_reflection` are the CPU twins; `ForwardBindings` has fallbacks (an empty block, one black cube) and `ForwardLightReads` binds the block and the cubes together or neither. Every pipeline built on `forward_light_layout_entries` gains the three bindings, and materials that include `FORWARD_LIGHT_WGSL` get new shader hashes.

**Built (per-froxel capture lists in the forward-lighting contract, LGT-26, done).** `CaptureBlock` holds up to `MAX_VIEW_CAPTURES` = 64 captures behind a 48-byte header (6,192 bytes): `counts` (count, flags, the mask base), the froxel grid and its maths (`CaptureLists`). With `CAPTURE_FLAG_FROXEL_LISTS` set, `fwd_specular_radiance` finds the shaded point's froxel from its view-space position (`refl_froxel` in `CAPTURE_WGSL`, twin `CaptureLists::froxel`) and reads that froxel's two mask words from `forward.froxel_lights` at `mask_base + 2f`, after the light indices, walking only the marked captures (`CaptureBlock::specular_masked` is the twin); without the flag, or where the buffer is too short, it walks every capture as before. No binding or layout changes; `CAPTURE_WGSL` and `FORWARD_LIGHT_WGSL` change text, so their pipelines and the translucent and lit particle materials get new shader hashes.

**Done (debug views, timings and agent surface, REND-08).** `DebugView` adds `MipLevel`, `Wireframe` and `GpuTimings` (15 views). Mip level and wireframe redraw the scene into `debug.scene` after the opaque passes against the G-buffer depth (read-only, reverse-Z, with a depth bias for lines): mip level colours each pixel by the mip a 1024-texel texture would sample (`MIP_REFERENCE_SIZE`), and wireframe draws lines over the lit image where the adapter supports line polygon mode. GPU timings draws up to 16 bars of the last measured pass times over the output, against a 16.6 ms budget. Pass timing is off by default (`Renderer::set_pass_timing`): when on, the frame records on one encoder, writes timestamps, resolves them and records their read before it finishes, and hands the read on after submit (`PassTimer::resolve`, `PassTimer::start_read`, `PendingPassTimings::try_take`). Since RHI-26 the read is recorded in the frame's own list (`CommandEncoder::read_timestamps`), as is the whole-frame stamp's, so a timed frame adds no submit; `start_read` without `resolve` still reads through `Device::read_timestamps_async`. The renderer keeps one timestamp pool across frames, grows it only when a frame has more passes, and frees it when dropped; each read copies its slots out, so frames in flight never hold the pool. Up to four frames are in flight, and `Renderer::pass_timings` returns the newest finished frame's times, never the current one's, so a frame never waits on the GPU. `wait_pass_timings` waits for tests. Behind the `tools` feature, `RenderSurface` gives the `render_*` agent tools on headless sessions, rendering the shared test scene: `render_debug_views` (the views and which this adapter supports), `render_set_debug_view` (the only tool that writes, and only the session's debug view), `render_capture_frame` (a PNG and a sidecar, writing no file), `render_graph_dump` (the last frame's graph with per-pass barriers and measured `gpu_us`) and `render_pass_timings` (mean and p99 over up to 60 frames). Each rendering tool makes its own headless device, so its renderer and scene go with it; the adapter's caps are read once. `euc_engine_mcp` registers it. Tests: `mip_level_wireframe_and_gpu_timings_views`, `pass_timing_does_not_block_and_lands_later`, and the contract tests in `euc_engine_mcp`'s `tests/render.rs`. `cluster_ids` waits on the visibility buffer (`vt_residency` is REND-45's, below); the setting `r.debug_view` is not read from settings yet, only through `DebugView` and the agent tool.

**Done (shading-model contract, CHAR-02).** The thin G-buffer carries a model word in `gbuffer.emissive` alpha (see Data formats): `model_word(id, param)`, `decode_model_word` and `GBUFFER_MODEL_WGSL` (`gb_model_word`, `gb_model_id`, `gb_model_param`) encode and decode it, with `SHADING_MODEL_STANDARD` (0), `SHADING_MODEL_EXTENDED` (15, reserved for REND-15), `MODEL_PARAM_BITS` (7) and `MODEL_WORD_MAX` (2047). `shading_model.rs` holds the plain `ShadingModelDesc` (id, name, `uses_metallic_slot`, `param_bits`, `extra_gbuffer_bytes`, WGSL with a direct-light entry and the textures it reads as `ShadingModelResource`s) and the `ShadingModelTable` the GPU scene keeps (`GpuScene::set_shading_models`, `shading_models`), with a generation that bumps on every change. The renderer names no model: materials owns the registry and publishes it here, and lighting dispatches on it. `GBUFFER_METALLIC_WGSL`'s `gb_metallic` returns `normal.w` for the standard model and models that keep metallic there, and 0 for models that use the slot and for unregistered ids, so every reader that does not evaluate a model treats it as dielectric; `renderer.lighting` and the debug views read metallic through it and rebuild when the table changes. `DebugView::ShadingModel` (`shading_model`, 16 views) colours pixels by id, brightened by the parameter, with the standard model grey. Standard pixels write word 0 (+0.0), so standard frames are bit-identical to before. Tests: `model_word_round_trips_through_the_gbuffer`, `standard_pixels_write_word_zero`, `unknown_model_shades_as_dielectric_standard` (`tests/model_word.rs`), `model_word_round_trips_through_f16` and `the_table_sorts_bumps_and_masks`.

**Done (external scene origin, WPART-07, done).** `Renderer::set_origin(Some(origin))` hands the GPU scene's origin to its caller: the scene is rebased to it at the start of the next `render` and the renderer's own rule (rebase to the main camera at `REBASE_DISTANCE_M`, 2,048 m) is off until `set_origin(None)`. World partition's origin policy is the intended owner; nothing in the engine calls it yet. A lavapipe test draws the same picture before and after a shift.

**Done (compact static instances and origin moves, REND-10, done).** `GpuScene::add_static_cell(frame)` makes a static cell from a `CellFrame` (a streaming cell's minimum corner, size and reference height), and `spawn_static(cell, desc)` adds an instance to it. When the instance fits (one positive scale, a position inside the frame, an unskinned geometry, flags within 12 bits) the scene keeps it as a 32-byte `StaticInstance` (`static_instance.rs`): the position as `QuantizedWorldPos` step numbers at `QuantBits::U24`, a 47-bit `QuantizedQuat`, an `f32` scale, geometry, material, a 20-bit cell index and the flags. Otherwise it is stored in the full layout and still belongs to the cell. A compact instance has an `InstanceId` and a slot like any other and every `GpuScene` call works on it; a change its record cannot hold (a move, a skin, overrides, a skinned geometry) moves it to the full layout in the same slot. `remove_static_cell` despawns a cell's instances in one call. The upload sends the 32-byte record and the slot number of each changed compact instance, and `STATIC_EXPAND_WGSL` (one compute dispatch after the uploads, `renderer.scene.expand`) writes its transform, previous transform, bounds, info and default overrides into the same columns every shader reads, so `SCENE_WGSL` and the feature crates are unchanged; a device without compute, or with fewer than nine storage buffers a stage, expands on the CPU. (Superseded by REND-34: records are read in place and nothing is expanded.) The GPU keeps a 32-byte entry per cell: the frame's origin measured from the scene origin, and the step sizes. `GpuScene::rebase` writes those entries again and runs the expansion over every slot, and re-uploads instances in the full layout from their `f64` poses, so a move of the origin costs the CPU one entry per cell plus the full instances. Previous transforms move with the current ones and the previous camera is rebuilt against the new origin, so the frame of a move and the frames after it are byte-equal to a renderer's that had that origin all along (tested on lavapipe). `origin_revision` and `last_rebase` (`SceneRebase` with `delta()`) tell a feature that keeps origin-relative state that the origin moved. `r.scene.compact_static` (live, default on) stores static instances in the full layout when off. Measured 100 km from the world origin: a compact instance on the GPU is within 28 µm of its `f64` position, and an origin move of 1.1 km changes no instance's world position by more than 34 µm. The renderer keeps its own 2,048 m rule while no owner has set the origin. Not built: shaders reading records in place (the GPU still holds the expanded columns for a static instance; REND-32), `bench_rebase` and the precision row as written (REND-33, done). World partition feeds `set_origin` and `spawn_static` through `euc_world_render` (REND-31, below).

**Done (static meshes from world partition, REND-31, done).** `euc_world_render::WorldStatics` is the client path from world partition to the compact scene: its payload kind (`static_meshes`, the `MSTM` format in `euc_world`, not loaded by servers) stages each cell's and data layer's meshes as the partition streams them, and `sync`, once a tick, sets the renderer's origin to `WorldPartition::local_origin` and gives every active set a static cell (`add_static_cell` over the cell's loose bounds) with its meshes spawned by `spawn_static`; a set that goes takes its instances with `remove_static_cell`. A mesh whose assets are not loaded waits for them alone. Tested on lavapipe 100 km from the world origin. Nothing cooks the payload yet.

**Review (shaders read instances through accessors, REND-32, done).** `SCENE_WGSL` keeps its per-instance bindings to itself (renamed `scene_transforms`, `scene_prev_transforms`, `scene_bounds`, `scene_info`, `scene_overrides`) and every shader reads an instance through `instance_transform`, `prev_instance_transform`, `instance_sphere`, `instance_info` (with `instance_geometry`, `instance_material`, `instance_flags`, `instance_palette`), `instance_tint` and `instance_emission`: the renderer's own passes, geometry's instance, occlusion and meshlet culls, the impostor handoff, instanced batching and skinning, and the material graph's stages. `GpuScene::read_instances` returns what those accessors give every slot, for tests and tools. No buffer, binding or picture changed; every material module's hash did. A static instance still costs 192 bytes on the GPU (its record and the expanded columns) until REND-34 stores and reads the record in place.

**Review (compact static instances stored and read in place, REND-34, done).** Group 1 holds seven storage buffers, not nine: per slot a 32-byte record (a compact instance's `StaticInstance`, or a full instance's index into the full data with its palette, flags, geometry and material), per full instance 144 bytes (transform, previous transform, sphere, tint, emission), the cell table, materials, geometries and the two palettes. `SCENE_WGSL`'s accessors decode a compact record from its cell's entry wherever a shader reads it, so a static instance holds 32 bytes on the GPU (192 before) and a full one 176 (160 before); `STATIC_EXPAND_WGSL`, its dispatch and the CPU expansion are gone, and an origin move writes the cell table and the full instances only. `GpuScene::bindable` needs seven storage buffers a stage (`SCENE_STORAGE_BUFFERS`) and geometry's visibility-buffer cull binds 17. Under WebGPU's guaranteed 8 storage buffers a stage this is over budget: the RHI-35 audit counts 87 pipelines over 8, and REND-48 holds the scene group to at most 3 in any stage. Frames are byte-identical to the expanded path's on lavapipe; precision is REND-10's (28 µm 100 km out).

**Done (3D pipelines settle on a page, REND-47).** Every fixed pipeline of the 3D path goes through one helper, `deferred::create_pipeline` (it replaces `ready_pipeline` and the copies in `euc_renderer_vt`'s test material and `euc_iso`): it returns the handle when the pipeline is `Ready` or `Pending`, and only `Failed` is an error. On a WebGPU page a pipeline is `Pending` until a later `Device::poll` (RHI-34), so `Renderer::new` and `add_feature` now succeed there. The renderer records the pipelines each feature makes through the helper in its `register`, `prepare` and `build` (a thread-local recording, restored by a drop guard, so no feature keeps a list), and forgets one the feature releases (`PipelineCache::released`). On a page, a pipeline made through the helper outside all three is said once per label. `RenderFeature::pipelines` names fixed pipelines a feature made otherwise, which hold it while pending: the materials feature names the runtime's pinned stage fallbacks (`MaterialRuntime::pinned_pipelines`), made when a stage is added. The deferred and lighting features rebuild their shading-model pipelines in `prepare` when the model table changes, as replacements made outside the recording (`deferred::replacing`). They keep drawing with the pipelines they have until every replacement is `Ready`, then swap them in and record them (`deferred::adopt`). A replacement that fails is said once and the old pipelines stay, so a model registered mid-run never holds the feature. `RenderFeature::rebuilding` says a feature is drawing with pipelines it is replacing; it holds nothing, but `Renderer::settled` waits for it, so a page's first shown frame has the model table a native one has. `FrameReport::rebuilding_features` names them, and the client's 10 s line names them when nothing is held. `Renderer::ready` says whether every enabled feature's pipelines have settled, and `Renderer::pending_features` names the ones still waiting. `Renderer::settled` adds, on a page, that a frame has run which held nothing and left nothing pending, since a feature may make pipelines in its first frame (lighting's clustered passes do). Once true it stays true; a later pending pipeline holds its feature but does not take the renderer back to loading. After `prepare`, a feature with a `Pending` pipeline is held out of the frame whole: no render scale, jitter, `build` or counters. So is every feature that uses a resource only held features create. Such a feature is never left out pass by pass. `FrameReport::pending_features` names the held features, in build order. A pipeline that settled `Failed` is the next frame's error. Material pipelines are not recorded and keep their per-domain fallbacks. The game client polls the device and draws nothing to the window until the renderer is settled: once it is ready, it draws off screen until a frame holds nothing. A page keeps its loading line until then. After about 10 s it reports once, on the console and the loading line, "renderer: still compiling pipelines for" the features it waits for, and it never draws a partial frame instead. A pipeline that fails while it warms up is said once, and the loading line names it ("renderer: " and the error). `IsoGpu::ready` gives the iso path the same answer from the pipeline cache. Natively every pipeline settles when made, so nothing changes there. Tests: `tests/page_pipelines.rs`, run under `Device::simulate_page`. It covers four cases: a page renderer held whole until a poll, whose first frame matches the native frame byte for byte; a feature added later, and its reader, held until they settle; a pipeline that fails at its poll being the next frame's error; and a shading model registered mid-run, whose frames draw whole with the old pipelines until the new ones settle and then match the native frame. `euc_client`'s `tests/page_ready.rs` runs the client's whole 3D feature set on a page. The materials feature waits for its fallbacks, the first ready frame holds a feature (so it is drawn off screen), and the first frame once settled holds nothing.

**Done (the scene group within WebGPU's storage budget, REND-48).** Group 1 is three storage buffers, not seven (`SCENE_STORAGE_BUFFERS = 3`), each visible to every stage, so the scene takes at most three of WebGPU's guaranteed eight storage buffers in any stage and a pass that binds it has five for its own (`SCENE_STORAGE_BUDGET`, asserted by `tests/scene_accessors.rs`). Binding 0, `scene_data`, packs the five per-instance tables into one buffer after a 16-byte header: the records (from entry 1), the full instances, the static cells and the two joint palettes; the header gives where the last four start. Bindings 1 and 2 are the materials and the geometry table as before. Shaders still read instances only through `SCENE_WGSL`'s accessors, and joints through the new `scene_palette` and `scene_prev_palette`; the binding and its table readers stay private to the prelude (the same test). A table that outgrows its room lays the buffer out again and writes it whole from the CPU's copy, as a grown buffer was before; `GpuScene::table_bytes` reports each table's room. The one layout comes from `euc_renderer::scene_layout_desc`, which the materials generator now calls rather than writing its own, and geometry's `VIS_CULL_STORAGE_BUFFERS` is the scene's count plus its own ten (13). The renderer's own passes over eight (translucent forward, `vis_raster`, `vis_resolve`, `vis_classify`) come within eight by this alone. A risk the packing adds: the whole buffer must fit the adapter's `max_storage_buffer_binding_size`, where before each table had to. The scene holds it to `min(max_storage_buffer_binding_size, max_buffer_size)`: a spawn, static cell, move to the full layout or palette that would not fit fails with `RenderError::SceneTooLarge`, naming each table's bytes and the limit, and the scene draws on as it was; a table doubles while that fits and then grows to exactly what it needs, and a new layout creates its buffer before the old one goes (review condition C1, `reviews/p4w-pr912-review.md`). Robust buffer access now clamps an index to the whole packed buffer, not to one table, so a bad index reads another table's data rather than zeros: harder to see, but not a safety problem. Any growth lays every table out again; since REND-49 (done) the old tables are copied on the GPU to their new offsets and the CPU writes only the 16-byte header and what changed since the last upload, so a palette that outgrows its room uploads the palettes, the header and the reskinned instance (`SceneStats::copied_bytes` counts the copy). Recount (REND-48, `ci-logs/p4w/rend48-recount-counts.log`): the audit's pass 4 rerun with the scene at three storage buffers, all 178 test targets of the 16 crates passing, finds 6 pipelines over 8 in a stage, from 87: `geometry.cull.vis`, `geometry.cull_late.vis` and `geometry.vis_late_begin` (compute 13), `geometry.cull` and `geometry.cull_late` (10) and `geometry.meshlet_cull` (9). The renderer's, materials' and characters' pipelines are all within eight; euc_renderer, euc_materials and euc_char_render's tests pass under `EUC_RHI_WEB_PROFILE=1` at WebGPU's default limits (`ci-logs/p4w/rend48-web-profile-at-8.log`). Five standard material modules (opaque raster and resolve, masked, translucent, decal) and the virtual-texture test modules hash differently, since they include the scene prelude: their cooked PSO payloads are cooked again.

**Done (the precision row and `bench_rebase`, REND-33, done).** `tests/precision.rs` renders a checker of 1 mm compact cubes 100 km out and at the world origin, at about 7 pixels a millimetre. With the origin at the camera the FLIP mean is 0.0046 (the row: ≤ 0.005). The mean grows with the camera's distance from the origin, since positions are `f32` measured from it: 0.004 at 16 m, 0.007 at 64 m, 0.018 at 256 m, 0.024 at 1 km, 0.061 at 2 km, and 0.037 at the grid point world partition's default policy moves to. The test pins this curve. Over 600 frames of a camera flying 6 km past posts 100 km out, with the origin moved three times by that policy's rule (a 1 km grid, a move at 2 km), every post on screen at 2560×1440 is within 0.015 px of its `f64` projection, and no post moves more than 0.014 px from one frame to the next beyond its true motion. The posts are projected from the GPU's instance data with the frame's `f32` uniforms, as the vertex shader does. `tests/bench_rebase.rs` (`bench_rebase`, `bench_rebase_cells`, ignored benchmarks) times `rebase` and the upload after it on the CPU: 4,096 cells with 262,144 compact and 16,384 full instances upload 2.49 MB a move, nothing per compact instance, in 4.4 ms on the container; the cells alone take 21 µs for 128 KB. A move now writes the full instances' data in one range and leaves their records, which do not depend on the origin.

**Done (cursor to canvas, REND-25, done).** `CanvasLayout { width, height, scale }` holds what placing a canvas depends on. `CanvasLayout::of(&CanvasFrame)` builds one, and `Canvas2d::layout()` gives the layout of the last submitted frame. `viewport`, `window_to_canvas` and `canvas_to_window` are methods on it; the free functions over a frame are thin wrappers. `Client::cursor_canvas()` gives the cursor's canvas pixel for the last frame, or `None` in the borders, so a game no longer builds an empty frame to convert the cursor.

**Done (small font and styled text, REND-26, done).** `BitmapFont::small` uploads a built-in 4×6 ASCII face, space to `~`, in one 64×36 texture. The glyphs are three pixels wide, capitals are five rows and descenders use the sixth, and lines are 7 pixels apart. The face is drawn for this engine, so it carries no third-party font data. `BitmapFont::styled_quads(text, x, y, &TextStyle)` adds a `TextEffect` in a second colour: `Outline` (the glyph drawn at the eight one-pixel offsets, 9 quads a glyph) or `Shadow` (one pixel right and down, 2 quads a glyph). It can also add a `TextBackground` box, padded past the text and its effect, stretched from the font's `solid` cell. Both built-in fonts fill cell 95 of their grid for it; a game's font without a `solid` cell draws no box. `BitmapFont::size` gives the text's width and height. HUD text at window resolution over a scaled canvas goes through the UI: the canvas writes the output at the `Overlay` point and `euc_ui` draws after it at `Ui` in window pixels, so a game draws such text with `euc_ui` and places it with `CanvasLayout::canvas_to_window`. The canvas has no window-resolution text of its own.

**Done (streaming canvas textures, REND-27, done).** `Canvas2d::create_streaming_texture(w, h)` adds an RGBA8 texture for a game that draws its frame on the CPU. `write_texture(tex, &[u8])` and `write_rect(tex, rect, &[u8])` copy into the texture's one staging buffer, which is reused and grows a dirty band. Before each frame, the feature uploads the band's whole rows from the staging in one slice. Writes after the first allocate nothing (`euc_renderer/tests/stream_alloc.rs` counts with `euc_memory::CountingAllocator`). A streaming texture keeps no device-loss copy: `reupload_all` recreates it transparent and drops pending writes, and the game's next write draws into it again. `update_texture` refuses a streaming texture, and `write_*` refuse any other kind. `prepare` takes the canvas lock and then the device lock for these uploads; nothing takes them the other way round. A create or band upload that fails stays queued for the next frame, without holding up the others.

**Done (render interpolation of ticked transforms, REND-17, done).** The blend lives below the renderer, in `euc_physics::drawn_transform` (physics spec, Implementation status), because every extractor already takes its instance poses from it: lighting, VFX attachment, audio and gameplay's rigs needed no change, and `euc_char_render`'s extraction now calls it too (`extraction_draws_between_ticks`). The frame's factor is the `TickAlpha` resource, published from `TickClock::alpha` in `LateLatch`. `FrameContext::tick_alpha` stays unbuilt in the renderer core, since no pass reads it; when it is built it is filled from `TickAlpha`. The spec's request to the kernel under Integration points is answered by `TickClock::alpha` and `TickInterpolationPlugin`. Two previous transforms exist and are different things: `PreviousTransform` is the pose at the tick's start, for this blend, and `GpuScene`'s previous transform is the last frame's, for motion vectors. A tracked moving instance now changes on every frame instead of every tick, so at 240 frames and 60 ticks a second it is uploaded four times as often; `bench_extract_100k_dynamic` does not exist yet, and the blend adds about 29 ns to a drawn pose on the cloud VM (53 ns against 24 ns), to be weighed against the 40 ns extraction row when that bench is written. **Snaps and motion vectors (REND-28, done).** A snapped entity (`PreviousTransform::snap`, or a teleporting `shift`) is drawn with no motion on the first frame that shows it at its new pose: `euc_physics::drawn_snaps` reads the nearest tracked holder's `PreviousTransform::snaps`, a count of discontinuities that survives the record (a frame that runs two ticks after a snap still sees it), and `euc_char_render` teleports a character whose count changed since its last extract. `GpuScene::teleport` also copies a skinned instance's joint palette to its previous palette, so a respawn's new pose does not smear the limbs, and `GpuScene::previous_transform` is the CPU twin of the previous transform shaders read. Spawns and origin moves were already no motion. Particles attached to a snapped entity still emit along the jump for one frame. **Cost exception (delegated review, 2026-11-13).** A blended drawn pose measured 53 ns an instance (24 ns at alpha 1) on a 4-vCPU cloud VM, release, with every instance both moving and turning each tick: over this spec's 40 ns target for extraction per changed dynamic instance and under its 80 ns hard limit. It is one step of extraction measured off the reference class, so it is recorded here and no baseline changes. `bench_extract_100k_dynamic`, when it is written, runs with tick interpolation on and the alpha strictly between 0 and 1.

**Done (render targets at the largest scale, POST-18, done).** A view has an allocation size beside its render size (`View::alloc_width`/`alloc_height`, `alloc_size`): the render size at the largest scale the feature that sets its render scale may pick (`RenderFeature::max_render_scale`; post answers while dynamic resolution is on), or the render size itself. Render-size targets are made with `View::render_desc`, allocated at that size and drawn in the top-left rectangle of the render size: `GraphTextureDesc::viewport` holds the rectangle, render passes on such attachments get it as viewport and scissor, and the pool, aliasing and history pairs key on `GraphTextureDesc::physical`, so a scale step reuses every texture and keeps every history. `ViewUniforms` grew to 544 bytes: `alloc` (the allocation and the render-over-allocation ratio, for UV reads) and `prev_viewport` (last frame's render size, for history reads), with the `VIEW_WGSL` helpers `render_texel`, `prev_render_texel`, `render_uv` and `prev_render_uv`; this changed every material module's hash. `ResourcePool::buffers_created` and the RHI's `RhiMemoryReport::textures_created`/`buffers_created` count allocations, and `Renderer::pool` exposes the pool's. The visibility buffer's tiles cover the render rectangle and its buffers the allocation. A sweep through every 1/32 step allocates nothing after the first pass, and a frame at a scale is the same reached by a sweep or set (`tests/render_scale.rs`).

**Done (allocation-free recording, REND-30, done).** Pass executors bind through `PassContext::bind` and `bind_sequential`: `BindGroupCache` (`bind_cache.rs`, on the `ResourcePool`) keeps a bind group per layout and set of resource handles across frames, creates it on the first bind and destroys it after three unused frames, so a steady frame builds no `BindGroupDesc` and creates no backend group; binding arrays and groups over 24 entries still bind as transient groups. `begin_render_pass` takes its attachment list and label from scratch kept per recording thread. The deferred passes, the direct-draw feature, translucency's per-view lists (including the queue's spans, now one flat payload list) and the renderer's own per-frame lists reuse memory kept on the feature or the renderer, and the forward reads give their entries as arrays (`bind_entries`). Invariant 8 is met with reused scratch rather than `FrameArena`, which places single values. `Renderer::render` opens `euc.render.prepare`, `.build`, `.compile`, `.execute` and `.submit` zones, and each executor an `euc.render.record` zone, on the job system's profiler. `bench_frame_steady_state` measures it: 999 allocations a frame in release where there were 6,066, and 0.47 ms of CPU for `render` where there was 1.64 ms, on lavapipe; the ones left in executors are the RHI's (RHI-32), and those in build and compile the graph's per-frame structure (REND-11). Since RHI-32 (done) the RHI allocates none of them: `record` holds 33 a frame, all `wgpu`'s, and the bench's limit is that figure.

**Built (the steady frame without heap allocations, REND-53, done).** Every pass executor in the engine binds through `PassContext::bind`, `bind_sequential` or `bind_desc` (a description made ahead): lighting, geometry, environment, VFX, post, terrain and ground cover, materials, characters, world partition's HLOD proxies, the UI's occluded draw, and this crate's visibility buffer and canvas. Recorders that also run in a submit of their own take `impl Recorder`: a `PassContext` binds kept groups, a bare `CommandEncoder` a transient one. `MapCasterPass` carries the map's `PassContext`. `RenderGraph::reusing(&mut GraphCache)` starts a frame's graph from the last compiled graph's lists and name strings, so a steady frame declares its graph without allocating a name or growing a list; `FrameReport::alias` is the schedule's shared `Arc<AliasReport>`, the dump is written into a kept string (`CompiledGraph::write_json`) and the kept report reuses its lists. `bench_frame_steady_state` limits every zone at its measured figure (debug: prepare 85, build 14, compile 22, execute 138, record 33, submit 95) and holds build, compile and record the same on every frame: 222 to 232 allocations a frame in release where REND-30 left 999, and `render` 0.38 ms of CPU. What is left is named in the bench: the graph's boxed setups and executors, the report returned by value, execution's handle maps and barrier lists, and the RHI's and `wgpu`'s own work. `bench_frame_features` (`euc_terrain_render` tests) runs the frame with the shipped 3D features on and asserts no transient bind group and the same counts on every frame.

**Done (the steady frame's last allocations, REND-56, done).** `Renderer::render` returns `&FrameReport`: the renderer fills the report in place over the one before last, reusing its lists and pass-name strings, and `last_report` is the same report (clone it to keep it past the next frame). `CompiledGraph::execute` keeps its resolved handle maps and barrier lists with the pool; an `ExecutedGraph` given back through `ResourcePool::recycle` is filled in place next frame (recorded names, and an exported map that keeps its keys), and the compiled graph's per-pass lists come back through `GraphCache::recycle`. A pass's colour targets move into its context inline, history lookups reuse one key string, and the view uniforms, the deferred light, the tonemap block and the forward light are written without new lists (`ViewUniforms::write_bytes`, `DirectionalLight::set_forward_light`, `GpuScene::forward_light_mut`). Pass descriptions borrow the pass name (`PassContext::pass_name` returns `&'a str`; the RHI's labels are `Cow<'a, str>`). `bench_frame_steady_state` allocates 175..185 times a frame in debug (224..234 before), with limits 7, 6, 5, 111, 33 and 56; what is left is `wgpu`'s recording, `finish`, staging writes and submit, the RHI's breadcrumb ring until it has seen 64 submits, and the graph's boxed setups and executors (11). `bench_frame_features` now has limits at its measured figures, 1,634..1,705 a frame. The module's gate (zero allocations) is not met: the features' boxed closures, per-frame bind group descriptions, uniform bytes and timer labels are REND-57.

**Review (only the draws a list holds, REND-61, review).** `RenderGraph::set_draw_counts` says how many draws each bin of a list of draw arguments holds. `renderer.direct_draws` calls it for the lists it makes on the CPU; a pass over them then asks for that many draws and leaves out empty bins, where a device without the count feature (every browser) used to run every draw a bin had room for. `FrameReport::indirect_draws` counts the indirect draws a frame asked for. Lists culled on the GPU are unchanged (REND-62).

**Review (views a feature adds, LGT-24, done).** `RenderFeature::extra_views(views, frame, out)` runs once a frame for every enabled feature, before `prepare`: views a feature pushes render in the same frame before the caller's, and every feature sees them as any other view (`PrepareContext::views` holds them first). The default adds nothing, so the renderer is unchanged for features that do not answer; lighting adds its run-time reflection captures' faces as `ViewKind::Capture` views (`tests/extra_views.rs`).

**Review (topology cache, REND-11, done).** `RenderGraph::compile_cached` keeps the last compile's schedule (order, culling, lifetimes, aliasing, barriers, the dump's body) in a `GraphCache`, keyed by the exact bytes of everything the schedule reads, and reuses it while a frame's graph has the same shape; the setups still run, and executors, attachments and imported handles are each frame's. The renderer compiles through its cache (`Renderer::graph_cache_stats`). 300 passes on the cloud VM: a hit 0.12 ms, a cold compile 1.04 ms (`bench_graph_compile_cached`, `bench_graph_compile_cold`); both under their hard limits, over their targets.

**Done (virtual texturing core, REND-04, done).** `euc_renderer_vt` (L3, client side; it depends on `euc_rhi`, `euc_io`, `euc_asset_db` and `euc_kernel` only, and nothing links it yet). `cook_virtual_texture` cuts an RGBA8 texture whose sides are powers of two into pages of `r.vt.page_size` texels with a 4-texel border taken from the neighbours (clamped or wrapped), every mip by a 2 × 2 box filter (sRGB averaged in linear light through a fixed 16-bit table, all in integers), one kernel job a page, into the `MVTX` v1 file: a 40-byte header, an index of `(offset, len)` per page and the pages; the bytes are the same on any worker count. `VtIndex::decode` refuses anything that is not a whole page inside the file and never panics (a fuzz target). `VirtualTextureSystem` holds one page format's atlas: a `PageTable` per texture (one `u32` per page per mip: slot, resolved mip, valid; a page that is not resident points at its nearest resident ancestor), a `PageCache` of `(r.vt.atlas_size / 136)²` slots handed out lowest first and evicted least recently used by feedback frame then key, with the top mip pinned, and the request queue. `update` reads the feedback that has landed (`(vt + 1, mip << 28 | y << 14 | x)` per pixel, sorted and counted), touches every resident page asked for and its ancestors, asks a `PageSource` for missing pages coarse first (top mip, then coarser mips, then pixel count, then key) up to `r.vt.max_requests_in_flight` (`Critical` for the top mip, `Visible` for mips 0 and 1, otherwise `Near`; deadlines of 2 and 8 frames), cancels reads no feedback has wanted for 30 frames, and places arrivals by the same rank, at most `r.vt.max_uploads_per_frame` a frame; it never waits, and for a fixed feedback and arrival stream its decisions are the same (`residency_hash`). `IoPageSource` reads pages as `IoSource::AssetRange` with `StreamCategory::Textures` and `VtOpen` reads a cooked texture's header and index. On the GPU, `VtGpu` keeps the atlas (`Rgba8Unorm` or `Rgba8UnormSrgb`), an `R32Uint` indirection texture per texture with the table's mips, and a 64-byte `VtParams` uniform; `VT_WGSL` has `vt_lod`, `vt_sample_mip`, `vt_sample_lod` (two bilinear mips blended: trilinear across pages), `vt_sample` and `vt_feedback`, with a CPU twin in `twin`. `FeedbackTarget` is `Rg32Uint` at `1/r.vt.feedback_scale` of the view, read in the frame's own command list and collected without waiting (lavapipe lands it a frame or two later); the feedback pass moves its sample spot through the scale × scale block each frame (`feedback_jitter`). `VtTestMaterial` is the one consumer: a plane drawn with `vt_sample` and into the feedback target. Measured: the GPU sampler within 0.0033 of its twin; a streamed view matching the all-resident image (mean 0.001 of 255); the drive test (a CPU twin of the feedback at 300 km/h over a 4 km plane at 8 texels a metre, read back 2 frames late, against a modelled console-baseline device) with near-page latency p95 1 frame and 0.17% of frames falling back more than 2 mips; one update over a 1/16 1440p feedback frame 66 µs mean, 317 µs p99 (release, cloud VM). Not built: the render graph feature and material binding (REND-39), compressed pages (REND-40), anisotropic sampling (REND-41), gameplay prefetch and residency budgets (REND-42), the gate on reference hardware (REND-43), runtime pages and the stamp queue (REND-44), and the `vt_residency` debug view.

**Done (virtual textures in the render graph and materials, REND-39, done).** `VirtualTextureFeature` (`euc_renderer_vt`, now a render feature: the crate depends on `euc_renderer`, and `euc_materials` on it) owns one page format's `VirtualTextureSystem` and `VtGpu`. In `prepare` it takes the feedback that has landed, runs `update` against its page source (`VtPages::Io` over `IoPageSource`, or a custom `PageSource`), writes the uploads, makes the GPU side of textures added through its handle (`VirtualTextures::add`, `add_streamed`, `remove`, by name) and publishes a `VtBindingTable` (each texture's `VtParams` and indirection texture, the atlas, its sampler and the feedback buffer, with a revision). Materials bind it in their own group 3 (the materials spec, REND-39): a graph's `material.virtual_texture_sample` calls `vt_sample_lod`, and from the pixel its fragment entry names it writes feedback into `vt.feedback`, a storage buffer of a 32-byte `VtFeedbackHeader` and two words a cell (`VT_FEEDBACK_WGSL`), one pixel of each `r.vt.feedback_scale`² block: the pixel under REND-04's feedback pass's spot for the frame (`resolve_feedback_phase`), so no feedback raster pass runs. The visibility buffer's resolve writes it at full resolution with the chain rule's gradients; raster-drawn and forward materials write it the same way. In the frame's first main view `vt.feedback_readback` (at `PostOpaque`) reads the words in the frame's own list and clears them; the read lands a frame or two later. Counters `vt.*` (`Renderer::feature_counters("vt")`): resident, in flight, requested, uploaded, evicted, feedback frames and age, near-page latency p95, fallback frames and the worst fallback, memory. Measured on lavapipe: 94.45% of feedback cells name the page REND-04's pass names in the same frame and 100% are within a mip and a page, with the same pages asked; the streamed ground converges to every asked page resident; the modelled drive with the resolve's feedback falls back past 2 mips in 0.00% of frames (worst 1 mip; 0.17% with block centres), near-page latency p95 1 frame. No existing material's module, hash or pipeline changed. Not built: the `vt_residency` debug view and `vt.*` rows in `FrameReport` (REND-45), compressed and runtime pages, anisotropy, prefetch and the gate (REND-40 to REND-44).

**Done (VT prefetch and residency budgets, REND-42).** `VirtualTextureSystem::prefetch(VtPrefetch { vt, region, mip, due_frame })` (and the handle's `VirtualTextures::prefetch(name, region, mip, deadline_frames)`) asks for a region's pages from the top mip down to `mip` by a due frame; deadlines are frames, not the sketch's `Deadline`, so residency replays for a fixed hint stream. Hints rank behind every page feedback asks for and never starve it: their reads have their own allowance (`r.vt.prefetch_max_in_flight`) at `IoPriority::Prefetch`, their arrivals are placed after feedback's and never into a slot feedback used in the last 8 frames, their resident pages count as used the frame before (so feedback may always take them), and hints hold at most half the atlas. A hint holds its pages until `r.vt.prefetch_hold_frames` past its due frame; `replace_prefetch` and `cancel_prefetch` change or end it, cancelling its unwanted reads. `set_weight` shifts a texture's rank and eviction order by `log2(weight)` mips (at most 4). The atlas's size follows `VtBudget`: a budget in bytes (with `VirtualTextures::charge_to`, `r.vt.texture_budget_pct` of `ResidencyManager`'s texture budget, the atlas's bytes admitted as one held `Textures` entry) scaled by the applied memory pressure (`r.vt.pressure_soft_pct`, `_hard_pct`, `_critical_pct`), rising at once and falling after `r.vt.pressure_recover_frames`; a resize evicts least recently used pages (never the pinned top mips), moves pages past the new end into low slots, and `VtGpu` reallocates the atlas by GPU slot copies after the pending uploads, with no wait, rebinding params and groups. Measured: a destination 12 frames away resident in 7; no pixel falls back further with a whole-texture hint than without; under hard pressure every sample within one mip of what it asked; the drive keeps REND-39's numbers (p95 1 frame, 0.00%) with hints ahead and under soft then hard pressure; the GPU within 0.0044 of its twin after each resize on lavapipe.

**Built (runtime virtual textures and the stamp queue, REND-44, done).** `VirtualTextureSystem::create_runtime` (and `VirtualTextures::add_runtime` by name) adds a texture with no cooked file, described by a `VirtualTextureDesc` (size, an uncompressed page format, address mode, fallback, and an optional `VtWorldArea` on the ground plane), whose pages a `VtPageProducer` draws on the GPU. The update ranks its wanted pages (top mip, feedback, hints, weights) as for a cooked texture but never asks a page source: after the frame's arrivals are placed, each missing page gets a slot by rank under the same eviction rules and its table entry at once, at most `r.vt.max_composed_per_frame` (64) a texture a frame, and goes on the producer's list as a `VtPageRequest` (slot, atlas origin, the mip texel of the slot's corner, the mip's size; `texel_uv` gives what a cook would read at each texel). In the frame's first non-shadow view the feature imports each atlas with pages to compose into the graph (`vt.atlas<i>`), calls `VirtualTextureSystem::compose`, which hands each producer its pages with a `VtComposeContext`, and exports the atlas back to `ShaderRead`; producers add passes at `PreDepth`, which the graph runs before any material samples. Pages a frame handed out but no graph drew are taken back at the next update. `invalidate(id, region)` marks a region's resident pages stale; they are drawn again in their own slots after the texture's missing pages, those a view samples first. `stamp(VtStamp)` queues a persistent mark; the next update hands the frame's stamps to each runtime texture whose area the footprint touches and invalidates the footprints of those a producer takes (`accept_stamps`; refusal changes nothing). An uncompressed atlas is also a colour target. Counters `vt.runtime_textures`, `vt.composed`, `vt.recomposed`, `vt.stale`, `vt.compose_deferred`, `vt.compose_dropped`, `vt.stamps`, `vt.stamps_taken`. Measured on lavapipe (`tests/runtime_gpu.rs`): 85 pages composed in two frames, every texel of every slot within one code of the cook's texture coordinates, an invalidated half and a stamp's pages redrawn in place. A runtime texture can have its own lower cap on pages composed a frame (`VirtualTextureDesc::max_composed_per_frame`, `with_compose_cap`), which terrain's `terrain.vt_pages_per_frame` sets (TERR-06). Terrain's composer is TERR-06 (done). Not built: BC compression of composed pages.

**Done (the `vt_residency` debug view and `vt.*` frame report rows, REND-45).** `DebugView::VtResidency` (`vt_residency`, 17 views, code 16) colours each pixel that samples a virtual texture by how many mips coarser than it asks for (the finer trilinear level, the page feedback asks for) the page table makes it sample: resident, one, two, three or more, and the texture's fallback colour when nothing of the page's ancestors is resident; a pixel sampling several shows the worst. The legend is `VT_RESIDENCY_LEGEND` (`DebugView::legend`), Okabe–Ito's blue, sky blue, yellow, orange and vermillion, so it reads with any colour vision; every other pixel is its albedo's luminance at 35%. The renderer's debug pass draws the grey; the class comes from the material's own sample: while the view is on, `PrepareContext::debug_view` tells the material feature, which draws virtual texture materials' debug variant (`CompileOptions::vt_residency`, the materials spec) in place of their G-buffer and resolve pipelines, and that variant writes each pixel's class plus one (`vt_residency_class`, `VT_RESIDENCY_WGSL`; CPU twin `twin::residency_class`, `VtResidency`) into words after the feedback words of `vt.feedback`, one a pixel of the first main view (`VtFeedbackHeader::residency`, the header's eighth word). `VirtualTextureFeature` sizes the buffer for them only while the view is on, clears them at `PreDepth` (`vt.residency_clear`) and draws their colours over the output at `Debug` (`vt.residency`, a fullscreen pass that reads them; it declares `Modify` of `scene.output` at `Debug`); `vt.feedback_readback` now clears only the feedback words. Normal frames compile no variant: no existing module, hash or pipeline changed (`the_residency_variant_changes_only_virtual_texture_modules` holds virtual texture modules to their `main` hashes). Frame report rows: a feature that answers `RenderFeature::reports_counters` has its counters in every `FrameReport::counters` as `CounterRow`s named `<feature>.<counter>` (`FrameReport::counter`), read after its `prepare`; the virtual texture feature does, so the report carries `vt.page_latency_frames` (the near-page latency p95, renamed from `page_latency_frames.p95`) and `vt.fallback_frames` as the budget rows name them, with REND-42's prefetch (`vt.prefetch_*`), pressure (`vt.pressure`) and atlas (`vt.slots`, `vt.max_slots`, `vt.atlas_bytes`, `vt.resizes`, `vt.shrink_evicted`) rows. The `render_*` tools: `render_debug_views` lists `vt_residency` as built, with its legend; `render_graph_dump` returns the frame report's rows as `counters` (none on the shared test scene, which has no virtual texture feature). Tests: `the_residency_view_matches_its_cpu_twin` (lavapipe: 1,677 feedback pixels, every class but the fallback, each drawn colour the twin's class), `with_nothing_resident_the_residency_view_shows_the_fallback`, `the_vt_counters_are_frame_report_rows` (`euc_materials/tests/vt.rs`), and the twin's, the header's, the legend's and the rows' unit tests.

**Done (anisotropic filtering of virtual textures, REND-41).** `VT_WGSL` gains `vt_footprint(p, ddx, ddy)` and `vt_sample_footprint(p, table, atlas, samp, uv, f)`. The footprint's major axis is the longer derivative in texels; its width across that axis is the parallelogram's area over the major length, so a sheared footprint is not taken for a round one. The ratio of the two, clamped to `1..=r.vt.anisotropy`, lowers `vt_lod` by its log (continuous, so mips do not band) and sets the taps (`ceil(ratio − 1/16)`). The sample averages that many trilinear samples spread evenly along the major axis, each through the page table for its own uv: a footprint across pages reads each page from its own slot, or its own resident ancestor, and never another slot's texels, so the 4-texel border only covers the bilinear half texel whatever the tap count. `vt_sample` and `vt_feedback` take the footprint's level, and so do the materials' samples and feedback (feedback asks for the level the taps read, at the pixel's uv). `VtParams` gains `anisotropy` (80 bytes); `r.vt.anisotropy` (1 to 16, default 8, tiers 1/4/8/16) is live: the feature rewrites every texture's parameters in its next prepare (`VtGpu::set_anisotropy`), with no pipeline change. Anisotropy 1 is REND-04's trilinear sampling bit for bit and is the low tier's fallback; the taps need no device feature, so every backend takes the same path. Twins: `twin::footprint`, `sample_footprint`, `sample_grad`. Measured: the GPU within 0.0032 of its twin at anisotropy 1, 4 and 16 with pages missing (lavapipe); a stripe texture at 8:1 keeps full contrast at anisotropy 8 and none at 1; the test material's grazing plane (1 m over 64 m) asks for mean mip 0.44 instead of 1.81, takes 4.85 taps a pixel at anisotropy 8, and its colour pass went from 2.93 to 8.94 ms at 512² on lavapipe (a CPU's cost, not a GPU's); the modelled 300 km/h drive with the resolve's feedback asks for 1,113 pages instead of 569, with near-page latency p95 1 frame and no frame past 2 mips. Virtual texture material modules changed hash (a re-cook of those modules); no other module did.

**Done (compressed virtual texture pages, REND-40).** `VtPageFormat` gains `Rgba16Float`, `Bc7Unorm`, `Bc7Srgb`, `Bc5Unorm` and `Bc6hUfloat`. `cook_virtual_texture` encodes each page with its border (a slot is whole 4 × 4 blocks for every page size) by the texture cook's encoders: BC7 at `VtCookDesc::bc7_quality` (`balanced` by default), BC5 as two BC4 blocks of red and green; `cook_virtual_texture_hdr` cooks half floats to RGBA16F or BC6H (negative and NaN values become 0, alpha 1). Mips are filtered as before and each page is one job, so the bytes are the same on any worker count. `MVTX` is version 2: a 44-byte header whose fallback is 8 bytes (four halves for HDR), pages of their format's length (18,496 bytes for any block format at 128-texel pages), and version 1 refused. A block atlas holds the block format; on a device without BC (`DeviceCaps::texture_compression_bc` false, or `DeviceDesc::compressed_textures` off) `VtGpu` holds the uncompressed format and transcodes each page as it lands with `decode_page` (`euc_asset_format`'s decoders, the GPU's texels; `VtGpu::transcodes`, `vt.transcoded`). The system charges its atlas at what it holds (`set_atlas_format`), so under the same budget a block atlas has four times the slots. `VirtualTextureFeature` keeps a system and atlas per page format: ids, feedback and the page source are shared (each system takes its own textures' cells and arrivals), each binding names its own format's atlas, budgets split evenly between the atlases, and the `vt.*` counters sum them with `vt.formats`; `VirtualTextures::formats` and `with_format` reach each. The shader text is unchanged, so no material module or hash moved. No compact transfer format was built: block pages are a quarter of RGBA8's bytes and read through the package's zstd blocks (at level 9 on the test images a BC7 page packs to about 9.3 KB against RGBA8's 30 KB). Measured (release, 4 cores): the default 8192² atlas 64 MiB as BC against 256 MiB RGBA8; 3,600 slots against 900 under 64 MiB; BC7 50.5 dB and BC5 60.5 dB against the RGBA8 pages, BC6H a mean of 0.018 stops from RGBA16F; encode a page 1.4 to 1.9 ms (BC7), 0.33 ms (BC5), 36 ms (BC6H) on 4 workers; transcode a page 220 µs (BC7), 160 µs (BC5), 320 µs (BC6H) on one thread; on lavapipe block atlases within 1/255 of the twin, and a transcoding device within 1/255 of a BC one. Not built: the transcode off the render thread, mobile page formats. The asset-pipeline step that cooks texture assets to `MVTX` came with APIPE-43 (asset-pipeline spec), which moved the layout and format to `euc_asset_format::vt` and the page cook to `euc_asset_pipeline`; this crate re-exports them at their old paths.

**Done (ETC2 and RGB9E5 virtual texture pages, APIPE-50c).** `VtPageFormat` appends `Etc2Rgba8Unorm`, `Etc2Rgba8Srgb`, `EacRg11Unorm` and `Rgb9e5Ufloat`, which `atlas_format` maps to the RHI's formats. A device without ETC2 holds the ETC2 family's atlases as RGBA8 and transcodes each page as it lands (`decode_page`), as REND-40 does for BC; RGB9E5 is core and never transcoded, its atlas is only copied into (it cannot be rendered to), and a runtime virtual texture in RGB9E5 is refused. A header's HDR fallback is four halves for RGB9E5 too (`twin::decode_fallback`).

**Done (a view no longer drawn frees its state, REND-46, done).** The renderer records the frame each view was last drawn in (the caller's views and those features add). A view no frame has drawn for `VIEW_KEEP_FRAMES` = 8 frames is gone: at the start of the next frame, before any `prepare`, the renderer destroys its view uniform, forgets its previous camera and output, drops its graph history pairs (`ResourcePool::forget_view`), and calls `RenderFeature::forget_view(device, view)` on every feature, enabled or not, so each frees what it keys by that view. The grace is the graph pool's (`graph::POOL_KEEP_FRAMES`, now public), so a gone view's own state and its pooled transients go together, and a view drawn at least once every 8 frames (every other frame, a cube's faces one a frame, alternating split-screen views) keeps its buffers, history pair and previous camera; a pair two frames old is still not `previous_valid`, as before. The default `forget_view` does nothing. What answers it: `VisBufferFeature` (cluster records, classification parameters); the environment (sky uniform, atmosphere view tables, cloud targets, fog, and its `outputs`, `fog_outputs` and `cloud_outputs` entries; fog included since REND-50); post (exposure, uniforms, grading and authored LUTs, material blocks, stage captures, `view_stack`, and `Upscaler::forget_view`, which FSR answers with its parameters; a camera's own overrides stay); VFX (gather and sort buffers and their groups, queued draws, smoke and media buffers); geometry's culling (cull and batcher parameters, stats, frozen lists, record space, meshlet buffers) and impostors (GPU cull parameters and stats); lighting (buffers and shadow maps, froxels, stage captures, the volume grid and the denoiser's parameters); translucency (its sorted lists). Since REND-50 (done) no feature keeps a shorter clock of its own: ENV-29's same-frame fog free, lighting's, VFX's smoke and media, translucency's and the denoiser's two-frame graces all moved onto `forget_view`, so one grace governs all per-view state. Tests: `a_view_no_longer_drawn_frees_its_state_after_the_grace` and `a_view_drawn_round_robin_keeps_its_state_and_history` (`tests/gone_views.rs`, deferred and visbuffer pipelines), and one per feature crate (`an_undrawn_view_frees_the_renderers_and_the_environments_state`, `an_undrawn_view_frees_posts_state`, `an_undrawn_view_frees_the_culls_state`, `an_undrawn_view_frees_its_particle_buffers`), each on lavapipe: two views then one, three times, returns the device's live textures and buffers to the one-view counts.

**Built (renderers free their GPU resources on drop, REND-52, done).** Dropping a `Renderer` returns its device to where it was before the renderer was made, so tools, the studio and REND-48's re-layout can build renderers on one shared device without leaking per renderer. The renderer's `Drop` calls `RenderFeature::forget_view` on every feature for every view it still knew, then the new `RenderFeature::destroy(device)` (default: nothing) once on every feature, enabled or not, then destroys the view uniforms and the timer pools. `GpuScene` keeps its device and frees on drop its mesh pool's four buffers, its data and material buffers, its bind group, the forward light buffer and the forward fallbacks (their buffers, the textures behind their views, and their three samplers); `ResourcePool` keeps the device it first made something on and frees on drop its pooled textures and buffers, its history pairs and its kept bind groups. The renderer's own features answer `destroy`: the direct draws (args, counts, visible), the deferred path (light, tonemap and GPU timings buffers), translucency (every view's list) and the visibility buffer (every view's records and parameters); the sprite feature lets go of its `SpriteRenderer`, whose sampler `euc_rhi` now frees with its last clone. Features in other crates free what they key by view through `forget_view`; their own feature-wide resources wait for their own `destroy`. Bind group layouts and pipelines stay in the device's caches, shared by every renderer. Three small items of the REND-08 review: `wait_pass_timings` returns each frame once (`None` until a newer frame lands), so `render_pass_timings` counts each frame once; the GPU timings view's bars are a uniform per view (`renderer.gpu_timings.view<id>`, freed with the view) instead of one buffer every view overwrote before the submit; and pass and frame times subtract their `u64` ticks before converting to `f64` (`TimestampReadback::try_take_ticks`, `wait_ticks` and `period_ns`, new in `euc_rhi`). Tests: `dropped_renderers_return_the_device_to_where_it_was` and `a_dropped_scene_and_pool_free_what_they_made` (`tests/drop.rs`: the device's labelled bytes and its counts of textures, buffers, views, samplers and bind groups equal before and after, for `forward2d`, `deferred` and `visbuffer`, three rounds each and two renderers at once), `waiting_for_pass_timings_returns_each_frame_once`, `every_view_has_its_own_gpu_timings_bars` and the unit test `pass_spans_subtract_their_ticks_before_converting`.

**Done (every feature frees its GPU resources, REND-55, done).** Every shipped feature crate (materials, lighting, environment, post and its upscalers, VFX, terrain and ground cover, geometry's culling, impostors and skinning, characters, HLOD, virtual texturing) answers `RenderFeature::destroy`, so a renderer dropped on a shared device leaves nothing its features made; bind group layouts and pipelines stay interned. The `render_*` agent tools keep one device across calls (`RenderSurface::device()`), opened again only if it is lost. Checked by `euc_terrain_render/tests/feature_drop.rs`, the VT feature's drop test and the agent tools' five-round test.

**Still to do.** `forward3d`. Async compute scheduling, extension columns, scatter-shader uploads and shaders that read compact static instances in place. Glow and other post effects as features in `euc_post`. The cluster IDs debug view. The virtual texturing drive gate (REND-43); the studio map. Order-independent and low-resolution translucency through the queue (VFX-13); local-light shadows and LTC area lights on forward surfaces.

**Vertex colours and baked AO (REND-35, done).** Static meshes carry `MeshData::colors` (RGBA, white when empty) as `unorm8x4` in a 60-byte vertex; the material shaders and the visibility buffer (fetch word 14) multiply the base colour by its `rgb` and the material occlusion, which darkens ambient light only, by its `a`. Skinned meshes take none. `euc_renderer::bake::ambient_occlusion` bakes per-vertex AO on the CPU (cosine-weighted rays through a BVH, optional occluding triangles such as `AoBakeOptions::with_ground`), and `MeshData::set_occlusion` stores it in the colours' alpha.

**TrueType canvas text and multi-material meshes (REND-36, REND-37, done).** `Canvas2d::add_font` loads a TTF or OTF (through `swash`) as a `CanvasFont`, and `CanvasFrame::text(&font, text, top_left, size_px, &TextStyle)` draws shaped text at any size from 4 to 256 px, with the bitmap font's tint, outline or shadow and background box, from glyphs rasterised once into 1024² atlas pages (at most 8 a font, reused from the first when full; sizes round to whole pixels; oversize glyphs are skipped before rasterising); `CanvasFont::measure` and `metrics` lay it out. `MeshData::submeshes` holds a mesh's material ranges; `MeshPool::upload_parts` uploads one geometry per range and `GpuScene::spawn_parts` spawns one instance per part at one pose, each with its own material.

**One transform for a model's parts (REND-38, done).** `GpuScene::spawn_parts` now spawns a model whose parts share one full-layout entry: one transform, previous transform, bounding sphere (the union of the parts' spheres, so the parts cull as one), overrides and joint palette, while each part keeps its own slot and record (geometry, material, flags). `GpuScene::spawn_part(model, geometry, material, flags)` adds a part to any instance (a compact static one moves to the full layout and the part joins its cell), and `model_parts(id)` lists a model's parts. `set_transform`, `teleport`, `set_skin` and `set_overrides` on any part act on the model, so a move is one call and uploads one 144-byte entry and one record (`SceneStats::uploaded_transforms`), a teleport is no motion for every part, and a mirroring scale flags every part's record. Parts despawn one by one; the entry goes with the last. Shaders, bindings and pipelines are unchanged: a part's record already named its entry by index. `euc_client`'s `SceneInstance::set_transform` moves a node with one call, and `SceneInstance::teleport` is new. `bench_model_parts` (4,096 three-part props moved every frame, release, 4-vCPU container): 0.70 ms and 983 KB a frame shared, against 4.6 ms and 2.16 MB as three instances each and 0.58 ms and 721 KB as one part each. Characters' parts (CHAR-19) still spawn as separate instances moved together by `Characters`.

**Done (a refused frame fails, REND-54, done).** A transient bind group the backend refuses is a refusal: the encoder counts it (`EncoderStats::refused`) and keeps the first (`BackendRefusal`: pass, label, the backend's message), logged as `Backend` unless the handle itself is invalid. `Renderer::render` submits and ends such a frame, then returns `RenderError::Refused` naming the first; `FrameReport::validation_records` is the frame's validation-record count, 0 for a correct frame.

**Review (fading by view, REND-59).** `View::fade` (`ViewFade`) fades the instances that opt in: `FLAG_NEAR_FADE` by a pixel's distance to the camera (`NearFade`: gone at one distance, solid at another; perspective views only), `FLAG_SIGHT_FADE` where a pixel stands between the camera and one of up to four targets (`SightFade`: radius, soft edge, clearance and most share), a hole the same size on screen wherever the wall stands. The view uniforms carry both (640 bytes), and `view_faded_out` in `VIEW_WGSL` is the one screen-door test in the G-buffer, translucent, id-raster, material and character stages; `ViewFade::share` is its CPU twin. The dots move only while the view is jittered. Shadow views fade nothing.

**Review (shapes from code, REND-60).** `MeshData::cylinder`, `cone`, `tapered_cylinder`, `tube` and `rounded_box` make closed shapes with normals, UVs and tangents, and `colored` gives one a vertex colour. `MeshData::append` adds one mesh to another at a place; `MeshJoiner` joins still shapes by key (the material) and block of the map into `JoinedMesh`es, whose `spawn` and `JoinedInstance::despawn` put them in the scene and take them out.

**Built (cards, changing meshes, lens shift, REND-64 to REND-66, review).** `CardFeature` draws hundreds of small pictures from atlases in the world, in as few draws as their order allows. `GpuScene::update_mesh` writes new vertices over a mesh with the same counts; motion inside it has no motion vector yet (REND-67). `View::with_lens_shift` moves the picture up to half a screen without turning the camera, in the projection every pass reads.

**Built (draws sorted by material, REND-68, review).** `MaterialSort` (`material_sort.rs`) sorts the draw lists by material in three compute passes, so a feature that draws one material at a time records that material's draws and not the scene's. `DrawTemplate::declare_sorted` gives them to a pass. The saved `r.pipeline` chooses between `deferred` and `visbuffer`; `VisBuffer` or `Forward2d` named in the game's `ClientDesc` wins.

**Built (the game's own flags and a window's size, REND-69 and REND-70, review).** `FLAG_USER_0` to `FLAG_USER_2` are instance and material flags the engine never uses; `user_flags(slot)` reads them in WGSL. `texture_desc` describes textures from outside the graph, such as a window's.

## Purpose and scope

The renderer turns the simulated world into frames. It owns the per-frame **render graph** (the DAG
of GPU passes), the **view** system (cameras, shadow views, editor viewports, captures), the
persistent **GPU scene** (instance data mirrored from the ECS and updated incrementally), the
**render feature** plugin API every other rendering crate plugs into, the visibility-buffer /
deferred hybrid pipeline skeleton, **virtual texturing** page tables, and frame orchestration with
the kernel's frame loop. It is the integration hub of the rendering group: features describe what
they need; the renderer schedules, allocates, synchronises and submits.

**In scope**

- Render graph: pass declaration, resource versioning, automatic barrier and queue-transfer insertion, transient resource aliasing, async compute scheduling, culling of unused passes, parallel recording.
- Render world and extraction from the ECS `Extract` schedule (read-only main-world access).
- Views: main camera, split-screen, editor viewports, picture-in-picture (scopes, mirrors), shadow and probe views, reflection captures, thumbnail/preview worlds, headless captures for agents.
- GPU scene: persistent instance, transform, bounds and material-index buffers with incremental delta uploads; camera-relative coordinates (D11).
- Render feature plugin API (`RenderFeature`): registration, extraction hooks, pass insertion points, settings and scalability tiers.
- Pipeline skeleton: visibility buffer for opaque, deferred material resolve into a thin G-buffer, forward+ for translucents, compositing order.
- Virtual texturing: page tables, feedback buffer analysis, page request queue to [io-streaming](../assets/io-streaming.md), physical page caches.
- Frame pacing and pipelining in cooperation with the kernel `FrameLoop` and RHI `LatencyProvider`.
- Debug views (wireframe, overdraw, cluster IDs, mip/VT residency, GPU timings overlay) and frame capture for golden tests.
- Player screenshots written to [io-streaming](../assets/io-streaming.md)'s screenshots write mount (photo mode itself is [gameplay-framework](../gameplay/gameplay-framework.md)'s).
- Dynamic quality hooks (per-feature budgets) consumed by [post-upscaling](post-upscaling.md)'s `DynamicResolution`.

**Out of scope (owned elsewhere)**

- Cluster building, GPU culling, visibility-buffer rasterisation details: [geometry](geometry.md).
- Shaders, material graphs, material evaluation code: [materials-shaders](materials-shaders.md).
- Lights, shadows, GI, reflections: [lighting-gi](lighting-gi.md).
- Sky, clouds, fog, water: [environment](environment.md).
- TAA, upscaling, tonemapping, dynamic resolution controller: [post-upscaling](post-upscaling.md).
- Particles and decals: [vfx](vfx.md). Skin, hair, crowds: [character-rendering](character-rendering.md).
- GPU API abstraction: [rhi](rhi.md). Which world cells are loaded: [world-partition](../world/world-partition.md).
- In-game UI widget layout: [ui-runtime](../gameplay/ui-runtime.md) (the renderer provides a UI composite pass).

## What to build

1. **Render graph core (`RenderGraph`, `PassBuilder`)**: declarative passes with typed resource reads/writes, built every frame from a cached topology; compile step resolves order, lifetimes, barriers and aliasing.
2. **Graph resource model**: virtual resources (`GraphTexture`, `GraphBuffer`) with versions per write; imported persistent resources (GPU scene, history buffers, swapchain image).
3. **Barrier and sync compiler**: derives RHI `Barrier` lists (with split barriers) and cross-queue fences from declared accesses; emits release/acquire pairs for async compute.
4. **Transient allocator**: interval-graph colouring of transient resource lifetimes into aliasing heaps (placed resources), with per-frame reuse and memory statistics.
5. **Async compute scheduler**: moves passes flagged `async_ok` to the compute queue when the dependency graph and an overlap cost model say it helps; falls back to graphics queue on hardware without async compute.
6. **Parallel recording**: splits compiled passes into kernel jobs, one `CommandEncoder` per job, submitted in graph order.
7. **Render world and extraction**: `RenderWorld` separate from the main ECS world; extraction systems in the ECS `Extract` schedule copy changed renderable data (`Changed<T>`) into extraction queues.
8. **GPU scene (`GpuScene`, `RenderInstance`)**: SoA GPU buffers for instance transforms (camera-relative `f32` + per-instance high bits), previous transforms (motion vectors), bounds, material/geometry IDs, flags; free-list slot allocation; delta upload via scatter compute shader.
9. **Origin rebasing**: on `OriginShift` events from [world-partition](../world/world-partition.md), rebase all GPU-scene transforms with one compute pass; per-frame camera-relative translation for everything else. World-partition's `OriginPolicy` picks the render origin; the renderer never rebases on its own. As built (REND-10, REND-34): the renderer takes the origin as a `WorldPos` through `Renderer::set_origin` (the layer map gives it no edge to `euc_world`), static instances are rebased by rewriting their cells' entries (shaders decode them in place), instances in the full layout are written again from `f64`, and with no owner set the renderer keeps the origin near the main camera itself.
10. **View system (`View`)**: view descriptions (projection, jitter, viewport, render target, feature mask, quality tier, priority); views for main camera, split-screen, editor viewports, shadow cascades/VSM pages, probes, captures; per-view visibility results.
11. **Frame context (`FrameContext`)**: per-frame data handed to features (frame index, time, views, quality, GPU scene handles, transient allocators, debug flags).
12. **Render feature API (`RenderFeature`)**: trait with `extract`, `prepare`, `build_passes` phases and named insertion points (`PreDepth`, `VisibilityBuffer`, `MaterialResolve`, `PostGeometry`, `Lighting`, `Translucency`, `PostOpaque`, `Post`, `Ui`, `Debug`).
13. **Pipeline skeleton**: depth prepass optional, visibility buffer pass (written by [geometry](geometry.md)), material classification and tile binning, deferred material resolve into thin G-buffer, lighting composition, forward+ translucency, post chain hand-off, UI composite, present.
14. **Material tile binning**: compute pass that classifies screen tiles by material ID from the visibility buffer and builds indirect draw lists per material pipeline, consumed by [materials-shaders](materials-shaders.md)' resolve shaders.
15. **Virtual texturing (`VirtualTexture`, `euc_renderer_vt`)**: sparse virtual textures for terrain and large unique textures; feedback pass at 1/16 resolution; page request prioritisation; physical page cache atlas (BC-compressed) with LRU; indirection textures; streaming via `IoRequest`. A VT is either cooked (pages streamed from tiles) or runtime-produced: another crate registers a `VtPageProducer` that composes missing pages on the GPU (terrain first). A stamp queue carries persistent marks from [vfx](vfx.md) to producers that store them.
16. **Frame pacing**: integrates the kernel `FrameLoop`, RHI `LatencyProvider` and frames-in-flight cvar; late camera update (re-reads the latest predicted camera transform just before view setup).
17. **Scalability and budget hooks**: per-feature GPU timing, per-view quality tiers, feature priorities that the dynamic resolution controller and quality scaler use.
18. **Debug views and overlays**: G-buffer channels (albedo, normals, roughness and metal, depth, emissive), overdraw, cluster/instance/LOD IDs, material IDs, VT residency, mip level, motion vectors, render graph visualiser (pass DAG, lifetimes, aliasing).
19. **Captures**: deterministic frame capture to image (for goldens, thumbnails, agents) with fixed jitter, time and exposure; multi-view captures; player screenshots written through the io-streaming screenshots write mount.
20. **Minimal 2D path (v1)**: sprite batching, tilemaps and a forward 3D path for P1–P2, built as render features on the same graph so they survive into v2.
21. **Editor integration**: multiple viewports with different views into the same render world, selection outline pass, gizmo overlay pass, hit-proxy (entity ID) buffer for picking.
22. **Agent surface**: capture, list passes and timings, toggle features and debug views, inspect GPU scene entries, dump render graph (see Agent surface).
23. **Benchmark scenes**: standard scenes (empty, 1M instances, city block, forest, interior) generated deterministically for perf gates.

## How it works

### Frame flow

```mermaid
flowchart LR
    subgraph Main["Main world (ECS)"]
        T[Tick: gameplay, physics, animation] --> X[Extract schedule]
    end
    X -->|changed renderables, cameras, lights| Q[Extraction queues]
    subgraph RenderCPU["Render CPU (kernel jobs)"]
        Q --> P[Prepare: GPU scene deltas,<br/>view setup, VT requests]
        P --> B[Build graph:<br/>features add passes]
        B --> C[Compile:<br/>order, barriers, aliasing, queues]
        C --> R[Parallel record<br/>N encoders]
        R --> S[Submit + present]
    end
    S --> G[GPU]
    G -->|VT feedback, GPU timings, readbacks| P
```

1. **Extract** (ECS `Extract` schedule, main-world read-only): extraction systems registered by
   each feature query `Changed<T>` renderable components and push compact records into lock-free
   per-thread queues. Unchanged entities cost nothing. After `Extract` the main world proceeds to
   the next tick (README §8.1 pipelining).
2. **Prepare**: drain queues into the `RenderWorld`; allocate/free GPU-scene slots; build delta
   upload lists; set up views (late camera update happens here); process VT feedback from frame
   N−2; issue streaming requests.
3. **Build**: every enabled `RenderFeature` adds passes through `PassBuilder` at its insertion
   points, per view where needed.
4. **Compile**: the graph compiler topologically sorts passes, culls passes whose outputs are
   unused, computes resource lifetimes, assigns queues, places barriers and fences, and aliases
   transient memory.
5. **Record and submit**: compiled passes are grouped into recording batches (target ≥ 8 per
   frame) recorded in parallel; the submit job submits in order, then presents.

### Pixel canvas

The pixel canvas (`canvas/`) draws a 2D frame at a fixed logical resolution. `CanvasBlend` is
data as well as a draw mode: it derives `Serialize`, `Deserialize` and `Reflect`, so a RON file
such as a canvas particle kind (VFX-19) names it. Each frame runs these passes, all at the `Overlay`
insertion point (after post, before the UI):

1. **Ink passes**, one for each of the first `MAX_INK_LAYERS` ink layers that has stamps. Each
   clears an `R8Unorm` canvas-sized mask (`renderer.canvas2d.ink<i>`) to 0 and draws its stamps'
   coverage (texel alpha times tint alpha) with `BlendMode::Max`.
2. **The light pass**, when `CanvasFrame::lighting` is set: an `Rgba16Float` canvas-sized buffer
   (`renderer.canvas2d.light`) cleared to the ambient (a non-finite component counts as 0). Each
   light adds one quad over its bounding square, clipped to the canvas, with `light_at`'s formula;
   a light with a non-finite position, radius, colour or falloff, or a radius not above 0, is
   skipped on the GPU and in `light_at` alike, and each lit quad with an emissive mask then adds the mask
   (its colour times its alpha times the quad's tint) with the quad's own corners. HUD quads'
   masks and masks whose size differs from the colour texture's are skipped.
3. **The canvas pass**, into the canvas-sized target (`renderer.canvas2d.target`). It draws the
   background, then the lit quads, with each ink layer drawn as one full-canvas quad just before
   the quad at its `before` index (clamped to the HUD marker). Then come the light buffer (one
   full-canvas `Multiply` draw, clamped to [0, 1], when lighting is set), the grade (a multiply,
   then an add) and the HUD quads (`hud_from` onward), which are unlit.
4. **The scale pass** (`renderer.canvas2d.scale`): the target to the output by `CanvasScale`, with
   nearest sampling. A full frame clears the borders; an overlay composites premultiplied.

Every pass draws inside the canvas rectangle, so a quad past the canvas's edge never reaches the
borders, or the world outside the viewport on an overlay frame. The canvas draws before the UI by
its insertion point, `Overlay`, whatever order the features are added in (REND-23).

Each `CanvasBlend` has its own shader output and blend state. Ink layers draw their colour with
`colour.a * coverage` as alpha, in the layer's blend.

| Blend | Shader output | Blend state | Opaque target | Overlay target (premultiplied) |
|---|---|---|---|---|
| `Alpha` | `c` (overlay: `(c.rgb * c.a, c.a)`) | `Alpha` (overlay: `Premultiplied`) | straight alpha over | premultiplied over |
| `Additive` | `(c.rgb * c.a, 0)` | `Additive` | adds light, keeps alpha | adds light; after the composite it brightens the world below too |
| `Multiply` | `(mix(1, c.rgb, c.a), 1)` | `Multiply` | darkens, keeps alpha | scales what the canvas drew; the world below is never darkened |

On an overlay frame, multiply quads and the grade's multiply act only on what the canvas drew,
additive quads brighten the world below, and the grade's add is skipped, since an add cannot be
kept to the canvas's own pixels.

Indexed textures (`R8Unorm` indices and a 256x1 palette) draw in the canvas pass like RGBA
quads, in every blend, through their own pipelines. Ink stamps and emissive masks skip them.

Lighting has two limits. The light buffer is clamped to [0, 1] before it multiplies the canvas,
so a light never brightens a pixel past its own colour, on an 8-bit output and on an scRGB one
alike; a game that needs a glow adds an `Additive` quad. Emissive masks are not depth-tested: a
mask lights whatever lit quad ends up on its pixels, including one drawn over it later; a game
that needs it covered draws the cover as a HUD quad. A white mask draws its quad at full
brightness; a quad that names its own texture is lit by its own colour, so a channel reaches full
brightness only where it is 1. Light colours add in linear RGB in an `f16` buffer: a sum past
about 65,000 saturates (and still lights fully), and negative colours subtract.

A sprite's emissive mask is usually a second texture in the colour sheet's layout. A game clones
the sheet and swaps its texture (`let mut mask = sheet.clone(); mask.texture = mask_tex;`), and
`mask.quad(...)` then gives the matching frame and anchor; no separate mask type is needed.

**Tick interpolation for 2D entities (REND-29).** A 2D game moves its entities once a tick and
draws several canvas frames a tick. `TickPose2d` keeps an entity's `Pose2d` (a position in the
game's own unit and a rotation in radians from +x toward +y) at the start of the tick beside
its current one, with the 3D path's rules: `record` as each tick begins, `set` inside the tick,
`snap` after a teleport (the current pose is drawn until the next record), `shift` for a
correction, and `drawn(alpha)`, which lerps the position and turns the short way, exact at
alpha 1 and above (today's pixels) and at 0 and below. The game converts the drawn pose to
canvas pixels as it converts the current one, so the blend comes before any rounding. A lean
2D client links no physics, so `TickAlphaHold` gives the frame's alpha from
`TickClock::alpha()` with physics' pause rule (held at 1 from a frame that ran fewer ticks than
were due until a tick runs); a client that runs `euc_physics::TickInterpolationPlugin` passes
its `TickAlpha` instead. `TickPose2d` is also a component, and `TickRecorder2d` records every
one in an ECS world. A frame looks like:

```rust
let due = clock.advance(dt);
let ran = client.play_ticks(due);
for _ in 0..ran {
    for e in &mut entities { e.pose.record(); }
    step(&mut entities);                      // moves e.pose with set or snap_to
}
let alpha = hold.alpha(clock.alpha(), ran, due);
for e in &entities {
    let p = e.pose.drawn(alpha);
    quads.push(sheet.quad(clip, sheet.direction_for([p.rotation.cos(), p.rotation.sin()]),
        frame, to_pixels(p.position)));
}
```

**Painted textures (ISO-07c).** `Canvas2d::create_painted_texture(width, height, painter)` adds a
canvas texture (`PAINTED_FORMAT`, RGBA8 sRGB; sampled, copy destination and colour target) that a
peer crate fills on the GPU: each frame the canvas draws, its first pass `renderer.canvas2d.paint`
calls every painter with a `CanvasPaint` (the frame's command encoder outside a render pass, the
device, the target texture and its size), before the ink, light and quad passes. Quads, ink
stamps and emissive masks use it like any canvas texture. It keeps no CPU copy: after a device
loss it is made again, transparent, and the same painter fills it. The renderer knows nothing of
what a painter draws; `euc_iso`'s GPU path is the first user (peer edge iso → renderer).

### Render graph compile

```text
Declared:  A(write GBuf) -> B(read GBuf, write Light) -> C(read Light, write HDR) -> Post
           D(async_ok: write AO)  -> B reads AO
Compiled:  graphics: A ─barrier(GBuf: RT→SRV)─> B ─> C ─> Post
           compute :     D ─release(AO)───────┘ acquire(AO) before B; fence value v
Transients: GBuf [A..B], AO [D..B], Light [B..C] -> GBuf and HDR alias the same heap range
```

- **Resource versions**: each write creates a new version; reads bind to the latest version
  before the reader in declaration order. This makes read-after-write explicit and catches
  accidental write-after-read hazards at build time.
- **Barrier placement**: for each resource version, the compiler knows producer and consumer
  accesses and emits the narrowest RHI barrier. It splits barriers when there is at least one
  unrelated pass between producer and consumer (begin after producer, end before consumer).
- **Aliasing**: lifetimes are intervals over the compiled pass order; resources are bucketed by
  heap compatibility and packed by a greedy interval colouring (largest-first). Aliasing barriers
  are inserted when a range changes owner. Typical saving at 4K: 35–50% of transient memory.
- **Async compute**: passes declare `async_ok` and an estimated cost. The scheduler moves a pass
  to the compute queue if its inputs are ready early enough to overlap at least one graphics pass
  of similar cost, and if the cross-queue fence count stays ≤ 4 per frame. Decisions are cached
  per topology hash.
- **Topology cache**: the graph shape rarely changes between frames. The compiler hashes pass
  names, flags and resource descriptors; on a hit it reuses the compiled schedule and only patches
  per-frame parameters, keeping compile cost ≈ 50 µs.

### GPU scene

```text
GpuScene buffers (SoA, persistent, device-local)
  transforms      : [Affine3x4 f32 camera-relative-at-rebase]   48 B/instance
  prev_transforms : [Affine3x4]                                 48 B
  bounds          : [center f32x3, radius f32, extents f16x3]   ~24 B
  ids             : [geometry_id u32, material_id u32, flags u32, lod_bias f16, pad]  16 B
  instance_ext    : feature-owned extension columns (skinning offset, wind params, ...)
Slot allocator: free list; slot = RenderInstance id; stable while the entity lives.
Delta upload: per frame, list of (slot, column, value) -> scatter compute pass.
```

- **Precision (D11)**: world positions are `f64` in the ECS. The GPU scene stores transforms
  relative to a *render origin* that world-partition's `OriginPolicy` keeps near the camera. The
  renderer rebases only when an `OriginShift` arrives. Per-frame, the view matrix carries only the camera offset from
  the render origin, so every value stays within `f32` precision (≤ 0.1 mm at 2 km).
- **Incremental updates**: only instances whose transform or render data changed upload. Static
  world geometry (most of 50M instances) never re-uploads after streaming in.
- **Scale**: up to 16M resident instances on console baseline (≈ 2.2 GB at full columns would be too
  much; static instances use a compact 32 B layout with transforms derived from cell-local
  quantised positions, see Data formats).
- **Storage budget (REND-48)**: `SCENE_STORAGE_BUFFERS` is 3 and the scene takes at most
  `SCENE_STORAGE_BUDGET` (3) storage buffers in any stage, leaving 5 of WebGPU's guaranteed 8 for
  each pass's own bindings. The per-instance tables and both palettes share one packed binding,
  which must fit one storage binding; see Risks.
- **Models (REND-38)**: the parts of a multi-material model are one slot each (each draws with
  its own material) drawn from one shared full-layout entry, so a model moves, snaps and uploads
  as one instance and its parts cull against one sphere.

### Views

- A `View` is a description plus per-frame results (visible instance lists, HZB, history buffers).
  Views have a `ViewKind` (`Main`, `SplitScreen`, `Editor`, `Shadow`, `Probe`, `Capture`, `Mirror`)
  and a feature mask, so a shadow view skips material resolve and an editor viewport can enable
  debug passes without affecting the game view.
- Per-view history (previous depth, colour, motion) is a persistent graph resource keyed by view ID,
  needed by TAA, GI and occlusion culling. A history pair that no pass has asked for in 8 frames
  (`POOL_KEEP_FRAMES`, the transients' grace) is freed by `ResourcePool::end_frame`, so an effect
  or setting turned off, or a view gone, gives its memory back without a cut or resize (POST-17).
- View priority drives budget: secondary views (mirrors, scopes) render at reduced resolution and
  refresh rate under load. A scope in a competitive shooter is a `Mirror`-class view with a
  dedicated priority so it never drops below 1/2 main-view refresh.

### Visibility buffer and deferred hybrid pipeline

```text
[Geometry] cull + raster -> VisBuffer (u32 instance+triangle id, 64-bit with depth for SW raster)
   -> [Renderer] material classify: tile 8x8 -> material bins -> indirect draw args (8 × 8 tile quads)
   -> [Materials] resolve per material: reconstruct barycentrics, evaluate BSDF inputs
        -> thin G-buffer (normal oct 2x16, base colour 3x8, material AO 8, roughness/metal 2x8, material flags)
   -> [Lighting] direct + GI composition -> HDR
   -> [Renderer] forward+ translucency (sorted), [VFX] particles
   -> [Post] TAA/upscale/tonemap -> UI composite -> present
```

Resolution (delegated review, 2026-10-26): material flags are the model word in `gbuffer.emissive`
alpha (Data formats, thin G-buffer).

Why: the visibility buffer decouples geometry cost (micro-triangles, millions of instances) from
material cost (shaded once per pixel, not per overdraw). A thin G-buffer is kept because lighting,
GI and denoisers need stable per-pixel inputs and screen-space passes.

### Virtual texturing

- Each `VirtualTexture` has a page size of 128×128 texels + 4-texel border, BC7/BC5/BC6H physical
  pages in a shared atlas (default 8k×8k per format), and a mip-chained indirection texture.
- A feedback pass writes requested `(vt_id, page, mip)` at 1/16 screen resolution into a buffer;
  the CPU (frame N−2 readback) deduplicates, prioritises by mip and screen coverage, and issues
  `IoRequest`s with `Deadline` = next 2 frames for near mips, longer for far mips.
- Runtime-produced VTs (terrain layers, decals) skip the tile stream: the renderer hands the
  deduplicated page list to the owner's `VtPageProducer::compose_pages`, which adds GPU passes
  that draw those pages into the physical atlas (≤ 64 pages per frame per producer).
- Persistent marks (tyre tracks, scorch) go through a stamp queue: vfx calls `stamp`, the renderer
  hands each stamp to the runtime VTs whose producer accepts stamps and whose area covers it, and
  invalidates the touched pages. The producer (terrain) stores the stamps and recomposes them.
- Missing pages fall back to the nearest resident parent mip; nothing blocks. Physical pages
  evict LRU with a budget from `ResidencyManager`.
- Sampler-feedback hardware (v3) replaces the feedback pass where available.

### Threading and timeline

```text
Frame N (single-player, 2 frames in flight)
 Main:     [Extract N]......................................[Extract N+1]
 Render:          [Prepare N][Build+Compile N][Record N x8 jobs][Submit N]
 GPU:                                                      [GPU N-1 ...][GPU N]
Competitive (1 frame in flight): LatencyProvider::sleep before input; Extract N directly
followed by Prepare/Record; GPU N starts as soon as Submit N completes.
```

All render work runs as kernel jobs (`TaskPriority::High` for record/submit, `Background` for VT
analysis and PSO prewarm). No render code runs on the main thread except the swapchain acquire
handshake where the platform requires it.

### Memory

- Render-world tables and extraction queues use `MemTag::Render`; extraction queues come from
  per-frame arenas (reset after Prepare).
- GPU memory budgets: transient heap (target ≤ 1.2 GB at 4K), GPU scene (≤ 1 GB), VT physical
  caches (≤ 1.5 GB), all reported via RHI `RhiMemoryReport`.

## Public API sketch

Signatures only. `RenderGraph`, `PassBuilder`, `RenderFeature`, `View`, `GpuScene`,
`RenderInstance`, `VirtualTexture` and `FrameContext` are canonical names.

```rust
// ---------- Plugin and feature registration ----------
pub struct RendererPlugin { pub desc: RendererDesc }
impl EnginePlugin for RendererPlugin { /* registers Extract systems, resources, agent surface */ }

#[derive(Clone, Debug, Reflect)]
pub struct RendererDesc {
    pub max_frames_in_flight: u8,          // mirrors rhi.max_frames_in_flight
    pub max_instances: u32,
    pub transient_heap_bytes: u64,
    pub pipeline: PipelineKind,            // Forward2D (P1), Forward3D (P2 bootstrap), VisibilityBuffer (P2+)
}

/// Implemented by every rendering crate (geometry, lighting, vfx, terrain, ui, ...).
pub trait RenderFeature: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    /// Register ECS extraction systems and render-world resources once at startup.
    fn register(&mut self, reg: &mut FeatureRegistrar);
    /// Per frame, after extraction queues are drained. Allocate GPU-scene slots, uploads.
    fn prepare(&mut self, ctx: &mut PrepareContext<'_>);
    /// Per frame per view: add passes at insertion points.
    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &FrameContext);
    /// Settings exposed in editor and to scalability (reflected, cvar-backed).
    fn settings(&self) -> Option<&dyn Reflect> { None }
    /// Estimated GPU cost per view at current settings, used by budget scaling.
    fn cost_estimate(&self, _view: &View) -> GpuCostEstimate { GpuCostEstimate::UNKNOWN }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub enum InsertionPoint {
    PreDepth, VisibilityBuffer, MaterialClassify, MaterialResolve,
    PostGeometry, // the opaque G-buffer is whole and no water is over it: read only
    Lighting, Translucency, PostOpaque, Post, Overlay, Ui, Debug, Present,
}

// ---------- Render graph ----------
pub struct RenderGraph { /* passes, virtual resources, topology hash */ }

impl RenderGraph {
    pub fn create_texture(&mut self, name: &'static str, desc: GraphTextureDesc) -> GraphTexture;
    pub fn create_buffer(&mut self, name: &'static str, desc: GraphBufferDesc) -> GraphBuffer;
    pub fn import_texture(&mut self, name: &'static str, tex: Texture, state: TextureState) -> GraphTexture;
    pub fn import_buffer(&mut self, name: &'static str, buf: Buffer, access: AccessScope) -> GraphBuffer;
    /// Persistent per-view history resource (TAA, GI, HZB).
    pub fn history_texture(&mut self, view: ViewId, name: &'static str, desc: GraphTextureDesc) -> HistoryTexture;

    pub fn add_pass<F>(&mut self, name: &'static str, point: InsertionPoint, kind: PassKind, setup: F)
    where F: FnOnce(&mut PassBuilder) -> PassExecutor;

    pub fn export_texture(&mut self, tex: GraphTexture, final_state: TextureState) -> Texture;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassKind { Raster, Compute { async_ok: bool }, Copy, RayTracing }

pub struct PassBuilder<'g> { /* ... */ }

impl<'g> PassBuilder<'g> {
    pub fn read_texture(&mut self, t: GraphTexture, usage: TextureRead) -> GraphTexture;
    pub fn write_texture(&mut self, t: GraphTexture, usage: TextureWrite) -> GraphTexture; // returns new version
    pub fn read_buffer(&mut self, b: GraphBuffer, usage: BufferRead) -> GraphBuffer;
    pub fn write_buffer(&mut self, b: GraphBuffer, usage: BufferWrite) -> GraphBuffer;
    pub fn color_target(&mut self, slot: u8, t: GraphTexture, load: LoadOp, store: StoreOp) -> GraphTexture;
    pub fn depth_target(&mut self, t: GraphTexture, load: LoadOp, store: StoreOp) -> GraphTexture;
    pub fn cost_hint(&mut self, gpu_us: f32);
    pub fn side_effect(&mut self); // keeps the pass even if outputs are unused (readbacks, captures)
}

/// Boxed recording closure; runs on a kernel job with a resolved context.
pub type PassExecutor = Box<dyn FnOnce(&mut PassContext<'_>) + Send>;

pub struct PassContext<'a> {
    pub encoder: &'a mut CommandEncoder,
    pub resources: &'a ResolvedResources,   // graph handles -> RHI handles + bindless indices
    pub frame: &'a FrameContext,
}

// ---------- Views ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct ViewId(u32);

#[derive(Clone, Debug, Reflect)]
pub struct View {
    pub id: ViewId,
    pub kind: ViewKind,                 // Main, SplitScreen, Editor, Shadow, Probe, Capture, Mirror
    pub camera_pos: WorldPos,           // f64
    pub rotation: Quat,
    pub projection: Projection,         // Perspective { fov_y, near, far: Option<f32> (reverse-Z infinite) } | Ortho
    pub viewport: Viewport,             // pixel rect within target, render scale
    pub jitter: Vec2,
    pub target: ViewTarget,             // Swapchain(window), Texture(GraphTexture), Offscreen
    pub feature_mask: FeatureMask,
    pub quality: QualityTier,           // Low, Medium, High, Ultra, Cinematic
    pub priority: u8,
    pub fade: ViewFade,                 // near and sight fades for flagged instances (REND-59); off by default
}

/// Camera component consumed by extraction to produce Main/SplitScreen views.
#[derive(Component, Reflect, Clone)]
pub struct RenderCamera { pub projection: Projection, pub order: i32, pub target: CameraTarget, pub feature_mask: FeatureMask }

// ---------- GPU scene ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct RenderInstance(u32);   // slot in GpuScene; stable for the entity's lifetime

pub struct GpuScene { /* SoA GPU buffers, slot allocator, delta lists */ }

impl GpuScene {
    pub fn allocate(&mut self, init: &InstanceInit) -> Result<RenderInstance, RenderError>;
    pub fn free(&mut self, inst: RenderInstance);
    pub fn set_transform(&mut self, inst: RenderInstance, world: &Transform, pos: WorldPos);
    pub fn set_ids(&mut self, inst: RenderInstance, geometry: GeometryId, material: MaterialId, flags: InstanceFlags);
    /// Feature-owned extension columns (e.g. skinning offsets from character-rendering).
    pub fn register_column<T: GpuPod>(&mut self, name: &'static str) -> ColumnId<T>;
    pub fn set_column<T: GpuPod>(&mut self, col: ColumnId<T>, inst: RenderInstance, value: T);
    pub fn render_origin(&self) -> WorldPos;
    pub fn buffers(&self) -> GpuSceneBuffers;      // bindless indices for shaders
    pub fn stats(&self) -> GpuSceneStats;
}

/// ECS component linking an entity to its GPU-scene slot; maintained by extraction.
#[derive(Component, Reflect, Clone, Copy)]
pub struct RenderInstanceRef(pub RenderInstance);

// ---------- Frame context ----------
pub struct FrameContext {
    pub frame_index: u64,
    pub time: f64,
    pub delta_time: f32,
    pub tick_alpha: f32,                // interpolation factor between last two ticks
    pub views: SmallVec<[View; 4]>,
    pub scene: GpuSceneBuffers,
    pub quality: QualityTier,
    pub debug: DebugViewFlags,
    pub device: Device,
}

// ---------- Virtual texturing ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct VirtualTextureId(u32);

pub struct VirtualTexture { /* page table, indirection texture, format, residency */ }

impl VirtualTexture {
    pub fn id(&self) -> VirtualTextureId;
    pub fn bindless(&self) -> VtBindings;     // indirection + physical atlas indices
    pub fn residency(&self) -> VtResidencyStats;
    /// Hint from gameplay/world (e.g. fast travel destination) to pre-request pages.
    pub fn prefetch(&self, region: VtRegion, mip: u8, deadline: Deadline);
}

pub struct VirtualTextureSystem { /* atlases, feedback analysis, request queue */ }
impl VirtualTextureSystem {
    /// Cooked VT: pages stream from `.mpak` tile chunks.
    pub fn create(&mut self, desc: &VirtualTextureDesc, source: AssetId) -> Result<VirtualTextureId, RenderError>;
    /// Runtime VT: pages are composed on the GPU by another crate (terrain, decals). Built
    /// (REND-44) returning `VtError`, as the rest of the system.
    pub fn create_runtime(&mut self, desc: &VirtualTextureDesc, producer: Box<dyn VtPageProducer>) -> Result<VirtualTextureId, VtError>;
    /// Marks a world rectangle stale so its resident pages are composed again (paint, road, decal edits).
    pub fn invalidate(&mut self, id: VirtualTextureId, region: VtRegion);
    /// Queues a persistent mark for every runtime VT that accepts stamps and covers it (vfx is the caller).
    pub fn stamp(&mut self, stamp: VtStamp);
    pub fn destroy(&mut self, id: VirtualTextureId);
    pub fn get(&self, id: VirtualTextureId) -> Option<&VirtualTexture>;
}

/// Implemented by the crate that owns a runtime VT's content (terrain first).
/// Built (REND-44) as `Send + 'static` (the feature keeps it behind its lock) with a
/// `VtComposeContext`: the device, shaders, frame, and the atlas's graph name, format and side.
pub trait VtPageProducer: Send + 'static {
    /// Per frame: add passes that draw `pages` into the physical atlas slots the renderer assigned.
    fn compose_pages(&mut self, pages: &[VtPageRequest], graph: &mut RenderGraph, ctx: &VtComposeContext);
    /// Drains queued persistent marks; the producer stores them. Return false to refuse stamps.
    fn accept_stamps(&mut self, _stamps: &[VtStamp]) -> bool { false }
}

/// A persistent mark that vfx stamps into runtime VTs. Decal assets are opaque `AssetId`s here.
#[derive(Clone, Copy, Debug, Reflect)]
/// Built with a `u32` seed (reflection has no 64-bit integers).
pub struct VtStamp { pub decal: AssetId, pub pos: WorldPos, pub normal: Vec3, pub rotation: f32, pub size_m: Vec2, pub seed: u32 }

// ---------- Captures ----------
pub struct CaptureRequest { pub view: View, pub settings: CaptureSettings /* fixed jitter, exposure, time */ }
pub fn request_capture(world: &mut World, req: CaptureRequest) -> CaptureTicket;

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum RenderError {
    #[error("GPU scene full ({0} instances)")]
    SceneFull(u32),
    #[error("render graph cycle or hazard: {0}")]
    GraphInvalid(String),
    #[error("transient heap budget exceeded: need {need} bytes, have {have}")]
    TransientBudget { need: u64, have: u64 },
    #[error(transparent)]
    Rhi(#[from] RhiError),
}
```

Example feature (what a rendering crate writes):

```rust
impl RenderFeature for SelectionOutline {
    fn name(&self) -> &'static str { "editor.selection_outline" }
    fn register(&mut self, reg: &mut FeatureRegistrar) { reg.extract_system(extract_selected); }
    fn prepare(&mut self, _ctx: &mut PrepareContext<'_>) {}
    fn build(&mut self, view: &View, g: &mut RenderGraph, _ctx: &FrameContext) {
        if view.kind != ViewKind::Editor { return; }
        g.add_pass("outline", InsertionPoint::Debug, PassKind::Compute { async_ok: false }, |pb| {
            let ids = pb.read_texture(self.hit_proxy, TextureRead::Storage);
            let out = pb.write_texture(self.scene_color, TextureWrite::Storage);
            Box::new(move |pc| { /* dispatch outline shader */ let _ = (ids, out, pc); })
        });
    }
}
```

## Data formats and schemas

- **GPU scene layouts** (shared with shaders via a generated Slang/WGSL header from `euc_reflect`
  `GpuPod` types, so CPU and GPU structs cannot drift):
  - Dynamic instance (full): 136 B (transform 48, prev 48, bounds 24, ids 16). As built
    (REND-34): 176 B, a 32-byte slot record (index, palette, flags, geometry, material) and 144 B
    of data (transform 48, previous 48, bounds 16, tint 16, emission 16).
  - Static instance (compact): 32 B, eight `u32` words (`StaticInstance`, REND-10): cell-local
    position as `QuantizedWorldPos` at `QuantBits::U24` in the owning cell's `CellFrame` (24 bits
    on X and Z, 30 on Y: 128 m cell → 4 µm steps), rotation as a 47-bit `QuantizedQuat`, uniform
    scale `f32`, geometry id u32, material id u32, cell index 20 bits, flags 12 bits. Words:
    `x | y[0..8] << 24`, `z | y[8..16] << 24`, rotation low, `rotation high | y[16..30] << 18`,
    geometry, material, `cell | flags << 20`, scale. It is the slot's record on the GPU and nothing
    else: `SCENE_WGSL`'s accessors decode it in place from its cell's entry (REND-34). A full
    instance's record has the cell bits all ones.
  - Static cell entry: 32 B, `[offset.xyz, horizontal step]`, `[vertical step, 0, 0, 0]`: the
    cell frame's origin measured from the scene origin. A move of the origin rewrites these.
- **Visibility buffer** (`euc_renderer::vis`): `vis.ids` is `R32Uint`, `((cluster + 1) << 7) |
  triangle`, 0 for no geometry. `vis.clusters` holds 16-byte records `[slot | min(lod, 15) << 28,
  first_index, base_vertex, triangles | source << 8]` (at most 128 triangles; source 0 static,
  1 skinned). `material.bins` holds 16 bytes a `MaterialId`, `[6, tiles, 0, first_tile]`, a
  non-indexed indirect draw of 8 × 8 tile quads; `material.tiles` holds tiles packed `x | y << 16`.
- **Thin G-buffer** (`euc_renderer::deferred`; 32 B/px of colour targets plus depth, the device
  floor's `max_color_attachment_bytes_per_sample`):

  | Target | Format | Holds |
  |---|---|---|
  | `gbuffer.albedo` | `Rgba8UnormSrgb` | base colour; alpha is material occlusion |
  | `gbuffer.normal` | `Rgba16Float` | octahedral normal in `xy`, roughness in `z`, metallic or the model's slot in `w` |
  | `gbuffer.emissive` | `Rgba16Float` | emitted radiance in `rgb`; alpha is the model word |
  | `gbuffer.motion` | `Rg16Float` | screen-UV motion since last frame |
  | `gbuffer.ids` | `R32Uint` | `slot + 1` in bits 0..28, LOD in bits 28..32 |

  The model word is `id | param << 4`, an integer in 0..=2047 stored exactly in f16: id 0 is the
  standard model, 1..=14 are registered models, 15 is reserved for the extended target (REND-15),
  and `param` holds 7 bits the model defines. The clear value and every standard pixel write +0.0.
  Decode is `u32(round(clamp(a, 0, 2047)))`. Rules: only G-buffer encoders write alpha (decals
  write emissive with mask `0b0111`); readers use `textureLoad`, and nothing blends, filters,
  downsamples or averages the word, so passes that gather neighbours decode each tap and mask by
  id. `normal.xy` and `normal.z` keep their meaning for every model; `normal.w` is metallic unless
  the model declares `uses_metallic_slot`, and then every reader that does not evaluate the model
  reads metallic 0.
- **`GeometryId` / `MaterialId`**: opaque u32 indices into renderer-owned GPU tables. Allocated by
  [geometry](geometry.md) and [materials-shaders](materials-shaders.md) through registries the
  renderer exposes, so the GPU scene never depends on those crates.
- **`MaterialGpuInfo`** (renderer-owned GPU table indexed by `MaterialId`, 16 B): `{flags u32
  (MASKED, TWO_SIDED, WPO, TRANSLUCENT, DECAL), wpo_max_m f16, resolve_bin u16,
  masked_shader_index u32, params_offset u32}`. Written by [materials-shaders](materials-shaders.md);
  read by [geometry](geometry.md) culling/raster and by material binning, so neither peer depends
  on the other.
- **Virtual texture cooked format**: tiles of 136×136 (128 + 2×4 border) pre-compressed per
  format, stored in `.mpak` tile chunks with a page index `{vt_id, mip, x, y} → (package offset, size)`;
  produced by [asset-pipeline](../assets/asset-pipeline.md) processors registered by this crate. Built so far
  (APIPE-43): a built-in step of the pipeline cooks texture assets marked `virtual: true` to `MVTX`
  pages, a sub-asset of the texture, because the cook binary links no renderer crate.
- **Render graph dump (JSON)**: `{frame, passes:[{name, point, queue, inputs:[...], outputs:[...],
  gpu_us}], resources:[{name, desc, first, last, heap_offset, aliased_with:[...]}], barriers:[...]}`.
  Used by the editor visualiser, agents and golden tests.
- **Capture output**: EXR (linear HDR) or PNG (tonemapped) plus JSON sidecar `{view, frame, jitter,
  exposure, build, caps_hash}` for goldens.
- **Render settings asset** (`RenderSettings`, RON): quality tier presets per platform and mode
  (single-player, competitive), feature enables, budgets.

**CVars owned**

| CVar | Default | Meaning |
|---|---|---|
| `r.pipeline` | `deferred` | `forward2d`, `forward3d` (not built), `deferred`, `visbuffer` |
| `r.quality` | platform preset | `low`..`cinematic` |
| `r.async_compute` | `true` | Allow async compute scheduling. Needs the RHI's `rhi.async_compute` |
| `r.graph.alias_transients` | `true` | Transient aliasing (off for debugging) |
| `r.graph.validate` | `true` in debug | Hazard checks at build time |
| `r.vt.feedback_scale` | `16` | Feedback buffer downscale |
| `r.vt.atlas_size` | `8192` | Physical atlas size per format |
| `r.max_instances` | `16_000_000` | GPU scene capacity |
| `r.scene.compact_static` | `true` | Static instances that fit use the 32-byte layout (off: the full layout, for comparing) |
| `r.debug_view` | `none` | Debug view selection |
| `r.secondary_view_scale` | `0.5` | Resolution scale for mirrors/scopes under load |

## Integration points

| Module | Renderer consumes | Renderer provides |
|---|---|---|
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem`, `Scope`, `TaskPriority`, `FrameLoop`, `FramePhase`, `EnginePlugin` | Render phases registered as `FramePhase` callbacks |
| [ecs](../core/ecs.md) | `Extract` schedule, `Changed<T>`, `Query`, `World` | `RenderCamera`, `RenderInstanceRef` components; `RenderWorld` |
| [math](../core/math.md) | `WorldPos`, `Transform`, `Affine3`, `Frustum`, `Aabb`, `QuantizedQuat` | — |
| [memory](../core/memory.md) | `FrameAllocator`, `MemTag::Render`, `MemoryPressure` | Budget reports |
| [reflection](../core/reflection.md) | `Reflect`, `CVar<T>` | Reflected settings and `GpuPod` layouts for header generation |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `BudgetMonitor`, `DebugDraw` (renders its primitives) | GPU pass timings, debug-draw render feature |
| [io-streaming](../assets/io-streaming.md) | `IoRequest`, `IoPriority`, `Deadline`, `StreamHandle<T>`, `ResidencyManager`, `Vfs` screenshots write mount | VT page requests and budgets; player screenshot files |
| [asset-database](../assets/asset-database.md) / [asset-pipeline](../assets/asset-pipeline.md) | `AssetId`, `AssetRef<T>`, `Processor` registration, `AssetChanged` | VT tile processor, render settings importer |
| [world-partition](../world/world-partition.md) | `OriginShift` event, `CellId`, `StreamingSource` (camera) | Camera-predicted look-ahead as a streaming source hint |
| [rhi](rhi.md) | `Device`, `Queue`, `CommandEncoder`, `Buffer`, `Texture`, `BindlessHeap`, `Fence`, `Swapchain`, `PresentMode`, `GpuTimestamp`, placed resources | Barriers and queue transfers (computed), frame-end calls |
| [geometry](geometry.md) | `CullingPass`, visibility-buffer passes (as a `RenderFeature`) | `GpuScene`, `View`, HZB history, `GeometryId` registry, `VisibilityBuffer` insertion point |
| [materials-shaders](materials-shaders.md) | Material resolve passes, `MaterialDomain` pipelines | Material tile bins and indirect args, `MaterialId` registry |
| [character-rendering](character-rendering.md), [lighting-gi](lighting-gi.md), [environment](environment.md), [vfx](vfx.md), [terrain-foliage](../world/terrain-foliage.md) | `RenderFeature` implementations; terrain's `VtPageProducer`; vfx `VtStamp`s | Insertion points, GPU-scene extension columns, `VirtualTexture`, `create_runtime` and the stamp queue (terrain stores stamps, vfx writes them) |
| [post-upscaling](post-upscaling.md) | `PostStack` feature, `DynamicResolution` (sets render scale) | Per-view jitter, motion vectors, history, per-feature cost estimates |
| [ui-runtime](../gameplay/ui-runtime.md) | UI draw lists as a `RenderFeature` at `Ui` | UI composite pass, world-space UI views |
| editor-shell (studio), world-editor (studio) | — | Editor views, hit-proxy buffer, selection outline, graph visualiser data |
| [verification](../ai-tooling/verification.md) | — | Deterministic captures, render graph dumps, benchmark scenes |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `render.*` commands |

**Interface requests**

- **Renderer-owned additions**: `GeometryId`, `MaterialId` (opaque GPU-table indices),
  `MaterialGpuInfo`, `InsertionPoint`, `ViewId`, `RenderCamera`, `RenderInstanceRef`. These are needed so lower-level
  renderer code can reference geometry and materials without depending on L3 peers. They are
  owned by this crate.
- **Kernel**: `FrameLoop` must expose `tick_alpha` (interpolation factor) and a late-camera hook
  point (`FramePhase::LateCamera` or equivalent) just before render view setup.
- **World partition** (accepted in its integration points): the renderer adds a
  `StreamingSource` to its predicted camera.
- **Terrain-foliage** (answered): runtime producer callback for `VirtualTexture` is
  `VirtualTextureSystem::create_runtime` with `VtPageProducer::compose_pages`; the stamp queue
  for vfx's persistent marks is `VirtualTextureSystem::stamp` and `VtPageProducer::accept_stamps`.

## Performance budgets

Console-baseline reference machine, flagship benchmark scene (city block at night, 2M visible
instances, 1440p internal, 4K output) unless stated.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Renderer CPU (extract drain + prepare + build + compile), single-player | ≤ 1.5 ms | 2.5 ms | Tracy `euc.render.*` excluding feature recording |
| Same, competitive profile (120 fps) | ≤ 0.9 ms | 1.5 ms | same |
| Render graph compile, topology cache hit (300 passes) | ≤ 50 µs | 150 µs | `bench_graph_compile_cached` |
| Render graph compile, cold (300 passes) | ≤ 0.8 ms | 2 ms | `bench_graph_compile_cold` |
| Extraction cost per changed dynamic instance | ≤ 40 ns | 80 ns | `bench_extract_100k_dynamic` |
| GPU-scene delta upload, 100k changed instances | ≤ 0.15 ms GPU | 0.3 ms | GPU timestamps |
| Origin rebase of 16M instances | ≤ 1.5 ms (amortised over 2 frames) | 3 ms | `bench_rebase`: CPU time of `GpuScene::rebase` and the upload for 4,096 static cells and 16,384 full instances, which is the whole cost at any number of compact instances since REND-34 (a move does no GPU work per static instance; REND-33); bytes in `bench_rebase_bytes` |
| Material classify + binning at 1440p | ≤ 0.15 ms GPU | 0.3 ms | GPU timestamps |
| Transient memory at 4K output (aliasing on) | ≤ 1.2 GB | 1.6 GB | graph dump stats |
| Aliasing saving vs no aliasing | ≥ 35% | ≥ 25% | graph dump stats |
| VT page latency (request → resident) for near mips at 300 km/h drive | ≤ 2 frames p95 | 4 frames | `vt.page_latency_frames` |
| VT feedback + analysis CPU | ≤ 0.2 ms | 0.5 ms | Tracy |
| Frames with visible VT fallback > 2 mips | ≤ 0.1% | 1% | `vt.fallback_frames` in drive soak |
| Late camera update to GPU start (competitive) | ≤ 1 ms | 2 ms | Latency markers |
| Hitches (frame > 2× budget) attributable to renderer in 1-hour soak | 0 | 0 | soak gate |

Engine context: README §2.3 allots 4 ms (60 fps) / 2.5 ms (120 fps) render submission CPU. The
renderer core takes ≤ 1.5 / 0.9 ms; feature recording and RHI take the rest. GPU frame budgets per
feature are listed in their docs and summed by the budget table in the editor's GPU budget panel.

## Open-source starting points

Verify current versions at implementation time.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `bevy_render` / `bevy_core_pipeline` (MIT/Apache-2.0) | latest stable 0.x | Reference + selective 1 | Study extraction model and render-graph API; borrow sprite batching and 2D/forward paths for P1–P2 | Tied to Bevy ECS and its own `wgpu` wrapper; no automatic barriers or aliasing (wgpu tracks), no async compute, no GPU scene at 16M instances | Do not depend on it at runtime; port the useful ideas (extract-into-render-world) into our feature API. Why: our graph must drive the explicit RHI |
| `kajiya` (MIT/Apache-2.0, Embark, archived) | last release | Reference | Rust render graph with automatic barriers on Vulkan, GI research | Archived; Vulkan only; research code | Study its graph and temporal-resource handling for v2 |
| `bytemuck` (MIT/Apache-2.0/zlib) | latest stable | 0 | `GpuPod` casting of GPU structs | None | Keep |
| `encase` (MIT/Apache-2.0) | latest stable | 1 | WGSL/std430 layout correctness for uniform/storage structs in v1 | WGSL-centric; we also emit Slang headers | Replace with our `euc_reflect`-driven header generator in v2 so CPU/GPU layouts come from one source |
| `petgraph` (MIT/Apache-2.0) | latest stable | 0 | Graph algorithms in the cold compile path and visualiser | Allocates; not for the cached hot path | Keep for cold path and tools; hot path uses our flat arrays |
| `egui` (MIT/Apache-2.0) | latest stable | 0 | Debug overlays and render graph visualiser in the bootstrap editor | Immediate-mode; not for shipping HUD | Keep for tools; in-game UI is [ui-runtime](../gameplay/ui-runtime.md) |
| `image`, `exr` (MIT/Apache-2.0) | latest stable | 0 | Capture output (PNG, EXR) | CPU encode cost; fine for tools | Keep |
| Frostbite FrameGraph (GDC 2017), "Render graphs and Vulkan" (Granite, MIT) | — | Reference | Design reference for aliasing, barriers, async compute | — | Study |

There is no open-source Rust renderer that provides a visibility-buffer pipeline, a 16M-instance
GPU scene and virtual texturing at our scale; v2 is in-house by plan.

## Everything needed to be fully operational

- **RHI** v1 for P1–P3, native v2 for P4+ (async compute, aliasing, bindless).
- **Shader library** (`shaders/` in the workspace): common headers (GPU scene, views, VT sampling,
  bindless helpers), generated from `GpuPod` types by [materials-shaders](materials-shaders.md)' toolchain.
- **Render features** from sibling crates: geometry, materials, lighting, post, UI as the minimum set for P2.
- **Benchmark scenes** in `euc_renderer/bench_scenes`, generated deterministically from seeds.
- **Editor UI**: render graph visualiser (DAG + resource lifetime Gantt with aliasing), GPU budget
  panel (per feature, per view), debug-view selector, view inspector, VT residency heat map,
  GPU-scene browser (instance by entity), capture button.
- **Golden-image infrastructure** with [verification](../ai-tooling/verification.md)'s `GoldenStore`.
- **Docs**: rustdoc with examples; a "writing a render feature" guide; `AGENT.md` with invariants.

### Definition of done (v1, P1–P2)

- [ ] Items 1–4, 6–8, 10–14, 16, 18–22 exist behind the API in this doc, on the `wgpu` RHI (item 4 reuses transient textures by lifetime; aliasing heaps wait for RHI v2).
- [ ] P1 2D game renders through the `Forward2D` pipeline as render features; the P2 course through the visibility-buffer pipeline.
- [ ] Render graph hazard validation catches the seeded-hazard suite (≥ 95%).
- [ ] Deterministic captures bit-exact on CPU adapters across runs.
- [ ] Render graph dump and capture available through the agent surface and editor.
- [ ] No feature crate calls the RHI outside a pass executor (lint).

v2 (P4) adds: items 5, 9, 15, 17, 23; aliasing heaps on RHI v2; 16M-instance GPU scene;
virtual texturing for terrain; all hard limits met.
v3 (P7) adds: all targets in the flagship soak; sampler-feedback VT; GPU-generated passes via work graphs.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Resource versioning, pass culling, topology hashing, slot allocator, VT request dedupe and priority | 100% of listed behaviours; line coverage ≥ 90% for graph compiler |
| Property | Random graphs (≤ 500 passes, random reads/writes, async flags): compiled schedule respects every declared dependency; no two aliased resources overlap in lifetime; every access has a covering barrier | 10k graphs per PR, 1M nightly; zero violations |
| Property | Compiled barriers replayed through the RHI validation layer | Zero validation errors |
| Seeded hazards | 60 broken feature setups (read before write, write-after-read without version, missing side effect, cross-view history misuse) | ≥ 95% caught at build time with actionable error |
| Golden image | 30 reference scenes per pipeline (`Forward2D`, `Forward3D`, `VisibilityBuffer`) incl. editor viewports and split-screen | CPU adapter: bit-exact. GPU runners: FLIP mean ≤ 0.01, p99 ≤ 0.05 |
| Determinism | Capture the same scene twice with fixed jitter/time on the same build | Bit-identical |
| Precision | Render a 1 mm checker 100 km from world origin; compare against origin render | FLIP ≤ 0.005 with the origin at the camera, and ≤ 0.08 with it 2 km away, world partition's rebase distance (0.061 measured at about 7 pixels a millimetre; the curve is pinned); no jitter > 0.1 px over 600 frames of camera motion with origin moves; a compact instance within 28 µm of its `f64` position 100 km out (REND-33: `tests/precision.rs`, `tests/static_instances.rs`) |
| Streaming | Drive at 300 km/h across the P4 benchmark route | VT fallback > 2 mips ≤ 1% of frames; zero hitches |
| Perf | Bench suite above | Hard limits block merge; > 5% regression blocks merge unless approved |
| Soak | 1-hour flagship soak with streaming, PIE start/stop, view add/remove | No memory growth > 1%; zero validation errors; zero hitches from renderer |
| Fuzz | Render settings RON, capture sidecar parsing | 1 CPU-hour nightly, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: types in this doc as stubs; compile-only.
2. **Graph core**: virtual resources, versions, topological sort, pass culling, single-queue barriers. Gate: property tests + seeded hazards.
3. **Recording and submission**: parallel record on kernel jobs; submit; present. Gate: triangle + compute goldens.
4. **Extraction and render world**, `RenderCamera`, views. Gate: ECS-driven scene golden.
5. **`Forward2D` feature** (sprites, tilemaps) for P1. Gate: P1 game goldens.
6. **GPU scene v1** (full layout) + `Forward3D` for P2. Gate: P2 goldens, extraction perf.
7. **Captures, debug views, graph dump, agent surface.** Gate: agent contract tests.
8. **Transient aliasing** (interval colouring). Gate: aliasing property test; memory saving ≥ 25%.
9. **Async compute scheduler** (native RHI). Gate: GPU time on benchmark ≥ 8% lower with async on vs off, no validation errors.
10. **Visibility-buffer pipeline skeleton + material classify/binning**, co-developed with geometry and materials agents against a shared test scene.
11. **Compact static instances + origin rebasing.** Gate: precision tests.
12. **Virtual texturing** (separate agent team: feedback, page table, atlas, streaming). Gate: drive test.
13. **Topology cache and compile perf.** Gate: compile budgets.

### Context to give agents

- This doc, RHI API sketch and invariants, ECS `Extract` section, `AGENT.md`, the seeded-hazard
  suite list and benchmark baselines. For VT tasks: io-streaming `IoRequest`/`Deadline` API.

### Invariants to put in every prompt

1. Features never call RHI recording functions outside a pass executor.
2. Every GPU resource access is declared in `PassBuilder`; undeclared access is a bug.
3. Render code never mutates the main ECS world; it reads only in `Extract`.
4. No main-thread waits on the GPU; readbacks are N−2 frame latency.
5. Rendering never blocks on streaming; missing data falls back.
6. GPU structs come from `GpuPod` types with generated shader headers; no hand-written duplicates.
7. World positions reach the GPU only as render-origin-relative `f32`.
8. Hot-path recording and extraction allocate only from frame arenas.

### Known traps for agents

- Adding `side_effect()` to silence pass-culling instead of declaring outputs correctly.
- Turning off aliasing or validation in a feature to make a golden pass.
- Reading back GPU data synchronously "just for this debug view".
- Storing `f64` world positions in GPU buffers or converting at the wrong origin after a rebase.
- Making golden images pass by loosening FLIP thresholds (thresholds are human-gated).
- Per-frame `HashMap` rebuilds in prepare (gate: zero heap allocations in `bench_frame_steady_state`).

### Human review required

- Graph compiler barrier/aliasing logic, async compute heuristics, GPU-scene layouts (shader ABI),
  precision/rebasing code, golden threshold changes, and any budget relaxation.

## Agent surface

Registered under the `render.` namespace with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md).
Reads need `world.read`, `render.capture_frame` needs `capture`, and `render.set_feature` and
`render.set_debug_view` need `world.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `render.capture_frame` | `{view?: "main"\|view_id, camera?: {pos, rot, fov}, format: "png"\|"exr", deterministic: bool}` | `{path, sidecar}` | Writes image |
| `render.graph_dump` | `{frame?: "next"}` | Render graph dump JSON | None |
| `render.pass_timings` | `{frames}` | `[{pass, feature, queue, gpu_ms_mean, gpu_ms_p99}]` | None |
| `render.feature_list` | — | `[{name, enabled, settings_schema, cost_estimate}]` | None |
| `render.set_feature` | `{name, enabled?, settings?: json}` | `{ok}` | Changes settings (validated by schema) |
| `render.set_debug_view` | `{view: name}` | `{ok}` | Switches debug visualisation |
| `render.views` | — | `[View]` | None |
| `render.gpu_scene_entry` | `{entity}` | `{instance, transform, ids, columns}` | None |
| `render.gpu_scene_stats` | — | `{instances, dynamic, static, bytes}` | None |
| `render.vt_stats` | — | `{atlases, resident_pages, requests_pending, fallback_rate}` | None |
| `render.budget_report` | — | `{cpu_ms, gpu_ms_by_feature, transient_bytes, violations}` | None |

As built (REND-08): the tools are named `render_*` and run on a headless session's shared test scene. `render_capture_frame` returns the PNG as an image with its sidecar and writes no file; `render_pass_timings` returns `{pass, gpu_ms_mean, gpu_ms_p99, frames}` per pass, without feature or queue; `render_debug_views` lists the debug views and which this adapter supports, with a view's legend where it has one (REND-45). `render_graph_dump` also returns the frame report's counter rows, `{name, value}` (REND-45: the `vt.*` rows, once the tools render a world with a virtual texture feature). The other rows are not built.

Invariants exposed (`render.invariants`): the eight invariants from "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P3 | Render graph (single queue, transient reuse by lifetime), extraction, views, GPU scene full layout, `Forward2D`/`Forward3D`, visibility-buffer pipeline with material binning, captures, debug views, agent surface | P4 open world needs > 1M instances, async compute, terrain VT; transient memory over budget at 4K |
| v2 | P4–P6 | Aliasing heaps (RHI v2), async compute, compact static instances, origin rebasing, virtual texturing, topology cache | Flagship scene exceeds CPU budget at 120 fps; work graphs available on target hardware |
| v3 | P7 | GPU-generated passes (work graphs), sampler-feedback VT, per-view adaptive refresh, ML-assisted budget scheduler (predicts per-feature cost from scene stats), cloud-streaming-aware frame pacing | — (10-year target) |

10-year notes: expect most per-frame decisions (culling, LOD, binning, even pass selection) to move
to the GPU. The CPU graph becomes a template that is compiled once per topology; agents author
features against a stable insertion-point contract and the budget scheduler.

## Risks and open questions

- **Graph compile cost grows with feature count.** Mitigation: topology cache; budget gate on cold
  and cached compile; feature passes merged where they share targets.
- **Async compute can slow frames** on some GPUs (contention). Mitigation: per-adapter profile,
  A/B timing in CI, conservative default heuristics.
- **Visibility buffer + many materials** leads to many resolve dispatches. Mitigation: material
  binning, permutation limits in [materials-shaders](materials-shaders.md), uber-material fallback.
- **GPU scene memory at 16M instances.** Mitigation: compact static layout; cell-based residency
  driven by world partition.
- **The packed scene binding on the web (REND-48).** The records, full instances, cells and both
  palettes share one storage binding, so together they must fit `max_storage_buffer_binding_size`,
  128 MiB by WebGPU's default: about 4.19M compact instances with nothing else, or about 760k full
  ones, against `r.max_instances`' 16M. A spawn past it fails with `RenderError::SceneTooLarge`
  and the scene draws on. Mitigation: the device requests the adapter's higher limits
  (`device_limits`); a second data binding would break the 3-buffer budget, so there is none.
- **VT feedback latency during fast travel** causes blurry frames. Mitigation: prefetch API used by
  world partition and gameplay (`prefetch` on teleport), camera prediction.
- **Feature crates bypassing the graph** (direct RHI use). Mitigation: lint in `xtask check-deps`.
- **Open question**: should split-screen share one visibility buffer (tiled) or render views
  independently? Lean: independent views, shared GPU scene; measure in P3.
- **Open question**: who owns the render-world ECS: a second `World` (current lean, matching
  `WorldKind::Preview`-style separation) or plain renderer structs? Decide in P2 with a benchmark.
- **Open question: WebGPU compatibility mode** (raised by the RHI-35 ruling, for a person).
  Compatibility mode, aimed at older Android and GLES-class devices, restricts storage buffers in
  the vertex and fragment stages beyond WebGPU's core defaults. Whether P4w or a later milestone
  targets it is a product call. Until it is decided, REND-48 avoids vertex-stage storage reads that
  would be hard to remove later; packing and compute-prepared per-instance streams point the right
  way.
- **Open question: canvas resolution** (REND-18). Rotation at window resolution breaks the pixel look.
  - **Resolution (delegated review, 2026-10-30):** the canvas draws into a transient target of its own size, in the output's format, and a nearest scale pass places it; overlays are premultiplied and composite with `BlendMode::Premultiplied`. The built-in debug font is `font8x8` (MIT), reached only from `euc_renderer` (deny.toml wrapper ban). See `reviews/2d-engine-recommendations-decision.md`. Ollie marks this Decided.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| RENDER-D1 | Declarative render graph rebuilt per frame with topology cache | Automatic barriers/aliasing, easy features, cheap steady state | Hand-ordered passes (fragile); static graph (inflexible) |
| RENDER-D2 | Extraction into a separate render world during `Extract` only | Enables simulation/render pipelining; no shared mutable state | Render reads main world directly (blocks next tick) |
| RENDER-D3 | Persistent GPU scene with delta uploads | Static content costs nothing per frame; GPU-driven culling needs it | Per-frame instance rebuild |
| RENDER-D4 | Visibility buffer + thin G-buffer hybrid | Geometry and material cost decoupled; lighting keeps stable inputs | Pure deferred (overdraw cost with micro-triangles); pure forward+ (shading cost) |
| RENDER-D5 | Render-origin-relative `f32` on the GPU, rebased only on world-partition's `OriginShift` | Precision without `f64` GPU math; one owner (`OriginPolicy`) picks the origin for every consumer | `f64` in shaders (slow); per-frame full re-upload; a renderer-owned rebase distance |
| RENDER-D6 | Renderer owns `GeometryId`/`MaterialId` registries | Keeps dependency direction downward | Renderer depending on geometry/materials |
| RENDER-D7 | Insertion points instead of features ordering each other | Features stay independent; agents add features without editing others | Explicit cross-feature `before/after` everywhere |
| RENDER-D8 | VT fallback to resident parent mips, never block | No hitches by construction | Blocking page loads |
