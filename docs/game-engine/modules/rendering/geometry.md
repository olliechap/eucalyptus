# Geometry (`euc_geometry`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | rendering |
| Layer | L3 World and systems |
| Crate(s) | `euc_geometry` (runtime: GPU scene geometry, culling, rasterisation, streaming), `euc_geometry_build` (L0: the cook-time cluster builder over meshoptimizer, GEOM-06, and the impostor baker, GEOM-05), `euc_geometry_format` (L0: the cooked `ClusterMesh` and the rule that picks a level of detail, GEOM-06, and the cooked `Impostor`, GEOM-05, with no cook code) |
| Depends on | [renderer](renderer.md), [rhi](rhi.md), [asset-pipeline](../assets/asset-pipeline.md), [io-streaming](../assets/io-streaming.md), [asset-database](../assets/asset-database.md), core/* ([kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [ecs](../core/ecs.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md)); animation via data, no crate edge (`SkinningPalette` rows reach the GPU scene's joint palettes); peers [destruction](../simulation/destruction.md) (implements its `FractureRenderSink`), [world-partition](../world/world-partition.md) (cells, `HlodSet`) |
| Used by | [character-rendering](character-rendering.md) (depends on it as a peer and never the reverse: it skins through `Skinning` and draws from `geo.skinned`), [lighting-gi](lighting-gi.md) (shadow views, RT BLAS inputs), [terrain-foliage](../world/terrain-foliage.md), [vfx](vfx.md) (mesh particles), [world-partition](../world/world-partition.md) (`euc_world_render` places HLOD proxies' impostors through `Impostors`; geometry never depends on it), world-editor (studio) |
| Phase first needed | P2 (v1 meshlets + GPU culling), v2 virtualised geometry by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `CullingFeature` replaces the renderer's CPU draws. Per view, a compute pass tests every GPU scene instance against the frustum and the previous frame's HZB (tested with the previous view-projection), picks a discrete LOD by projected geometric error against `geo.error_threshold_px`, and writes compacted indirect draws for the static and skinned bins. A second pass builds the view's HZB from the G-buffer depth, before any water is drawn over it. Shadow views cull without occlusion and draw only shadow casters. Skinned meshes draw with a joint palette per instance. `CullStatsReader` reads back per-view counts. The CPU frustum, depth-pyramid and LOD functions remain, with `select_lod` matching the GPU choice. `geo.error_threshold_px` is live. `geo.freeze_culling` keeps each main view's draw lists from the frame it turned on and replays them while the camera moves; shadow views keep culling, and a frozen view culls again when the scene's instance count or capacity changes (`frozen_cull_keeps_counts_when_camera_moves`). `geo.debug_view` is drawn by `GeometryDebugFeature` (from `CullingFeature::debug_feature`) over each main view's output: `lod` tints drawn instances by LOD, and `occlusion` tints drawn instances green and draws occlusion-culled ones red through their occluders, from lists the cull writes to draw bins 8 to 15 (`DEBUG_DRAW_BINS`, after the renderer's eight bins) only while that view is on. The cull bins each instance by skinned, by `INSTANCE_MIRRORED` and by its material's `MATERIAL_TWO_SIDED` (REND-16), and the debug pipelines have clockwise-front variants for the mirrored bins (REND-13) and cull nothing for the two-sided ones. `clusters`, `density`, `overdraw`, `raster` and `residency` draw nothing yet. Both are session settings, which the settings check keeps from being marked live until play sessions exist; the features read them by key through `apply_settings`.

**Done (compute skinning, GEOM-04).** One compute pass (`geo.skin`, at `PreDepth`, once per frame however many features hold the handle) skins every instance registered with the shared `Skinning` handle from the mesh pool's skinned vertices into one buffer (`geo.skinned`, 64 bytes per vertex: position, normal, uv, last frame's position, and the tangent skinned with the normal, REND-05), by linear blending or dual quaternions (`geo.skinning_method`, live; dual quaternions take each joint as rigid with its mean scale). `Skinning::set_instance_method` overrides the method for one instance (CHAR-06 uses it per character mesh); without an override an instance follows the setting. `SkinSource` names a mesh's place in the pool; `Skinning::set_pose` writes the palette to the GPU scene and moves the instance's bounding sphere with the pose (`posed_sphere`), so views cull it where it is now. `Skinning::set_skipped` leaves an instance out of the pass while its owner says no view sees it (CHAR-05), `Skinning::skinned` says whether the last prepared frame skinned it, and `SkinningStats::skipped` counts the ones left out. `SkinningFeature` runs the pass for any skinned instance; character rendering runs it for its characters and draws from the buffer, and has no skinning of its own. The renderer's vertex-skinned bin stays as the reference (`compute_skinning_matches_vertex_skinning` runs its shader functions in compute and matches within 1e-4) and as the path for skinned instances nobody registers. CPU oracles: `skin_point`, `skin_normal`, `skin_tangent`, `skin_point_dq`, `skin_normal_dq`, `skin_tangent_dq`. `bench_crowd_skinning` skins 64 characters of 12,000 vertices in one dispatch and records on hardware with timestamps; on lavapipe it records nothing (about 12 to 17 ms there).

**Built, in review (skinned instances that change mesh, CHAR-36).** `Skinning::set_source` swaps an instance's mesh with no motion, `release` and `add_released` keep one drawn another way without room in `geo.skinned`, and `set_shared_morphs` uploads a mesh's morph deltas once for every instance that uses them (`SkinningStats::morph_sets`).

**Built, in review (vertices given instead of skinned, CHAR-11).** `Skinning::set_deformed(instance, first, vertices)` gives a run of an instance's vertices for the next prepared frame only, in model space. That frame writes them into `geo.skinned` with one upload and splits the instance's job around them, so the pass skins the rest and no shader changed; the frame after skins them all again unless they are given again. A run outside the mesh or a value that is not finite is refused, and `set_source`, `release` and `remove` drop what was given. `Skinning::set_extra_bounds` adds a sphere to the instance's bounds until changed. `SkinningStats::deformed` counts the vertices written. `Skinning::prepared(frame)` says whether the pass has already been prepared for a frame, when vertices given would wait for the next.

**Done (morph targets in the skinning pass, CHAR-04, done).** `Skinning::set_morphs` gives an instance `MorphTargets` (checked by `MorphTargets::check`: a delta per vertex, finite values, at most `MAX_MORPH_TARGETS` = 256) and `set_morph_weights` its weights. The pass adds each target's position and normal deltas times its weight in bind space, then skins the result; `previous` uses last frame's weights through last frame's palette, so motion vectors follow a face that changes expression. Only targets with a weight this frame or last are read (a per-frame list of 16-byte entries; `SkinningStats::morph_targets` counts them), and an instance without morph targets reads none. Deltas live in one storage buffer, six floats a vertex and target, allocated per instance. The posed bounding sphere grows by how far the weighted deltas reach. CPU oracle: `morph_point`.

**Done (meshlet culling into the visibility buffer, GEOM-02, done).** `euc_geometry::meshlet`. A geometry registered with the shared `Meshlets` handle draws its finest LOD by meshlets: runs of at most 128 consecutive triangles of its index range, each with a bounding sphere and a normal cone (`MeshletBounds`). `build_meshlets` makes them greedily in index order (at most 124 triangles and 64 vertices); `order_by_meshlets` rewrites a mesh's indices from given triangle groups, such as the asset pipeline's cooked meshlets (APIPE-07), and computes their bounds. With `CullingFeature::with_meshlets`, each main view runs `geometry.meshlet_cull` at `PreDepth`: one invocation per meshlet of every static instance with meshlets tests the frustum (sphere radius times the largest axis scale), the normal cone (perspective views only, not for two-sided materials or non-uniform scale; the axis follows `affine_normal`, so mirrors flip it) and the previous frame's HZB (the culling pass's shared test), and writes a `VisCluster` record for each survivor into one of three regions of `vis.clusters` (one-sided, mirrored, two-sided) with an indirect draw each (`geometry.vis.draws`, shared with the instance cull since GEOM-13). `geometry.vis_raster` then draws those records at `VisibilityBuffer` into `vis.ids` (`R32Uint`, the REND-06 id layout), depth-tested against the G-buffer's depth. It needs `indirect_first_instance`; without it nothing is culled or drawn by meshlet. `MeshletReader` reads back per-view `MeshletStats` (tested, frustum, cone, occlusion, visible) and records. `meshlet_test` is the CPU twin of the GPU test without the HZB. Meshes without meshlets, and skinned meshes, keep the instance path; under `deferred` meshlet instances still draw there too, into the G-buffer, and under `visbuffer` they write no instance records (GEOM-13). Materials an id raster does not draw (`id_raster_draws`) are not tested. Tests: `meshlet_cull_matches_cpu_twin` (24 instances with uniform, mirrored and stretched scales, two-sided materials and a mesh without meshlets, over 12 seeded views: the GPU keeps exactly the meshlets the twin keeps, away from a millimetre margin, in the right groups), `shared_scene_vis_ids_name_the_drawn_instances` (on the shared test scene, every interior pixel's visibility id names the instance the G-buffer drew there, and none where the G-buffer drew no meshlet instance) and `last_frames_hzb_culls_hidden_meshlets`.

**Done (two-pass occlusion, GEOM-03, done).** With `geo.two_pass_occlusion` (live, on by default), the instance cull puts what last frame's HZB hides on a per-view candidate list instead of dropping it. After the G-buffer pass, at `MaterialClassify`, `geometry.hzb_early` builds the view's HZB from this frame's depth and `geometry.cull_late` tests the candidates against it with this frame's view-projection; the ones it does not hide go into the late draw lists (`LATE_DRAW_ARGS`, `LATE_DRAW_COUNTS`, `LATE_DRAW_VISIBLE`, the renderer's eight bins), which the renderer's `renderer.gbuffer_late` draws over the G-buffer at `MaterialResolve`, before material features. The HZB is built again at `PostGeometry` with them in it, for the next frame: after everything opaque, and before water writes its surface into the depth (GEOM-33). An instance is in at most one of the two lists, since the late pass sees only what the first culled; `CullStats::late` counts the late draws, which move from `occlusion_culled` to `visible`, so `frustum_culled + occlusion_culled + visible == tested` still holds. Shadow views, frozen views (`geo.freeze_culling`) and the setting off keep one pass. The meshlet cull keeps one pass. Test: `disoccluded_instance_drawn_same_frame` (a camera step out from behind a wall draws the hidden cube that frame, as one late draw, and a frame late with the setting off).

**Done (every culled instance into the visibility buffer, GEOM-13, done).** `euc_geometry::visbuffer`. Under the renderer's `visbuffer` pipeline (`visbuffer_active`), `CullingFeature` produces `vis.ids` and `vis.clusters` in every view but shadows, and the renderer's `VisBufferFeature` classifies and resolves them instead of drawing every instance at LOD 0 itself (its raster stays the fallback when no feature declares it creates `vis.ids`). Both instance-cull passes write, for each instance they keep whose material an id raster draws, the records of the LOD they chose (runs of 128 triangles of that LOD's range, as `euc_renderer::vis::clusters_of` cuts them) into one of three regions of `vis.clusters` (one-sided, mirrored, two-sided), counted atomically into the indirect draws `geometry.vis.draws`; the draw lists are still written for shadows, translucency, feature-drawn materials and the debug views. The meshlet cull writes its survivors into the same regions, and instances with meshlets write no instance records (a per-slot bit mask), so every instance's records come from one cull. `geometry.vis_raster` draws the first pass's records at `MaterialClassify`, after the G-buffer passes and before `geometry.hzb_early`, so this frame's HZB has them; `geometry.vis_late_begin` places each group's late records after its first-pass ones, and `geometry.vis_raster_late` draws what `geometry.cull_late` finds over them, before `renderer.vis_classify`. A frozen view keeps its records with its draw lists. Each group's region holds the meshlet work items plus, per instance, the most records any of its LODs makes; that bound and the meshlet work items are worked out again only when `GpuScene::draw_revision` (it moves on spawn, despawn and `set_geometry`), `MeshPool::geometry_revision` (it moves when a geometry is added or removed, since an added one can reuse a removed one's id) or the meshlet table change, and `geometry.vis_clamp` keeps each indirect draw inside its region before each raster, so a bound that is still too small drops records rather than drawing another group's, so the feature's CPU cost per frame does not walk the instances (counters `vis.instance_scans` and `meshlet.item_scans`; `bench_geometry_cpu` measured 0.043 ms at 1,000 instances, 0.075 ms at 10,000 and 0.090 ms at 40,000 in a CI container). `CullStats::clusters` and `late_clusters` count the instance cull's records; `VisReader` reads a view's `VisFrame` (records per group, late counts, capacity) back, and `MeshletFrame::groups` are the same shared records. The cull's `visbuffer` variant binds 17 storage buffers per stage (`VIS_CULL_STORAGE_BUFFERS`: the scene's nine and its own eight) and is built only where the adapter allows that many; the plain cull keeps 14, so adapters with 16 (D3D12 resource binding tiers 1 and 2) still cull, and the renderer's own id raster draws the visibility buffer there, since `VisBufferFeature` stands down only when the ids are in the graph; registered meshlets then draw no ids of their own under `visbuffer` either, so they do not hide the rest (`CullingFeature::without_vis_cull` builds that case on any adapter). Since REND-48 the scene takes three storage buffers, so the `visbuffer` variant binds 13 and the plain cull 10: GEOM-28 brought both within WebGPU's 8 (the `visbuffer` variant keeps 11 as its `Caps`-chosen fast path). Meshlet instances have one cull pass, so under `visbuffer` a disoccluded meshlet instance appears a frame late, where REND-06's unculled raster drew it at once, until two-pass occlusion for meshlets. Tests (`tests/visbuffer.rs`): `culled_visbuffer_matches_culled_deferred_on_the_shared_scene`, `the_records_follow_culling_and_its_lods` (LODs 0 to 2, an instance behind the camera and one behind a wall), `a_disoccluded_instance_is_in_the_visibility_buffer_the_same_frame`, `meshlet_and_plain_instances_are_each_drawn_once`, `per_instance_cpu_work_runs_only_when_the_slots_change`, `a_frozen_view_keeps_its_records`, `a_reused_geometry_id_gets_records_for_its_new_mesh`, `without_the_record_writing_cull_the_renderer_draws_the_visibility_buffer` and `draws_stay_inside_their_regions_when_the_records_overflow` (`CullingFeature::with_record_cap` makes the region too small; `VisFrame::draws` shows the clamped draws); the comparisons with deferred also check motion and the shading-model word.

**Done (the cluster builder, GEOM-06, done).** `euc_geometry_build::build_cluster_mesh` turns a triangle mesh into a `ClusterMesh` (`euc_geometry_format`). Level 0 is the mesh in clusters of at most 128 triangles and 128 vertices. Each higher level groups adjacent clusters (about 8 a group, by the positions they share), locks every position on a boundary between groups, simplifies each group to half its triangles with meshoptimizer (weighing normals and uvs when the mesh has them) and splits the result into clusters again, until one cluster is left or nothing simplifies. A group's error is its simplification's plus the largest of its children's, and its sphere holds its children's, so both grow up the levels. A cluster is drawn when its own error is within the threshold and its parent group's is not (`ClusterMesh::select`, the CPU reference, with a flat threshold or one that grows with distance from a point of view); the rule is local, a group is always replaced whole, and because a group's boundary does not move when it is simplified, any cut is watertight. Adjacency is by position, so a seam in the attributes does not crack. A group that will not simplify keeps its clusters as roots and locks their vertices for good. Material sections are built apart and the vertices they share never move. The build is single-threaded and deterministic. `MCLM` version 1 stores the hierarchy plainly (one vertex buffer, 32-bit indices, a 96-byte record a cluster) with hostile-input checks; `ClusterMesh::coarsest_indices` stands in for the fallback mesh. Not built: the cook step in the asset pipeline and the rendered quality gate (GEOM-14), pages, vertex compression and the page table (GEOM-07), the hierarchy over groups and the GPU traversal (GEOM-08), `ClusterMeshFlags`, the impostor. Nothing draws a `ClusterMesh` yet.

**Done (the impostor baker, GEOM-05, done).** `euc_geometry_format::impostor` holds the cooked impostor: `Impostor` (`MIMP` v1), a grid of `frames` by `frames` views of the object's bounding sphere, each `frame_px` texels, over the whole sphere or its upper half (`ImpostorLayout`), in three atlases with the same levels: albedo with coverage in alpha, the normal in each frame's own basis (x and y; z is rebuilt), and a surface plane of depth, roughness and metallic. `frame_direction`, `frame_basis` and `frames_around` (the three frames around a direction and their weights) are the CPU reference a runtime copies. `euc_geometry_build::impostor` is the baker: a CPU rasteriser (orthographic, depth-buffered, supersampled, with base colour, metallic-roughness and normal textures, masked alpha and two-sided materials) that uses no maths library, so the same input gives the same bytes on every machine; empty texels carry their neighbours' values, and each level is filtered a frame at a time. `ImpostorBake::render_frame` is pure, so a cook step draws frames on any number of workers. The asset pipeline runs it as a cached cook step (`euc_asset_pipeline::impostor_cook`, `euc.geometry.impostor`, keyed on the settings and the content hashes of the mesh and textures), block-compresses the atlases (BC7, BC5, BC7) when asked, and gives the asset the id `impostor_asset_id(mesh)`. `geo.build.imposter_views` and `geo.build.imposter_atlas_px` are live: 12 views in at most 2,048 texels are frames of 160 in an atlas of 1,920. The code spells it "impostor" as world partition does. Details and limits: the build spec, GEOM-05. Since WPART-16 (done) the baker's texture sampler (`Texture` with its box-filtered mips, bilinear `sample`, the sRGB helpers) is public as `euc_geometry_build::sample`, and LGT-20's lightmap chart layout lives in `euc_geometry_build::charts`; both serve world partition's HLOD atlas bake, and the impostor and lightmap bytes are unchanged.

**Done (instancing at volume, GEOM-15, done).** `euc_geometry::instancing`. However many instances the cull keeps, each draw bin gets one instanced indirect draw per geometry and LOD. After each cull pass, in the same graph pass, four compute passes regroup the bin's entries on the GPU (`batch_count`, `batch_scan`, `batch_scatter`, `batch_draws`): each entry counts itself against its `(bin, geometry, LOD)` key, one workgroup a bin turns the counts into each key's run and draw index in key order, each entry writes its `slot | lod << 28` word into its run, and each key writes one draw of `instance_count` entries. The renderer's draw-list contract is unchanged (entry `first_instance + i` of the visible list names the instance), so the G-buffer, shadow, late and debug readers draw the batched lists as they are; the late lists, the debug view's occlusion-culled bins and shadow views are batched too, and a frozen view replays the batched lists. Draws come out sorted by geometry and LOD. `CullStats::draws` counts the draws in the renderer's eight bins; `CullingFeature::without_batching` leaves one draw per instance, for tests. Per-instance cull data (`InstanceCullData`: a LOD bias that scales the error threshold by `2^bias`, and a draw distance range from the bounds' centre) comes from an `InstanceCulling` table given with `CullingFeature::with_instance_culling`; it is written to a per-slot buffer (16 bytes a slot, binding 7 of the cull) only when the scene's slots or the table change (counter `instance_cull.writes`), and only main perspective views test distance (`CullStats::distance_culled`), so a shadow view keeps the casters a main view has dropped. A mesh and an impostor or HLOD hand over at one distance without a gap or an overlap (meshlet geometries under the visibility buffer too: the meshlet cull applies the instance's distance range since GEOM-19 and the cross-fade band since GEOM-26). `InstanceBatch` spawns one geometry at many transforms with one material, flags and cull data, whole or not at all. The plain cull binds 15 storage buffers per stage and the `visbuffer` variant 18 (`VIS_CULL_STORAGE_BUFFERS`). Tests (`tests/instancing.rs`): the forest's draws equal the CPU twin `batch_draws` over the trees the CPU frustum test keeps at the LODs `select_lod` picks; batched and unbatched forests draw the same lit image and instance ids byte for byte; disoccluded instances come out as one late draw; the distance range and LOD bias match `in_range` and `select_lod`; the cull data is written only on change; a batch spawns whole or not at all. `the_forest_batches_headless` culls 40,000 trees on any adapter; `bench_forest` times the cull and its batching over a million trees on hardware. Per-cell instance ranges (GEOM-09) are not built: the cull still runs a thread per instance in the scene.

**Done (cluster cook step, fallback mesh and the rendered quality gate, GEOM-14, done).** `euc_asset_pipeline::cluster_cook` runs the cluster builder as a cook step (`euc.geometry.clusters`, `Determinism::PerHost`) keyed on the build settings, the fallback budget and the mesh's id and content hash; the step reads the cooked mesh and refuses bytes that do not match, so a cache hit reads no mesh. The builder hands each level's groups to a `GroupMap` (`build_cluster_mesh_with`; the step's goes through `CookCtx::par_map`) and applies them in order, so the bytes are the same for any worker count. The fallback mesh (`euc_geometry_build::build_fallback`, `euc_geometry_format::FallbackMesh`, `MFBK` v1, its own sub-asset) starts from the coarsest whole cut and is simplified per section, borders locked, to `geo.build.fallback_triangle_budget` (live). `CookedClusterMesh::report` is the per-mesh cook report row (no build time: a step reads no clock). The quality gate (`tests/cluster_quality.rs`) draws a one-pixel cut of a 153,600-triangle rock against the full mesh: with the rock's smooth normals, as a cooked mesh has them, so the builder's normal-aware error is on: FLIP mean 0.0089 at 2.5 m, 0.0023 at 6 m and 0.0006 at 15 m on lavapipe, each within 0.01 (GEOM-21, done; without normals the cut was 0.0169 at 2.5 m). Throughput: 0.54 M source triangles a second on four cores (`bench_cluster_cook` records on 16 cores or more).

**Done (the GEOM-02, GEOM-13, GEOM-15 and GEOM-05 follow-ups: GEOM-17 to GEOM-20).** The meshlet cull's work items are one 32-byte entry per instance, found by a binary search over each entry's first work item, and it dispatches rows of at most 65,535 workgroups, so any count of meshlet tests fits one dispatch; entries past the device's storage binding leave their instances on the instance path (`meshlet.left_out`). The visibility buffer's record space is bounded by the binding (`vis_record_capacity`); past it the culls keep writing up to the bound and the clamp counts what it cut (`VisFrame::dropped`) instead of the renderer's unculled raster taking over. The meshlet cull applies `InstanceCullData`: the draw distance range in perspective views and, under `visbuffer`, a hand-over by LOD with the instance cull (one shared LOD pick; meshlets draw an instance picked at LOD 0, the instance cull one picked past it), so the LOD bias applies and a meshlet geometry's coarser LODs are drawn at distance. The impostor step reserves `bake_memory_estimate` through the cook's memory gate before baking.

**Review (impostor rendering, GEOM-16).** `euc_geometry::impostor`. `Impostors` (a shared handle) registers cooked impostors, uploading their three planes with every level (RGBA8, or BC7 and BC5 where the adapter has BC), and holds placements (`ImpostorPlacement`: position, rotation, scale; `from_parts` takes world partition's `HlodImpostor` fields) in groups a caller keys, sets and fades (`set_group`, `set_opacity`, a screen-door fade). `ImpostorFeature` draws, per main view, the placements inside the frustum (culled on the CPU) at `VisibilityBuffer`: one instanced draw per impostor of camera-facing quads; per pixel the view ray in the object's space meets each of the three frames around the direction to the camera (`IMPOSTOR_FRAMES_WGSL`, the port of `frames_around`, checked against it on the GPU), steps once to the frame's depth, and the frames are blended by weight and coverage into the standard model's G-buffer (base colour, world normal, roughness, metallic, motion, id 0) with the surface's depth. `geo.imposters` is live. An impostor of a flat-faced slab matches the slab within IoU 0.98 and a mean of 2 to 5 of 255 on lavapipe. Not yet: GPU culling at volume (GEOM-23) and GPU scene instances switching to their impostor past an impostor distance (GEOM-24); the HLOD bridge from `HlodRuntime::shown` is world partition's render feature.

**Done (ETC2 impostor planes and a CPU decode, APIPE-50c).** `PlaneFormat` appends `Etc2Rgba8` and `EacRg11`, which `Impostors` uploads as `Etc2Rgba8Unorm[Srgb]` and `EacRg11Unorm`. A plane whose compression family the device lacks (ETC2 on a desktop browser, BC on a phone one) is decoded to RGBA8 on the CPU on upload (`decode_plane_level`), where a BC impostor on a device without BC used to fail to register. The shader is unchanged: it reads the normal plane's x and y only. The decode runs on the render thread in `prepare` for each newly registered impostor (0.149 s for a 2048 impostor from ETC2, 0.263 s from BC, release, one thread), holds one plane's RGBA8 chain at a time, and leaves the impostor holding what an uncompressed cook would.

**Review (impostor shadows, GEOM-22).** Every shadow view culls the placements against its own frustum and draws their depth into `SHADOW_DEPTH` with a depth-only fragment stage of the same shader (`impostor_surface`: the same three frames, parallax, coverage test and screen-door fade as the G-buffer pass), at the level whose texels are about a shadow texel. A fragment that writes its depth gets no raster bias, so the depth moves away from the light in the shader by 1.5 shadow texels plus a mesh caster's slope term. `geo.imposter_shadows` is live. From a shadow view with 3 cm texels, the slab's impostor shadows what its mesh shadows (IoU 0.97 to 0.99), 5 to 8 cm behind the mesh's surface on average on lavapipe.

**Done (impostor ranges and scopes, TERR-18, done).** A group of placements can have a draw distance range (`ImpostorRange`, `Impostors::set_range`): main perspective views draw a placement only where its bounds' centre is in range (counter `impostor.distance_culled`), orthographic main views draw none of it and shadow views draw it only when the range asks, so a GPU scene instance drawn to a distance (`InstanceCullData::max_distance`) and its impostor drawn from it hand over at one distance with no gap and no overlap (`ImpostorRange::in_range` is `InstanceCullData::in_range`'s complement). `Impostors::scoped` gives a caller sharing the table group keys of its own (world partition's HLOD keys stay in scope 0; terrain's foliage has its own). The placements are still culled on the CPU each view: GEOM-23 moves that to the GPU, and GEOM-24 the switch itself, with a cross-fade.

**Review (impostor placements culled on the GPU, GEOM-23).** Groups of at least `GPU_CULL_MIN_PLACEMENTS` (256) placements live in a GPU pool written only when the group changes (48 bytes a placement: centre from the group's origin, radius, rotation, scale, segment); each frame the CPU writes one 32-byte segment per group and impostor (the group's origin from the scene origin, opacity, range and flags), never anything per placement. Every view, main and shadow, culls the pool in one compute pass (`geometry.impostors.cull`, at `PreDepth`): the CPU path's rules for faded, ranged and shadowless groups, the frustum, the range in main perspective views, and last frame's HZB from the culling feature in main views; a kept placement appends itself to its impostor's region of the view's visible list and adds six vertices to its non-indexed indirect draw, so no first instance is needed. Both paths share one vertex body and both fragment stages, and compute centres the same way, so the GPU path's image and shadow depth are byte for byte the CPU path's (on lavapipe). Smaller groups, and any group past the device's storage binding, stay on the CPU path; `ImpostorFeature::gpu_stats` reads the GPU cull's counts per view. Disoccluded placements are drawn a frame late (no late pass).

**Review (GPU scene instances drawn as their impostor, GEOM-24).** `InstanceCullData::imposter_distance` (its fourth float; 0 never) and `Impostors::set_geometry_impostor` let an instance switch per instance on the GPU: a culling feature given the table (`CullingFeature::with_impostors`) hands an instance at or past its impostor distance whose geometry has an impostor to the impostor path, after the frustum, its draw distance range and (main views) last frame's HZB, instead of drawing its mesh, so it writes no draw entry, visibility-buffer record or meshlet test (`CullStats::impostors`; `draws_mesh` and `draws_impostor` are the CPU twins, never both). Main perspective views measure from their camera; shadow views from the frame's first main perspective view, so a far instance casts its impostor's shadow; orthographic and frozen views, and `geo.imposters` off, keep meshes. The per-slot cull data, written only when the slots, geometries, table or map change, also holds each geometry's impostor and fixes each impostor's run in a per-view hand-over buffer (one non-indexed indirect draw per impostor, then the slots); the impostor feature draws the runs with a third fetch that takes the slot's transform apart into rotation and scale. The plain cull binds 16 storage buffers, the `visbuffer` variant 19. Persistent foliage (TERR-18) now switches this way and has no CPU impostor groups. The cross-fade across a band is GEOM-25 (it needs a per-instance screen-door in the renderer's and materials' mesh paths).

**Review (mesh and impostor cross-fade, GEOM-25).** Over `geo.imposter_fade_m` (live, default 8 m) past an instance's impostor distance, a main perspective view on the G-buffer path draws both its mesh and its impostor. The cull puts the impostor's share, in sixteenths, into both the hand-over word and the mesh's draw entry (`slot | fade << 24 | lod << 28 | DRAW_FADE`, decoded by `SCENE_WGSL`'s `draw_slot`, `draw_lod` and `draw_fade`). The impostor keeps the pixels where `screen_door` is below the share and the mesh keeps the rest, in the renderer's `fs_gbuffer` and the materials' generated stages. Coverage sums to one with no gap (tested on lavapipe), and `InstanceCullData::fade` is the CPU twin. Every material module's hash changed.

**Review (group tint, CHAR-26).** `Impostors::set_tint` multiplies a group's albedo by a linear RGB tint, carried in the CPU path's records (64 bytes, from 48) and the pool's segments (48 bytes, from 32). White, the default, is bit-identical; shadows and placed instances are untouched. Impostor PSOs changed.

**Review (the cross-fade in shadow views and the visibility buffer, GEOM-26).** Shadow views fade over the same band, measured from the frame's first main perspective view, so a caster's share matches its main view's. A fading caster's mesh draws from two bins after the eight (`SHADOW_FADE_BINS`: static, skinned; shadow pipelines neither cull nor read the winding) with `ScenePipelines::shadow_fade`, whose fragment stage leaves the impostor's texels; every other caster keeps the depth-only pipelines and early depth. Under `visbuffer` the instance cull's and the meshlet cull's records carry the share in bits 12 to 15 of word 3 (`VisCluster::fade`) and the id raster drops the impostor's pixels. No storage buffer is added (the `visbuffer` cull stays at 17) and no material module's text changes; the materials' masked shadow stage draws only lighting's CPU caster lists, which never fade.

**Done (a lavapipe crash worked around, GEOM-27).** A shadow view over the foliage block segfaulted lavapipe: llvmpipe ran the instance cull's main-view branch with no lane active and loaded `u_view.camera_pos.w` through lane 0's null descriptor pointer (a lavapipe bug; evidence in GEOM-27). The cull now reads the camera before any lane returns and tests the condition without short-circuit, and `far_trees_cast_their_impostors_shadow` runs in CI.

**Review (the switch in lighting's shadow maps, LGT-19).** Lighting's CPU-culled cascades and spot and point maps follow the instance cull's switch: `Impostors::caster_switch` lays out, only when the scene's slots or geometries, the instance culling table or the geometry map change, which slots switch and from how far (the culling feature tells the table its instance culling and band each frame), and `CasterSwitch::form` is the shadow-view rule (`band_share` is the culls' share on the CPU). The impostor feature publishes `ImpostorCasterKit` each frame it draws impostor shadows: its depth-only pipeline over GPU scene slots and each impostor's group 2, so lighting draws impostor casters with this module's shader. `fs_impostor_shadow`'s bias is in the view's texels at the surface's distance in a perspective view (a spot map or cube face), where it was in texels at one metre.

**Review (casters for CPU-culled shadow maps, WPART-31).** `map_casters`: `MapCasters` and `MapCasterDraws`, the hook through which a feature whose surfaces are not GPU scene instances casts into lighting's maps (geometry is where both lighting and those features meet, so it adds no layer edge). `Impostors::group_casters` is the placement groups' hook: each group drawn at all whose range casts is culled per map on the CPU and drawn with the kit's CPU-fetch depth pipeline (`ImpostorCasterKit::placement_pipeline`) at its opacity. `ImpostorRange::shadows` is now honoured for a group with no distance limit too. `MapCasterDraws::reads` (CHAR-21; provided, empty by default) names the render graph buffers a hook's draws read as vertices, such as `SKINNED` for characters, and the map owner's pass declares those reads.

**Done (within WebGPU's storage budget, GEOM-28).** The instance cull and the meshlet cull each bind the scene's 3 storage buffers and 5 of their own, so both fit WebGPU's default 8 a stage, and `ci/web-storage-allow.ron` is empty. The `InstanceCulling` table is an `Rgba32Uint` texture as wide as the device's 2D texture limit (`CULL_TABLE_WGSL`, read with `textureLoad`), not a storage buffer; a table that outgrows that texture fails the frame with an error saying so. The two-pass cull's occlusion-culled candidates live in a two-pass view's stats buffer after its 16 stats words instead of a buffer of their own. The visibility-buffer variant of the cull binds 11 (`VIS_CULL_STORAGE_BUFFERS`) and stays a `Caps`-chosen fast path: under a page's 8 the cull takes the path without records, which `culled_visbuffer_matches_culled_deferred_on_the_shared_scene` checks against deferred. Unit tests hold both culls' storage declarations to 8. A view's stats buffer is replaced create first: a failed create leaves the view's old buffer live and readable, and only a buffer swapped out is destroyed, once (GEOM-29, done).

**Done (per-view draw lists past the binding are refused by name, TERR-34, done).** The cull binds its per-view draw arguments whole, `DRAW_BINS` × `DRAW_ARGS_STRIDE` a scene slot (and the visible lists, 4 B), so past the device's storage binding the backend refused its bind groups and the frame drew nothing while `render` returned `Ok`. `CullingFeature::prepare` now refuses such a frame before recording (`check_draw_lists`, with the most bins this frame's views bind: 8, 10 for a fading shadow view, 16 for the debug view), naming the list, its bytes, the limit and the limit's bytes. At 128 MiB the main view stopped at 838,860 slots; GEOM-30 bounds the lists so every admitted scene draws, and the silent `Ok` for other passes is REND-54.

**Done (per-view draw lists bounded, GEOM-30, done).** The cull's lists scale with draws, not slots times bins (`DrawListLayout`). The draw arguments hold `bins × stride` draws, `stride` being the batch keys or the capacity, whichever is fewer. The visible list is one list of the scene's capacity, partitioned by bin with a global scan, followed by the cull's scratch: 12 B a slot in all, under the scene's own 32 B records. The cull appends each kept instance to the scratch, and the batcher writes the draws and the one visible list. Readers take the stride from `DRAW_ARGS`'s size (`euc_renderer::draw_stride`). Every capacity the scene admits draws, `forest_dense`'s 2.1M instances on lavapipe and under WebGPU's limits among them. `check_draw_lists` stays as a backstop that only a geometry table past `MAX_BOUNDED_GEOMETRIES` (104,857 at 128 MiB), or unbatched lists (`without_batching`, tests and tools, from 838,861 slots), can reach. The CPU twin `draw_lists` is checked against the GPU's lists (`the_gpu_lists_are_the_cpu_twins`) and by a seeded property test.

**Still to do.** Per-view draw lists past `MAX_BOUNDED_GEOMETRIES` (104,857 live geometry slots at a 128 MiB binding, the debug view) are refused by name: sizing the stride by the geometries with live instances is the fix when a content target nears it (GEOM-30 review). The instance cull's and batcher's 1-D dispatches past 65,535 workgroups on bindings over 128 MiB (GEOM-32). Two-pass occlusion for meshlets, meshlets for skinned meshes and for LODs past the finest, mesh shading and software raster, streamed pages, per-cell instance ranges (GEOM-09), per-cell ranges of the impostor pool and a late pass for disoccluded placements, skipping the skinning of instances no view sees and cluster bounds refit, geometry's raster drawing skinned instances from `geo.skinned`, the `clusters`, `density`, `overdraw`, `raster` and `residency` debug views, and the rest of the `geo.*` surface.

**Gone views (REND-46, done).** Culling's, the meshlets' and the impostors' `forget_view` free a view the renderer has not drawn for `VIEW_KEEP_FRAMES` (8) frames: culling's cull and batcher parameters, statistics, frozen lists and record space, the view's meshlet buffers, and the impostors' GPU cull parameters and statistics. The visibility buffer frees its cluster records and classification parameters. Test: `tests/meshlets.rs`, two views then one, three times, back to the one-view counts; the impostors' path has its own, `a_view_no_longer_drawn_frees_its_impostor_buffers` in `tests/impostor.rs` (REND-51, done).

**Done (no params buffer leak on a failed stats create, GEOM-31, done).** A new view whose stats create fails has the params buffer made for it in that call destroyed, so a device that keeps refusing leaks nothing.

**Done (water does not cull what lies under it, GEOM-33, review).** `geometry.hzb`, the pyramid the next frame's instance, meshlet and impostor culls read, is built at `InsertionPoint::PostGeometry`, between `MaterialResolve` and `Lighting`. The sea and the lakes write their surface into `gbuffer.depth` at `Lighting`, and a pyramid cannot say that something in it can be seen through, so built after them it hid the bed: impostors culled on the GPU, instances past their impostor distance and meshlets at any setting, and every instance with `geo.two_pass_occlusion` off. Nothing is copied, and a frame without water is the same bits. The cost is accepted: what lies under murky water is drawn although little of it shows. Tests: `tests/under_water.rs` of `euc_env_render` holds the counts, the albedo and the ids of a bed under a sea and under a lake to the same scene's without water, with the setting on and off, under `deferred` and `visbuffer`, for an eye that rests, moves and sinks through the surface, and in an orthographic view; a slab on the way down still hides what is under it.

## Purpose and scope

Geometry makes the cost of drawing the world proportional to the pixels on screen rather than to
the triangles and objects in it. It owns **virtualised geometry** (Nanite-class): meshes are cooked
into a hierarchy of triangle clusters with error bounds, streamed in fixed-size pages, selected per
view at the LOD where error is below one pixel, culled on the GPU against the frustum and a
hierarchical depth buffer, and rasterised into the renderer's visibility buffer by either the
hardware rasteriser (large triangles) or a compute software rasteriser (micro-triangles). It also
owns the instancing path for millions of objects, the skinned/deforming mesh path, and imposters
for the farthest LOD.

**In scope**

- Cook-time cluster/meshlet build (`MeshletProcessor` registered with [asset-pipeline](../assets/asset-pipeline.md)): clustering, cluster-group simplification DAG, error metrics, bounds, page packing, compression.
- Runtime geometry registry: `GeometryId` allocation in the renderer's registry, cluster-hierarchy residency, `GeometryPageTable`.
- GPU-driven culling (`CullingPass`): instance → cluster-hierarchy traversal → cluster culling, frustum and two-pass HZB occlusion, per view (main, shadow, probe).
- Rasterisation into the visibility buffer: hardware path (mesh shaders or compute-expanded indirect draws) and software rasteriser for clusters with small triangles.
- Geometry streaming: page requests from GPU feedback, priorities and deadlines, eviction.
- Instancing for millions of static objects (via renderer GPU scene compact instances) and per-instance cull data (`InstanceCullData`).
- Skinned and deforming meshes: GPU skinning, blendshapes (morph targets), per-frame deformed position buffers, dynamic cluster bounds.
- Imposters (octahedral) for far LOD of props, trees, foliage and buildings; this crate is the only imposter baker and runtime, so [terrain-foliage](../world/terrain-foliage.md) foliage types and [world-partition](../world/world-partition.md) far HLOD levels get their imposters here. HLOD mesh rendering for world-partition.
- Masked (alpha-tested) and two-sided geometry handling; world-position-offset (vertex animation) support with bounded displacement.
- BLAS inputs for ray tracing ([lighting-gi](lighting-gi.md) builds and owns its RT scene policy; geometry provides fallback-LOD meshes).

**Out of scope (owned elsewhere)**

- Material evaluation and shading of visibility-buffer pixels: [materials-shaders](materials-shaders.md).
- Render graph, GPU scene storage, views, material binning: [renderer](renderer.md).
- Skin/hair/eye shading, strand rendering, crowd animation textures: [character-rendering](character-rendering.md) (it uses this crate's skinning and cluster paths).
- Pose computation: [animation](../simulation/animation.md). Fracture authoring and simulation: [destruction](../simulation/destruction.md).
- Terrain heightfield LOD and foliage placement rules: [terrain-foliage](../world/terrain-foliage.md) (foliage instances render through this crate).
- Shadow algorithms (VSM page allocation): [lighting-gi](lighting-gi.md) (it asks this crate to cull and rasterise into its pages).

## What to build

1. **Cluster builder (`euc_geometry_build`)**: split meshes into clusters of ≤ 128 triangles / ≤ 128 vertices with good spatial locality (meshoptimizer-class meshlet building + graph partitioning).
2. **Cluster DAG builder**: repeatedly group adjacent clusters (graph partitioning into groups of 8–32), lock group boundaries, simplify each group to half its triangles (quadric error metric with attribute weights), re-split into clusters; record parent/child error so any LOD cut is crack-free.
3. **Error and bounds**: per cluster a bounding sphere, normal cone and monotonic error (`max(self, children)`) in object space; per group a bounding sphere for hierarchy culling.
4. **Hierarchy (BVH over cluster groups)**: 8-wide BVH for traversal on the GPU; nodes carry bounds and max error of the subtree.
5. **Page packing**: pack clusters into fixed 128 KB streaming pages (root page always resident ≤ 16 KB per mesh), in DAG order so coarse LODs share few pages.
6. **Vertex compression**: positions quantised to a per-mesh grid (default 1/16 mm to 1 mm adaptive by mesh size), octahedral normals/tangents (2×16 bits), UVs quantised per cluster; index data as 8-bit local indices; optional strip encoding.
7. **`ClusterMesh` asset**: the cooked form (hierarchy, pages, metadata, fallback low-poly mesh for RT and physics proxies), versioned and registered in [asset-database](../assets/asset-database.md).
8. **Geometry registry**: allocates `GeometryId` in the renderer registry; uploads hierarchy and root pages; tracks resident pages per mesh.
9. **`GeometryPageTable`**: GPU-visible table mapping `(mesh, page)` → physical page slot in a geometry pool buffer (default 1.5 GB); LRU eviction, residency counters.
10. **Streaming feedback**: culling writes requested non-resident pages (with screen-space error priority) into a feedback buffer; CPU reads at N−2, deduplicates, issues `IoRequest`s with `Deadline`s; fallback renders the coarsest resident parent.
11. **Instance culling (`InstanceCullData`)**: per-instance bounds, LOD bias, cull flags, distance range; frustum + HZB test per view in a compute pass over all GPU-scene instances (or over the per-cell visible list).
12. **Persistent-thread hierarchy traversal**: a compute pass that walks BVH nodes with a work queue in shared/global memory, emits clusters whose error projects to < 1 pixel (configurable) and whose parent's does not.
13. **Two-pass occlusion culling (`CullingPass`)**: pass 1 tests against previous-frame HZB reprojected, draws visible clusters, builds new HZB; pass 2 re-tests pass-1 rejects against the new HZB and draws newly visible ones. No CPU involvement.
14. **Rasteriser selection**: per cluster, choose software raster if its projected triangle edge length is below a threshold (default 2 px), hardware otherwise.
15. **Software rasteriser**: compute shader writing 64-bit `(depth << 32 | instance_cluster_triangle_id)` with 64-bit atomics into the visibility buffer; scanline for medium triangles, per-pixel for tiny.
16. **Hardware path**: mesh/task shaders where `DeviceCaps.mesh_shaders`; else compute index-compaction + `draw_indexed_indirect_count`.
17. **Masked and WPO geometry**: separate cluster bins with a material-evaluated alpha test or vertex offset; bounds inflated by declared max WPO displacement.
18. **Skinning path**: compute skinning (linear blend + dual-quaternion option) and blendshapes into per-frame deformed position buffers; simulated cloth fills the same buffers through `Skinning::set_deformed` (finished vertices in model space, in authored vertex order, for one frame); dynamic cluster bounds recomputed per frame; skinned meshes use clusters but a reduced LOD DAG (8 levels max).
19. **Imposters**: the engine's only imposter baker. Cook-time octahedral imposter atlases (12×12 views by default, set per asset; albedo/normal/depth) for props, trees, foliage types and buildings, including the far HLOD levels world-partition asks for; runtime blend from cluster LOD to imposter at a per-asset distance.
20. **Shadow and multi-view culling**: same culling pipeline run for shadow views and VSM pages with per-view HZB and coarse LOD bias.
21. **Fractured mesh swap** (implements [destruction](../simulation/destruction.md)'s `FractureRenderSink` under `client`): on destruction events, swap a building's intact `ClusterMesh` for its pre-fractured chunks without hitches (pages prefetched when damage starts).
22. **Debug views**: cluster colours, LOD level, triangle density, SW vs HW raster, page residency, overdraw, occlusion culling results.
23. **Agent surface**: mesh stats, residency, culling stats per view, cook validation (see Agent surface).
24. **Benchmarks**: 1M-instance forest, dense city block (2M instances, 20B source triangles), GPU skinning of about 64 LOD0/LOD1 characters (the rest of a crowd skins from animation textures), 300 km/h streaming route.

## How it works

### Cook time: building the cluster DAG

```mermaid
flowchart LR
    S[Source mesh<br/>glTF/USD from importer] --> W[Weld, optimise,<br/>vertex cache order]
    W --> C0[Level 0 clusters<br/>≤128 tris, meshlet build]
    C0 --> G[Group adjacent clusters<br/>graph partition, 8-32 per group]
    G --> L[Lock group boundary edges]
    L --> Q[Simplify group to 50%<br/>quadric error + attributes]
    Q --> R[Re-split into clusters<br/>parents of the group]
    R -->|repeat until 1 root cluster| G
    R --> E[Error + bounds<br/>monotonic propagation]
    E --> B[BVH over groups]
    B --> P[Pack pages 128 KB<br/>compress vertices/indices]
    P --> O[ClusterMesh asset + fallback mesh + imposter]
```

This is the cluster-group DAG technique described for Nanite (Karis et al., "Nanite: a deep dive",
SIGGRAPH 2021), building on meshlet work (Wihlidal, "Optimizing the graphics pipeline with compute",
GDC 2016) and quadric error metric simplification (Garland and Heckbert, 1997). Key properties:

- **Crack-free LOD cuts**: groups simplify with locked boundaries, so any cut where each group is
  either "children" or "parents" shares edges exactly. Boundaries differ between levels because
  grouping is redone per level, so locked edges don't accumulate.
- **Monotonic error**: a parent's error is ≥ every child's error. At runtime a cluster is drawn iff
  its own projected error ≤ threshold and its parent group's projected error > threshold. This is
  a local test, so every cluster can decide independently in parallel.
- **Determinism**: the builder is deterministic for a given source hash and builder version
  (stable partitioner seed, ordered iteration), so the derived-data cache can share results.
- **Throughput**: build runs on kernel jobs per group level; target ≤ 1 s per 1M source triangles
  on a 16-core cook node.

### Runtime frame pipeline

```text
per view (main, shadow cascades / VSM pages, probes):
 1. Instance cull (compute)       GPU scene instances -> frustum + prev-HZB test -> visible instances
 2. Hierarchy traverse (compute)  persistent threads walk BVH: node bounds vs frustum/HZB,
                                  node max error vs threshold -> candidate clusters
 3. Cluster cull (compute)        per cluster: frustum, normal cone backface, prev-HZB occlusion,
                                  LOD test (own error <= t < parent error), residency check
                                  -> SW-raster bin | HW-raster bin | occluded list | page requests
 4. Raster pass 1                 HW: mesh shader / indirect draws; SW: compute 64-bit atomics
                                  -> visibility buffer (+ depth)
 5. Build HZB from new depth
 6. Re-test occluded list (pass 2) against new HZB -> raster newly visible clusters
 7. Rebuild HZB for next frame / other features; write streaming feedback
```

- **Why two-pass HZB**: pass 1 uses last frame's visibility as a cheap predictor; pass 2 fixes
  disocclusions within the same frame, so there is no one-frame pop when the camera turns quickly.
  This matters for competitive play: an enemy appearing from behind a wall must render on the
  first frame they become visible.
- **Persistent-thread traversal**: a fixed number of workgroups pull BVH nodes from a global
  MPMC queue in GPU memory; this avoids one dispatch per tree level and keeps the GPU full when
  the tree is unbalanced (a single huge building next to tiny props).
- **Software rasteriser**: triangles below ~2 px edge length are inefficient on hardware
  rasterisers (2×2 quad shading and setup overhead). The SW path loops over the triangle's pixel
  bounding box in a compute thread and writes with `atomicMax` on a 64-bit value with depth in
  the high bits (reverse-Z), so the nearest wins without ordering. Requires 64-bit image/buffer
  atomics (`DeviceCaps.atomics_64`); on hardware without it, clusters fall back to HW raster at
  higher LOD (coarser threshold).
- **Error threshold**: default 1 px at native resolution, scaled by render scale from
  [post-upscaling](post-upscaling.md)'s `DynamicResolution` and per-view quality; shadow views use
  2–4 px.

### Instancing at 50M placed objects

- Static instances live in the renderer's compact GPU-scene layout; this crate reads them.
- Instance culling runs over **per-cell instance ranges**: world partition gives the list of loaded
  cells; a compute pass first culls cells (bounds) then instances inside visible cells, so cost
  scales with visible cells, not total instances.
- Identical meshes share hierarchy and pages; only `InstanceCullData` is per instance (24 B).
- Foliage (grass, trees) uses the same path with aggressive distance LOD bias and imposters at range.

### Streaming geometry pages

```text
GPU cluster cull: wants cluster c in page p of mesh m, not resident
   -> append (m, p, priority = projected_error_ratio * screen_area) to feedback buffer
CPU (frame N-2 readback): dedupe, sort by priority, cap at N requests/frame (default 256)
   -> IoRequest { asset: m.pages[p], priority, deadline: 2-6 frames }
IO completes -> copy queue upload into pool slot -> GeometryPageTable[m][p] = slot (next frame)
Eviction: LRU by last-used frame (written by cull pass), protected: root pages, pages used last 8 frames
```

- While a page is missing the parent cluster (coarser LOD, always reachable from the resident root)
  renders instead, so the screen is never empty, only temporarily coarser.
- Prefetch: [world-partition](../world/world-partition.md) streaming sources with velocity push
  `PrefetchHint`s for upcoming cells; this crate requests their coarse pages early.
- Pool size and request caps are cvars with budgets from `ResidencyManager`.

### Skinned and deforming meshes

```text
animation (Pose, per tick) -> extract skinning matrices -> GPU skinning compute (frame)
   -> deformed position buffer (per instance, per frame, double-buffered for motion vectors)
   -> cluster bounds refit (compute, per cluster sphere from deformed vertices)
   -> same cull + raster pipeline; LOD DAG limited to 8 levels to bound refit cost
```

- Skinning runs once per frame per visible skinned instance at its selected LOD; invisible
  skinned instances skip skinning (bounds from animation's coarse bounds).
- Blendshapes are sparse deltas per cluster (only affected vertices), applied before skinning.
- [character-rendering](character-rendering.md) uses this path for hero characters and selects
  animation-texture/imposter paths for crowds.
- Simulated cloth skips GPU skinning: its owner gives geometry a run of finished vertices in model
  space each frame (`Skinning::set_deformed`). Geometry uploads them into the deformed vertex buffer,
  skins the rest of the instance, and holds the owner's sphere in the instance's bounds.

### Imposters

This crate is the only imposter baker in the engine. Foliage (from
[terrain-foliage](../world/terrain-foliage.md)) and far HLOD levels (from
[world-partition](../world/world-partition.md)) request imposters through the imposter processor
rather than baking their own. Octahedral imposters (Ryan Brucks' technique) cooked at 12×12 view directions into
albedo/normal/depth atlases (default 2,048² per asset, BC7/BC5). At runtime instances beyond the
imposter distance draw one quad per instance (cluster ID marks it as imposter for material
resolve), blending between the 3 nearest view frames with depth-based parallax.

### Memory

| Pool | Default size (console baseline) | Notes |
|---|---|---|
| Geometry page pool | 1.5 GB | 12k × 128 KB pages |
| Hierarchy + root pages | 300 MB | always resident for loaded meshes |
| Deformed position buffers | 200 MB | LOD0/LOD1 GPU skinning only (about 64). Animation-texture crowds do not use this buffer |
| Cull buffers (per view) | 64 MB main, 16 MB per shadow view | candidate lists, bins, indirect args |
| HZB (per view) | ~11 MB at 4K | R32F mip chain |

## Public API sketch

Signatures only. `ClusterMesh`, `MeshletProcessor`, `GeometryPageTable`, `CullingPass` and
`InstanceCullData` are canonical names.

```rust
// ---------- Cook time (euc_geometry_build, feature "tools") ----------
/// Asset-pipeline processor: source mesh -> ClusterMesh. Registered at startup.
pub struct MeshletProcessor { pub settings: ClusterBuildSettings }

impl Processor for MeshletProcessor {
    type Input = SourceMesh;            // from euc_asset_pipeline importers
    type Output = ClusterMesh;
    fn version(&self) -> u32;          // bump invalidates derived-data cache
    fn process(&self, input: &SourceMesh, ctx: &mut ProcessContext) -> Result<ClusterMesh, GeometryBuildError>;
}

#[derive(Clone, Debug, Reflect)]
pub struct ClusterBuildSettings {
    pub max_triangles_per_cluster: u8,   // default 128
    pub max_vertices_per_cluster: u8,    // default 128
    pub group_size: core::ops::RangeInclusive<u8>, // default 8..=32
    pub position_precision_m: f32,       // 0 = auto by bounds
    pub attribute_weights: AttributeWeights,
    pub build_imposter: bool,
    pub fallback_triangle_budget: u32,   // RT/physics proxy, default 2_000
    pub max_lod_levels: Option<u8>,      // Some(8) for skinned meshes
}

// ---------- Cooked asset ----------
/// Cooked virtualised mesh. Immutable after cook; streamed by pages.
#[derive(Reflect)]
pub struct ClusterMesh {
    pub bounds: Aabb,
    pub hierarchy: Vec<BvhNode8>,        // root-page resident
    pub cluster_count: u32,
    pub page_count: u32,
    pub root_page: PageBlob,
    pub pages: Vec<PageRef>,             // offsets into the package; streamed
    pub sections: Vec<MeshSection>,      // material slot ranges
    pub fallback: AssetRef<FallbackMesh>,
    pub imposter: Option<AssetRef<ImposterAtlas>>,
    pub flags: ClusterMeshFlags,         // SKINNED, MASKED, TWO_SIDED, WPO
    pub max_wpo_displacement_m: f32,
}

// ---------- Runtime registry ----------
pub struct GeometryRegistry { /* GeometryId allocation, residency */ }

impl GeometryRegistry {
    pub fn register(&mut self, mesh: AssetRef<ClusterMesh>) -> Result<GeometryId, GeometryError>;
    pub fn unregister(&mut self, id: GeometryId);
    pub fn residency(&self, id: GeometryId) -> MeshResidency;   // resident pages / total, coarsest LOD resident
    pub fn prefetch(&mut self, id: GeometryId, max_error_m: f32, deadline: Deadline);
}

/// GPU-visible mapping (mesh, page) -> pool slot.
pub struct GeometryPageTable { /* GPU buffer + CPU mirror */ }

impl GeometryPageTable {
    pub fn pool_capacity_pages(&self) -> u32;
    pub fn resident_pages(&self) -> u32;
    pub fn stats(&self) -> PageTableStats;          // requests, uploads, evictions per frame
    pub fn bindings(&self) -> PageTableBindings;    // bindless indices for shaders
}

// ---------- Per-instance cull data ----------
/// Lives in a renderer GPU-scene extension column; 24 bytes.
#[derive(Clone, Copy, Debug, GpuPod, Reflect)]
#[repr(C)]
pub struct InstanceCullData {
    pub local_bounds_center: [f32; 3],
    pub local_bounds_radius: f32,
    pub lod_bias: half::f16,
    pub cull_flags: u16,                // CAST_SHADOW, NO_OCCLUSION, IMPOSTER_ALLOWED, ...
    pub max_draw_distance: half::f16,
    pub imposter_distance: half::f16,
}

/// ECS component: entity renders a cluster mesh.
#[derive(Component, Reflect, Clone)]
pub struct MeshRenderer {
    pub mesh: AssetRef<ClusterMesh>,
    /// Material instance assets per section. Plain `AssetId`s because geometry does not depend on
    /// euc_materials; the materials feature resolves them to renderer `MaterialId`s at extraction.
    pub materials: SmallVec<[AssetId; 4]>,
    pub cull: CullSettings,
}

// ---------- Culling ----------
/// The GPU-driven cull + raster pipeline for one view. Created per view by the geometry feature.
pub struct CullingPass { /* per-view buffers, HZB history, stats */ }

impl CullingPass {
    pub fn new(device: &Device, view: ViewId, desc: &CullingPassDesc) -> Result<CullingPass, GeometryError>;
    /// Adds instance cull, traversal, cluster cull, raster (two passes) and HZB build to the graph.
    pub fn build(&mut self, graph: &mut RenderGraph, view: &View, ctx: &FrameContext, out: VisibilityTargets) -> CullOutputs;
    pub fn stats(&self) -> CullStats;   // N-2 latency readback
}

#[derive(Clone, Debug, Reflect)]
pub struct CullingPassDesc {
    pub kind: CullViewKind,             // Main, Shadow, VsmPages, Probe
    pub error_threshold_px: f32,        // 1.0 main, 2-4 shadows
    pub sw_raster_edge_px: f32,         // default 2.0
    pub two_pass_occlusion: bool,
    pub max_clusters: u32,
}

pub struct VisibilityTargets { pub vis_buffer: GraphTexture, pub depth: GraphTexture }
pub struct CullOutputs { pub hzb: GraphTexture, pub visible_clusters: GraphBuffer, pub feedback: GraphBuffer }

#[derive(Clone, Debug, Default, Reflect)]
pub struct CullStats {
    pub instances_tested: u32, pub instances_visible: u32,
    pub clusters_tested: u32, pub clusters_visible: u32,
    pub sw_raster_clusters: u32, pub hw_raster_clusters: u32,
    pub triangles_rasterised: u64, pub pages_requested: u32,
}

/// The render feature registered with the renderer; owns CullingPass per view.
pub struct GeometryFeature { /* ... */ }
impl RenderFeature for GeometryFeature { /* extract MeshRenderer, build passes at VisibilityBuffer */ }

// ---------- Skinning ----------
/// Skinning matrices (from euc_animation Pose) and blendshape weights, extracted per frame.
#[derive(Component, Reflect, Clone)]
pub struct SkinnedMesh {
    pub skeleton_binding: SkinBindingId,
    pub method: SkinningMethod,         // Linear, DualQuat
    pub blendshape_weights: SmallVec<[f32; 16]>,
}

// ---------- Cloth deformation ----------
impl Skinning {
    /// In the next prepared frame, vertices `first..` of `instance` are these, in model space, and
    /// the pass skips them. Character-rendering calls it with a garment's vertices.
    pub fn set_deformed(&self, instance: InstanceId, first: u32, vertices: &[SkinnedVertex])
        -> Result<(), RenderError>;
    /// A model-space sphere `bounds` also holds, until changed.
    pub fn set_extra_bounds(&self, instance: InstanceId, sphere: Option<(Vec3, f32)>);
}

// ---------- Destruction hook ----------
/// Implements euc_destruction's `FractureRenderSink` under `client`. Destruction defines the
/// trait so servers build without the renderer. Pages for the fractured version are prefetched
/// when damage starts; the swap happens at the next frame boundary.
pub struct FractureSwap { /* registry handle, pending swaps */ }
impl FractureRenderSink for FractureSwap { /* activate, hide_chunks, spawn_chunk_instance, set_cage_offsets */ }

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum GeometryError {
    #[error("geometry pool exhausted ({0} pages)")]
    PoolExhausted(u32),
    #[error("mesh {0:?} not registered")]
    UnknownMesh(GeometryId),
    #[error("cooked mesh version {found} unsupported (expected {expected})")]
    Version { found: u32, expected: u32 },
    #[error(transparent)]
    Render(#[from] RenderError),
}

#[derive(thiserror::Error, Debug)]
pub enum GeometryBuildError {
    #[error("degenerate or non-manifold input: {0}")]
    BadInput(String),
    #[error("simplification stalled at level {level} with {clusters} clusters")]
    SimplifyStalled { level: u8, clusters: u32 },
}
```

## Data formats and schemas

- **`ClusterMesh` cooked layout** (`.mpak` entries, little-endian):
  - Header `{magic "MCLM", version u16, flags u16, bounds Aabb, cluster_count u32, page_count u32,
    section_count u16, position_grid_m f32, max_wpo_m f32}`.
  - Hierarchy: `BvhNode8[]` (8 children × `{sphere f32x4, max_error f32, child_or_group u32}`).
  - Root page (≤ 16 KB): coarsest clusters, always resident.
  - Streaming pages (128 KB each): page header `{cluster_count u16, dependency_pages[] u32}`, then
    cluster records `{sphere f32x4, normal_cone u32 (packed), error f32, parent_error f32,
    vertex_offset u32, tri_offset u32, counts u16×2, material_section u8, flags u8}`, then
    compressed vertex streams (positions quantised to grid, octahedral normals/tangents 2×16,
    UV per-cluster quantised 2×16) and 8-bit local index triangles. Pages compress with GDeflate
    in packages for GPU decompression through [io-streaming](../assets/io-streaming.md).
- **Fallback mesh**: classic indexed mesh ≤ `fallback_triangle_budget` triangles for RT BLAS,
  physics proxy generation and low-end hardware.
- **Imposter atlas**: `{views: 12×12, size, channels: albedo BC7, normal+depth BC5/BC4, bounds}`.
- **Cook report (JSON)**: per mesh `{source_tris, levels, clusters, pages, bytes, min_error,
  max_error, build_ms, warnings[]}` stored with the derived-data cache entry; used by validation
  rules (e.g. warn if bytes/source-triangle > 12).
- **Validation rules** registered with [asset-database](../assets/asset-database.md)
  (`ValidationRule`): non-manifold ratio, degenerate triangles, UV seams count, scale sanity
  (object larger than 2 km), WPO displacement declared for WPO materials.

**CVars owned**

| CVar | Default | Meaning |
|---|---|---|
| `geo.error_threshold_px` | `1.0` | LOD selection threshold for main views |
| `geo.shadow_error_threshold_px` | `2.0` | Same for shadow views |
| `geo.sw_raster` | `true` | Enable software rasteriser |
| `geo.sw_raster_edge_px` | `2.0` | HW/SW selection threshold |
| `geo.two_pass_occlusion` | `true` | Second occlusion pass |
| `geo.pool_mb` | `1536` | Geometry page pool size |
| `geo.max_page_requests_per_frame` | `256` | Streaming request cap |
| `geo.imposters` | `true` | Enable imposter LOD |
| `geo.skinning_method` | `linear` | `linear` or `dualquat` default |
| `geo.freeze_culling` | `false` | Debug: freeze cull results to inspect from another camera |

## Integration points

| Module | Geometry consumes | Geometry provides |
|---|---|---|
| [renderer](renderer.md) | `RenderGraph`, `PassBuilder`, `RenderFeature`, `View`, `GpuScene` (compact instances, extension columns), `FrameContext`, `GeometryId` registry, `VisibilityBuffer` insertion point | Visibility buffer and depth, HZB per view, `GeometryFeature` |
| [rhi](rhi.md) | `dispatch_mesh_indirect_count`, `draw_indexed_indirect_count`, 64-bit atomics cap, `AccelStruct` inputs, copy queue | — |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor` trait, `CookTarget`, `DerivedDataCache` | `MeshletProcessor`, the imposter processor (the only one in the engine) |
| [asset-database](../assets/asset-database.md) | `AssetId`, `AssetRef<T>`, `ValidationRule` | Geometry validation rules, cook reports |
| [io-streaming](../assets/io-streaming.md) | `IoRequest`, `IoPriority`, `Deadline`, `PrefetchHint`, `ResidencyManager` | Page requests |
| [world-partition](../world/world-partition.md) | Loaded `CellId` list, `PrefetchHint`s, `HlodSet` meshes | Per-cell instance culling; HLOD meshes render as `ClusterMesh`; imposters for far HLOD levels |
| [materials-shaders](materials-shaders.md) | Masked/WPO material evaluation hooks (shader functions called from cull/raster) | Visibility-buffer ids and cluster records in the renderer's contract (renderer, Data formats). The mesh pool's attribute fetch is the renderer's `VIS_FETCH_WGSL`. |
| [lighting-gi](lighting-gi.md) | VSM page requests as views | Shadow-view culling + raster, fallback meshes for BLAS |
| [character-rendering](character-rendering.md) | A garment's vertices each frame (positions, rebuilt normals and tangents) | Skinning path, `SkinnedMesh`, `Skinning::set_deformed`, deformed buffers, cluster pipeline for hero characters |
| [animation](../simulation/animation.md) | `SkinningPalette` written in extract | — |
| [destruction](../simulation/destruction.md) | `FractureRenderSink` trait, `FractureAsset` chunk ranges, `DamageEvent` (page prefetch) | `FractureRenderSink` implementation under `client` |
| [terrain-foliage](../world/terrain-foliage.md) | Foliage instance batches | Instanced cluster rendering; imposter baking and rendering for foliage types (terrain bakes none itself) |
| [vfx](vfx.md) | — | Mesh-particle rendering through instanced clusters |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `geo.*` commands |

**Interface requests**

- **Peer edge (README §7.1)**: geometry → destruction (this crate implements destruction's
  `FractureRenderSink`); destruction should list geometry in Used by. Owned names here:
  `MeshRenderer` and `SkinnedMesh` components and `GeometryRegistry`.
- **Materials**: needs a `MaterialDomain`-level flag for "requires per-pixel alpha test" and
  "has WPO with max displacement", readable by geometry from a renderer-side material table
  keyed by `MaterialId` (geometry cannot depend on `euc_materials`). Resolved inside this batch:
  the renderer owns `MaterialGpuInfo` (see [renderer](renderer.md) Data formats), filled by materials.
- **Animation**: skinning extract buffer is `SkinningPalette` (contiguous `[Mat3x4]`, current and
  previous tick, camera-relative), owned by animation. LOD0/LOD1 only (about 64) use this GPU path.

## Performance budgets

Console baseline, 1440p internal (4K output), flagship city block benchmark (2M visible instances,
≈ 20B source triangles referenced) unless stated.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Main view geometry GPU total (cull + raster both passes + HZB) | ≤ 2.5 ms | 3.5 ms | GPU timestamps, `bench_city_block` |
| Same, competitive profile (smaller map, 1080p internal) | ≤ 1.2 ms | 1.8 ms | `bench_150_compound` |
| Instance cull, 2M instances | ≤ 0.25 ms | 0.4 ms | timestamps |
| Triangles rasterised per frame | ≈ 1–2 per pixel (≤ 8M at 1440p) | 15M | `CullStats` |
| Shadow views geometry GPU (all cascades/VSM pages) | ≤ 1.5 ms | 2.5 ms | timestamps |
| CPU cost of geometry feature per frame | ≤ 0.15 ms | 0.3 ms | `bench_geometry_cpu` (10,000 instances, `visbuffer`); Tracy `euc.geometry.*` in games |
| Instance cull and batching, 1M-instance forest (3 meshes of 3 LODs) | ≤ 0.2 ms | 0.35 ms | `bench_forest` (GPU timestamps of `geometry.cull` and `geometry.cull_late`) |
| Page request → resident (near-camera) | ≤ 3 frames p95 | 6 frames | `geo.page_latency_frames` |
| Visible coarser-than-target LOD after streaming at 300 km/h | ≤ 0.5% of frames | 2% | drive soak |
| Disocclusion pop (object visible one frame late) | 0 | 0 | two-pass occlusion test scene |
| GPU skinning, LOD0/LOD1 only (about 64); the rest skin from animation textures | ≤ 0.6 ms GPU | 1 ms | `bench_crowd_skinning` |
| Cook throughput | ≥ 1M source tris/s per 16-core node | 0.5M | cook farm metrics |
| Cooked size | ≤ 10 bytes per source triangle | 14 | cook reports |

Engine context: of the 16 ms GPU frame (README §2.3) the geometry stage targets ≤ 4 ms including
shadows at 60 fps and ≤ 2 ms at 120 fps competitive settings.

## Open-source starting points

Verify current versions at implementation time.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `meshopt` (Rust bindings to meshoptimizer, MIT) | latest stable | 1 | Meshlet building, vertex cache/fetch optimisation, simplification (`simplify` with locked borders and attribute weights), vertex quantisation helpers | General-purpose; simplifier attribute handling and border locking need tuning for cluster DAGs; C++ via FFI in the cook only | Use in `euc_geometry_build` (tools feature, never in runtime). Contribute DAG-specific improvements upstream; replace simplifier in-house in v3 only if quality metrics demand it. Why: best-in-class, permissive, cook-time FFI is acceptable |
| `metis` (bindings to METIS, Apache-2.0) | latest stable | 1 | Graph partitioning for cluster grouping | C library; determinism depends on seed and version | Pin version and seed for deterministic builds; evaluate a Rust partitioner (in-house, multilevel KL/FM) in v2 to drop FFI and make builds bit-reproducible across platforms |
| `bevy` meshlet module (MIT/Apache-2.0) | latest stable 0.x | Reference | Working Rust/WGSL implementation of cluster DAG build, two-pass occlusion and SW raster | Tied to Bevy renderer; scale-tested far below our targets | Study shaders and builder structure; do not depend |
| `gltf` (MIT/Apache-2.0) | latest stable | 0 | Source mesh input via asset-pipeline importers | Owned by [asset-pipeline](../assets/asset-pipeline.md) | — |
| `half` (MIT/Apache-2.0) | latest stable | 0 | `f16` fields in GPU structs | None | Keep |
| Nanite papers and talks (Karis 2021), "GPU-driven rendering pipelines" (Haar and Aaltonen, SIGGRAPH 2015), octahedral imposters (Brucks) | — | Reference | Algorithms | — | Study; cite in `AGENT.md` |

No open-source runtime exists for virtualised geometry at 20B-source-triangle scale; the runtime
(culling, raster, streaming) is in-house from P2, and only the cook uses third-party code.

## Everything needed to be fully operational

- **RHI caps**: compute + indirect-count draws (T0); mesh shaders and 64-bit atomics (T1) for the full path.
- **Renderer** v2 pipeline (visibility buffer insertion point, GPU scene compact instances, HZB history).
- **Asset pipeline** processor registration and derived-data cache; cook farm capacity for flagship (≈ 50k unique meshes).
- **Test content**: scanned-rock set (1M–10M tris each), modular city kit, forest kit, skinned
  character set, a deliberately bad-mesh set (non-manifold, degenerate, huge, tiny) for validation tests.
- **Editor UI**: mesh inspector (LOD levels, clusters, pages, error), cluster/LOD debug views in
  viewports, streaming residency panel, cook report browser, "freeze culling" toggle.
- **Docs**: algorithm notes with references; `AGENT.md` with invariants; shader-side API docs for
  materials writers (attribute fetch from visibility buffer).

### Definition of done (v1, P2)

- [ ] Items 1, 3, 6–8, 11, 13 (single-pass + HZB), 16 (indirect fallback), 18, 22, 23 exist: meshlets with discrete LODs and GPU frustum + HZB culling, no DAG/streaming yet.
- [ ] The P2 course renders all meshes through `GeometryFeature` into the visibility buffer.
- [ ] Cluster builder deterministic (same input → same bytes) across two machines.
- [ ] Golden scenes pass; perf hard limits met on the P2 benchmark.

v2 (P4) adds: items 2, 4, 5, 9, 10, 12–15, 17, 19–21, 24; virtualised geometry with streaming;
SW raster; imposters; all hard limits on the city block and drive benchmarks.
v3 (P7) adds: all targets on the flagship soak; work-graph traversal; in-house partitioner.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Quantisation round-trip error, octahedral encode/decode, page packing, BVH build, error monotonicity | 100% listed; coverage ≥ 90% in builder |
| Property | Any valid LOD cut of a built DAG is watertight: for random cuts satisfying the error rule, shared edges match exactly (no T-junctions, no cracks) | 10k meshes × 100 cuts nightly; zero cracks |
| Property | Monotonic error: parent error ≥ child error for every cluster | Zero violations |
| Determinism | Cook the test corpus on two machines/OSes | Byte-identical `ClusterMesh` |
| Quality | Rendered LOD vs full-res reference at 1 px threshold | FLIP mean ≤ 0.01 per test mesh at 3 distances |
| Culling correctness | Compare GPU visible set vs CPU reference (brute-force ray casting at 1/4 res) on 50 camera paths | False negatives (visible but culled) = 0 pixels; false positives ≤ 15% |
| Disocclusion | Fast 180° turn, enemy behind door opening | Visible on first frame (two-pass test) |
| Golden image | 25 scenes (scanned rocks, city, forest, crowd, imposter transitions) | GPU FLIP mean ≤ 0.01, p99 ≤ 0.05 |
| Streaming | 300 km/h drive and 500 km/h flight routes | Within LOD fallback budget; zero hitches; pool never thrashes (evict-and-rerequest same page < 1%/s) |
| Fuzz | `ClusterMesh` loader, page decoder | 1 CPU-hour nightly, zero crashes; malformed pages rejected without GPU hang (validation) |
| Perf | Benchmarks in budgets | Hard limits block merge; > 5% regression blocks merge |
| Soak | 1-hour flagship soak | No pool leak; residency stable; zero GPU validation errors |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton** for runtime and builder crates.
2. **Meshlet builder v1** (meshopt) + quantisation + `ClusterMesh` v1 format. Gate: unit + determinism tests.
3. **Geometry feature v1**: instance frustum cull + HZB cull + indirect draw into visibility buffer. Gate: P2 goldens, culling correctness.
4. **Skinning path v1** (compute skinning, bounds refit). Gate: crowd benchmark (hard limit).
5. **DAG builder** (grouping, locked simplification, error propagation). Gate: crack-free property test, quality FLIP.
6. **Page packing + streaming + `GeometryPageTable`**. Gate: streaming tests.
7. **Persistent-thread traversal + cluster cull + two-pass occlusion.** Gate: disocclusion test, culling correctness, perf.
8. **Software rasteriser** (64-bit atomics). Gate: goldens identical to HW path within FLIP ≤ 0.005; perf win on dense scenes ≥ 30%.
9. **Mesh-shader hardware path**, with indirect fallback. Gate: parity goldens.
10. **Masked/WPO bins**, **imposters**, **shadow-view culling**, **fractured mesh swap**: separate agents in parallel.
11. **Per-cell instance culling** with world partition.

### Context to give agents

- This doc, renderer API (graph, GPU scene, views), RHI caps and indirect APIs, the cited papers'
  algorithm summaries in `AGENT.md`, the test corpus list, and baseline perf numbers.

### Invariants to put in every prompt

1. Any LOD cut chosen by the runtime rule is crack-free; never alter the selection rule without the property test.
2. Error is monotonic up the DAG.
3. A cluster is never culled if any of its pixels would be visible (no false negatives); conservative bounds always.
4. Rendering never waits for geometry pages; a resident ancestor always renders.
5. The builder is deterministic for a given input hash and version; bump `version()` on any output change.
6. GPU struct layouts come from `GpuPod` types; shaders include generated headers.
7. Geometry never references `euc_materials` types; material info comes from `MaterialGpuInfo`.

### Known traps for agents

- Shrinking bounds to "improve" culling stats and creating false negatives (gate: correctness test).
- Non-deterministic `HashMap` iteration in the builder breaking DDC sharing.
- Forgetting to inflate bounds for WPO materials (popping foliage).
- 64-bit atomic emulation with two 32-bit atomics (races); use the fallback LOD path instead.
- Tuning thresholds on the benchmark camera only; gates use randomised camera paths.

### Human review required

- DAG selection rule and error metric changes, culling conservativeness, cooked format changes
  (re-cook cost for the whole project), SW raster atomics code, budget relaxations.

## Agent surface

Registered under `geo.` with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md). `geo.mesh_info` and
`geo.validate` need `asset.read`, the other reads need `world.read`, `geo.cook` needs
`asset.write`, and `geo.set_threshold`, `geo.freeze_culling` and `geo.debug_view` need `world.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `geo.mesh_info` | `{asset}` | Cook report JSON + residency | None |
| `geo.cook` | `{asset, settings?}` | `{ok, report}` | Re-cooks one mesh in the DDC (tools builds) |
| `geo.validate` | `{asset \| folder}` | `[{asset, rule, severity, message}]` | None |
| `geo.cull_stats` | `{view?, frames}` | `CullStats` mean/p99 | None |
| `geo.residency` | — | `{pool_pages, resident, requests_pending, evictions_per_s, top_meshes}` | None |
| `geo.set_threshold` | `{error_px?, sw_edge_px?}` | `{ok}` | Changes cvars |
| `geo.freeze_culling` | `{enabled}` | `{ok}` | Debug |
| `geo.debug_view` | `{mode: "clusters"\|"lod"\|"raster"\|"residency"\|"density"}` | `{ok}` | Debug view |

Invariants exposed (`geo.invariants`): the seven invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P3 | Meshlets, discrete LODs, GPU frustum + HZB culling, indirect draws, compute skinning, cook builder over meshopt | P4 open world: triangle and instance counts exceed budget without LOD DAG and streaming |
| v2 | P4–P5 | Cluster DAG, streaming pages, persistent traversal, two-pass occlusion, SW raster, mesh shaders, imposters, masked/WPO, per-cell culling, fracture swap | Flagship density exceeds GPU budget; work graphs available |
| v3 | P6–P7 | Work-graph traversal, in-house partitioner, displacement-mapped micro-geometry generated at runtime, neural geometry compression (learned vertex codecs) where hardware supports it, skinned DAG with full LOD range | — (10-year target) |

## Risks and open questions

- **Foliage and masked geometry** are worst cases for cluster LOD (simplification destroys silhouettes;
  alpha testing costs). Mitigation: imposters, per-asset LOD bias, dedicated foliage DAG settings; measure in P4.
- **SW raster precision issues** (cracks, depth fighting) on huge worlds. Mitigation: camera-relative
  positions, reverse-Z, conservative rasterisation rules matching HW tie-breaking.
- **Hardware without 64-bit atomics** (some mobile/handheld). Mitigation: HW-only fallback with
  coarser threshold.
- **Cook time** for 50k meshes. Mitigation: DDC sharing; distributed cook; ≥ 1M tris/s target.
- **Skinned DAG cost** (bounds refit). Mitigation: 8 LOD levels max; crowds use character-rendering paths.
- **Open question**: should terrain use cluster geometry too (displaced heightfield clusters)
  instead of clipmaps? Owned by [terrain-foliage](../world/terrain-foliage.md); this crate can support it.
- **Open question**: RT on virtualised geometry: BLAS from fallback meshes leaves self-shadowing
  mismatch. Coordinate with [lighting-gi](lighting-gi.md) (ray-traced shadows with screen-space contact fix).

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| GEO-D1 | Cluster-group DAG with locked-boundary simplification | Crack-free, per-cluster parallel LOD decisions | Discrete mesh LODs (pops, memory); progressive meshes (sequential) |
| GEO-D2 | 128-tri clusters, 128 KB pages | Mesh-shader friendly; IO-efficient on NVMe | Smaller pages (request overhead); larger (waste) |
| GEO-D3 | Two-pass HZB occlusion, GPU only | No disocclusion pops, zero CPU cost | CPU occlusion (latency, cost); single pass (pops) |
| GEO-D4 | Software raster for micro-triangles | 2-4× faster for dense scanned content | HW only (quad overdraw cost) |
| GEO-D5 | Builder in a tools-only sub-crate | Runtime stays free of FFI and cook dependencies | Builder in runtime crate |
| GEO-D6 | `MeshRenderer` refers to materials by `AssetId` | Keeps geometry independent of materials crate | Typed material refs (peer dependency) |
| GEO-D7 | Imposters as the last LOD for props/trees/buildings | Constant cost at range | DAG to single cluster only (still too many instances far away) |
