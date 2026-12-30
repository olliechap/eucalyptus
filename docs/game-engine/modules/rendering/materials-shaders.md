# Materials and shaders (`euc_materials`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Drafted by | Claude Opus 5.5 (high) |
| Last updated | 2026-10-25 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | rendering |
| Layer | L3 World and systems |
| Crate(s) | `euc_materials` (runtime: materials, instances, parameter buffers, resolve passes), `euc_shader_compiler` (shader toolchain, compiler service, permutation and cache management; feature `tools`, also shipped as a standalone cook/compile worker), `shaders/` (workspace shader library) |
| Depends on | [renderer](renderer.md), [rhi](rhi.md), [asset-pipeline](../assets/asset-pipeline.md), [asset-database](../assets/asset-database.md), [io-streaming](../assets/io-streaming.md), core/* ([kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [ecs](../core/ecs.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md), [platform](../core/platform.md)) |
| Used by | [character-rendering](character-rendering.md), [lighting-gi](lighting-gi.md), [environment](environment.md), [post-upscaling](post-upscaling.md), [vfx](vfx.md) (not geometry: GEO-D6), [terrain-foliage](../world/terrain-foliage.md), [ui-runtime](../gameplay/ui-runtime.md), graph-tools (studio) (material graph model), [packaging-deployment](../build-ops/packaging-deployment.md) (PSO prewarm) |
| Phase first needed | P1 (stub: sprite shaders), v1 material graph by P2, PSO precompile by P3, terrain domain by P4, v2 layered BSDF by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `euc_materials` v1. Slang is the long-term front end; v1 emits WGSL directly, and naga validates each module when the RHI creates its pipeline.

- The material graph compiles to WGSL. Its node library covers a PBR surface: texture sample, UV, tiling, constants, parameters, math, lerp, swizzle and combine, normal map unpack, fresnel, static switches and custom WGSL calls. The outputs are base colour, normal, roughness, metallic, emissive, opacity and opacity mask.
- Compile errors name the node and pin. WGSL errors name the include and line through a source map.
- A particle, terrain, volume or foliage stage whose standard fallback fails is refused, and its pinned pipelines are given back to the RHI cache. Natively that happens at the add. On a WebGPU page the add's blocking compile is still `Pending`, so the add accepts the stage, and the frame whose poll fails it refuses it: the same source-mapped error is said once, and nothing draws with the stage (REND-47, the #908 review's G4). Only stages added while a fallback was `Pending` are checked, until they settle (`MaterialCounters::unsettled_stages`), so a native frame does no work there. Test: `a_failed_stage_gives_back_its_pipelines_natively_and_on_a_page`.
- `Material` and `MaterialInstance` load from RON. Instances chain up to four deep and set parameters and static switches.
- Each placed instance has a 256-byte block in one parameter buffer (`mat.param_buffer_mb`) and a group 3 bind group with its textures and samplers.
- A standard metallic-roughness material has opaque, masked and translucent variants. `PbrMaterialData` (glTF factors, textures, alpha mode and double-sided) converts to an instance of it.
- `MaterialFeature` draws opaque and masked instances into the renderer's G-buffer at `MaterialResolve`, for static and skinned meshes.
- The G-buffer carries a material occlusion channel in the albedo target's alpha, which was unused before (MAT-02, done; the G-buffer layout change was approved by delegated person check, Decision Maker, 2026-11-20). No target, size or bandwidth changes: 32 bytes a pixel of colour targets plus depth, as before.

  | Target | Format | Content |
  |---|---|---|
  | albedo | `Rgba8UnormSrgb` | base colour (rgb, sRGB); material occlusion (a, linear, 1 for none) |
  | normal | `Rgba16Float` | octahedral normal (xy), roughness (z), metallic or the shading model's slot (w) |
  | emissive | `Rgba16Float` | emitted radiance (rgb); alpha is the model word `id \| param << 4` (renderer, Data formats) |
  | motion | `Rg16Float` | screen-UV motion |
  | ids | `R32Uint` | instance slot and LOD |
  | depth | `Depth32Float` | reverse-Z depth |

  The surface output `occlusion` writes it. The standard material reads glTF's occlusion map (`occlusion_map`, red channel) by `occlusion_strength`, from UV set 0 or, with `occlusion_uv1`, UV set 1; `PbrMaterialData` carries `occlusion_texture`, `occlusion_strength` and `occlusion_uv_set`. The renderer's default material writes `MaterialParams::occlusion`. Lighting's resolve multiplies it with GTAO for diffuse and specular indirect light, and the renderer's own deferred light multiplies its ambient. `r.debug_view` `occlusion` shows it. Meshes carry a second UV set (`MeshData::uv1`; a mesh without one copies the first), read by the `material.tex_coord1` node. Characters drawn by `euc_char_render` keep one UV set.
- Masked materials cast cut-out shadows. Each masked module has an alpha-tested depth entry (`fs_material_shadow`), drawn by a second pipeline per vertex path with the renderer's shadow bias and both faces. Each G-buffer module is drawn in all four of the renderer's draw bins, both vertex paths upright and mirrored; the mirrored pipelines (labels ending `.mirrored`) take clockwise front faces, and the resolve takes a mirrored instance's front-facing from `instance_mirrored` (REND-13). These variants are not permutations and do not count against the budgets. The runtime hands each ready masked instance's pipelines and group 3 to the GPU scene every frame (`GpuScene::set_masked_shadow_draws`), and lighting's cascade and local shadow maps draw that material's casters with them; every other caster draws solid as before (`masked_surfaces_cast_cut_out_shadows`). The renderer's own `renderer.shadow_depth` pass for `ViewKind::Shadow` views still draws masked surfaces solid.
- Normal maps use the mesh's stored tangent, in glTF's convention: the map's +Y points where V decreases. A mesh without tangents, and every skinned mesh, gets a frame from screen derivatives with the same convention. Back faces of two-sided materials flip the frame.
- Permutations are static switches, the static and skinned vertex paths, masked discard and two-sided cull state. A masked module's shadow pipelines come from the same module, so they add pipelines and manifest entries but not permutations. The cook enforces `mat.max_permutations`, `mat.surface_permutation_budget`, `mat.decal_permutation_budget` and `mat.particle_permutation_budget`; translucent permutations count in the Surface budget. Deferred materials stay under `mat.cost_samples_max` and `mat.cost_alu_max`.
- The PSO cache is keyed by the hash of a pipeline's manifest entry and sits on the RHI pipeline cache.
- The cook writes a versioned PSO manifest (`pso_manifest.ron`, format 1) and `.mpso` shader blobs. `PsoPrewarmer` warms a device from them through `euc_package`'s install-time warm-up, and `PsoPrewarmer::request_entry` asks for a pipeline without waiting, for packaging's background boot walk on later launches (PKG-04). `PsoCook` writes the same payload with no device, from the settings, includes, materials and cull states a runtime would have, so a build machine without a GPU can cook it; a test checks it matches the runtime's manifest entry for entry. `PsoCook::standard` is the engine's standard payload: the standard opaque material in both cull states, since glTF content decides at run time which materials are double-sided. `euc-materials pso-payload --out DIR` writes it for any game's package, and `--material` adds a game's own material RON files (or a folder of them), each in both cull states, with `--include` for the WGSL includes they call. The playtest workflow runs it for every game, adding `content/materials/` when a game has one. Every game's package carries the standard payload, and a game warms it on first launch.
- Hot reload of graphs and WGSL includes, from calls or watched files, swaps pipelines at the frame boundary (`mat.hot_reload`). A failed compile keeps the last good pipeline. Once no module, bound instance, decal or stage uses a superseded pipeline, the runtime gives it back to the RHI cache at the next frame boundary, which frees it when the GPU is done (RHI-25, done). A stage's standard pipelines are kept. `MaterialCounters::pso_live` and `pso_released` count them.
- Materials and instances are removed at run time (MAT-04, done). `MaterialRuntime::remove_instance` frees the instance's parameter block, its group 3 bind group and its renderer material entry, which the next instance reuses; it refuses an instance that a placed instance in the scene still draws with, or that another instance chains from (`MaterialError::InUse`). Draws recorded this frame that use the bind group are dropped first, so nothing in flight points at a freed group. `remove_material` refuses a material that an instance still uses. An entity overrides a tint and an emitted colour without an instance of its own: `GpuScene::set_overrides` with `InstanceOverrides` (32 bytes a slot, binding 8 of the scene group), applied by both the material pass and the renderer's default material.
- While an instance's pipelines compile, the renderer's default material draws it with fallback parameters (`mat.uber_fallback`).
- `r.mat.debug_bins` colours the G-buffer by material module.
- GPU timestamps time the material pass where the adapter writes them inside encoders.
- `MaterialLibrary` holds materials, instances and includes without a device: it resolves instance chains (with the same `resolve_chain` the runtime uses), checks parameters, compiles a graph per permutation and reports permutation and pipeline counts as the PSO cook makes them. The engine MCP server's `mat_*` tools read it from the standard materials and a project's `content/materials/`: `mat_list`, `mat_get`, `mat_compile` (errors by node and pin, or include and line, with cost) and `mat_permutation_report` need `asset.read`; `mat_set_parameter` and `mat_create_instance` write instance files and need `asset.write` (MAT-05, done). The `mat.pipelines`, `mat.prewarm` and `mat.uber_frames` commands, which need a running session, are not built.

**Done (agent surface in this crate, MAT-14).** The `mat_*` tools (`mat_list`, `mat_get`, `mat_set_parameter`, `mat_create_instance`, `mat_compile`, `mat_permutation_report`) live in `MaterialSurface` behind the `tools` feature, over `euc_agent_surface` without `host`, and read the project's `mat.*` settings through reflection's settings files reader (REFL-09). `euc_engine_mcp` only registers it. Names, schemas and versions are unchanged, and a build without `tools` links none of it.

**Done (visibility-buffer resolve, MAT-03, done).** Each Surface material compiles a second variant from the same graph walk (`ShaderVariant::Resolve`): one `compile()`, the same `evaluate_material` text, and only the template, the sample emission and the entries differ. The resolve variant samples with `textureSampleGrad` and derives each sampled uv's screen gradients by the chain rule from the barycentric gradients, so it uses no `dpdx`, `dpdy` or `fwidth`. A sample whose uv comes from another sample (a dependent read) or from custom WGSL samples at zero gradient and gets a warning naming the sample, its `uv` pin and the blocking node. The resolve is a fragment entry (`fs_material_resolve`) drawn over the 8 × 8 tile quads of the material's bin with `draw_indirect`, reading the renderer's visibility-buffer contract (`euc_renderer::vis`, `VIS_FETCH_WGSL` and `VIS_RESOLVE_WGSL`); it writes the same G-buffer through the same encoder as the raster. `MaterialRuntime::set_resolve` turns it on (off by default): each Surface module then keeps a resolve pipeline, and an instance whose resolve pipeline is ready gets `MATERIAL_FLAG_RESOLVED`; `MATERIAL_FLAG_TWO_SIDED` mirrors two-sidedness for id rasters. `MaterialFeature` resolves those instances when the visibility resources are in the graph and raster-draws the rest in the same pass. Masked materials, and materials whose resolve is still compiling or failed, stay on the raster path. With resolve on, the PSO manifest and `PsoCook::set_resolve` add one resolve record per Surface permutation; off, both are unchanged. The id raster, the GPU classification and the `visbuffer` pipeline are the renderer's (REND-06): the tests use a test-only id raster over the shared test scene (`euc_renderer::test_scene`). Tests: `resolve_matches_the_raster_gbuffer`, `resolve_derivatives_track_hardware_derivatives`, `resolve_leaves_masked_and_pending_materials_on_the_raster_path`, `resolve_pipelines_enter_the_manifest_only_when_on`, `debug_bins_colour_resolved_pixels_as_raster_does`, `every_node_kind_compiles_in_the_resolve_variant`, and the compiler's `resolve_*` tests.

**Done (decal and particle domains, MAT-07, done).** Decal and Particle materials are drawn, both Raster-only (`ShaderVariant::Resolve` refuses them). The compiler's shared text is split: `MATERIAL_COMMON_WGSL` holds the surface context and helpers every domain uses, and `MATERIAL_GBUFFER_WGSL` the G-buffer write, which the decal and particle templates do not include.
- **Decal domain.** Box decals (`DecalDesc`: material, position, rotation, size, angle fade, sort) live in a `Decals` table the runtime hands out (`MaterialRuntime::decals`), with generational ids. Each frame the runtime uploads their records, rebased to the scene origin, and builds runs ordered by sort, then material, then age. `MaterialFeature` draws them at `MaterialResolve` after `materials.gbuffer`, so decals apply after the resolve and land on resolved, raster and masked pixels alike; they read `gbuffer.depth`, `gbuffer.normal` and `gbuffer.ids`, never `vis.*`. A material's `DecalChannels` (base colour, normal, roughness and metallic, emissive) are the write masks; occlusion, motion and ids are never written. Decals that write the normal or roughness and metallic draw into an accumulation target that `materials.decal_copy` and `materials.decal_merge` resolve into `gbuffer.normal`. Receivers opt out per instance (`FLAG_NO_DECALS`) or per material (`DecalReceiver`, stored as `MATERIAL_FLAG_NO_DECALS` and `MATERIAL_FLAG_NO_DECAL_NORMALS`). A decal whose material is still compiling is skipped and counted (`decals_pending`), as is one whose material failed (`decals_invalid`). A material a decal uses is not removed (`MaterialError::InUse`).
- **Particle domain.** A caller registers a vertex stage (`ParticleVertexStage`: WGSL at group 1, an entry, a layout and a topology) with `add_particle_stage`; each Particle module gets one pipeline per stage, and a stage error names `particle_stage.<name>` and its line. The caller draws in its own pass: `particle_draw(material, stage)` gives the pipeline and group 3, or, while the material compiles, a fallback from `standard.particle` with the material's options (`mat.uber_fallback`). Lighting (`Unlit` or `Lit` with the stage's per-vertex lighting (a stage's `lit_entry`, lit from the renderer's forward lighting)) and blend (`Alpha`, `Additive`, `Premultiplied`) are material options in the parameter block's header, not permutations. Soft particles fade against `gbuffer.depth`. `FORWARD_WGSL` is the forward template REND-07 will share. REND-07's translucent modules do not include it: binding 1 stays reserved for the scene depth.
- Two nodes: `material.vertex_color` (white outside particles) and `material.particle_data` (age, random and frame blend; particles only). Two budgets: `mat.decal_permutation_budget` and `mat.particle_permutation_budget`, where particle permutations count once per stage. `standard.decal` and `standard.particle` join the standard materials. CPU twins (`decal::twin`, `particle::twin`) are the goldens' references.
- **Limits.** No decal culling and no mip selection from depth gradients; decals skip while their material compiles instead of drawing with a fallback, a deviation from MAT-D3; per-pixel particle lighting is VFX-17's; instances cannot override decal or particle options; the `mat_*` tools' output has no new fields.
- **Differences from the sketches.** The VFX sketch's `Decal::channels` is material-level here, and decals use no DBuffer.
- Tests: `tests/decals.rs` (`decal_golden_matches_the_cpu_twin`, `decal_writes_only_selected_channels`, `decals_skip_surfaces_that_opt_out`, `decals_follow_sort_then_material_then_age`, `pending_and_invalid_decals_are_counted_not_drawn`, `a_material_in_use_by_a_decal_is_not_removed`, `decals_survive_an_origin_rebase`), `tests/particles.rs` (`particle_golden_matches_the_cpu_twin`, `particle_fallback_draws_while_compiling`, `particle_stages_are_checked`, `particle_options_add_no_permutations`), `decals_apply_after_the_resolve`, `the_cook_matches_the_runtime_with_decals_and_particles`, and unit tests in each module.

**Done (virtual textures, REND-39).** A graph declares a virtual texture parameter (`ParamType::VirtualTexture`; its value `ParameterValue::VirtualTexture(name)` names a texture added to a `euc_renderer_vt::VirtualTextureFeature`) and samples it with `material.virtual_texture_sample` (inputs `texture`, a virtual texture parameter, and `uv`, UV0 by default; outputs `rgba`, `rgb`, `r`, `g`, `b`, `a`), in the surface, masked and translucent domains only; elsewhere both are compile errors. `MaterialRuntime::set_virtual_textures` takes the feature's `VtBindingTable`. Group 3 of a module with virtual textures adds, after its samplers: the atlas sampler, the feedback buffer (`read_write` storage, fragment only), then per parameter its `VtParams`, indirection texture and atlas; a module without one has the layout and text it had, so its hash and pipelines are unchanged (`standard_modules_hash_as_before_virtual_textures` holds every standard module's hash in both variants). `mat_vt_sample_k` computes the level from the uv's gradients (implicit in the raster variant, the chain rule's in the resolve), writes the page it wants into the feedback buffer from the pixel its fragment entry names (`mat_vt_px`; shadow entries name none), one parameter a frame in turn when there are several, and samples trilinearly across pages (`vt_sample_lod`). A sample costs two texture samples against `mat.cost_samples_max`. An instance naming a texture the table does not hold samples a mid-grey placeholder and is rebound when the table's revision changes. `MaterialFeature` declares a write of `vt.feedback` at `MaterialResolve`, so the virtual texture feature builds first and reads the buffer after it. Tests: `tests/vt.rs` on lavapipe (`the_resolve_asks_for_the_pages_the_feedback_pass_does`, `a_streamed_ground_converges_to_what_it_asks_for`, `a_material_naming_a_missing_texture_samples_the_placeholder_until_it_is_added`, and `measure_vt_resolve_feedback_cost`, ignored).

**Review (anisotropic virtual texture samples, REND-41).** `material.virtual_texture_sample` samples through the pixel's footprint: `mat_vt_sample_{k}` takes `vt_footprint` once from its derivatives (the raster's or the resolve's chain rule), writes feedback and, in the `vt_residency` variant, the class at the footprint's level, and returns `vt_sample_footprint`, which averages up to `r.vt.anisotropy` trilinear taps along the major axis (the renderer spec, REND-41). Every module that samples a virtual texture changed hash (`VT_HASHES_REND_41`), so those modules' cooked pipelines are cooked again; the standard materials and every graph without a virtual texture compile to the same text and hashes as before. The placeholder a missing texture binds takes one tap.

**Review (the `vt_residency` debug variant, REND-45).** `CompileOptions::vt_residency` compiles a module with virtual texture parameters with each `mat_vt_sample_k` also classifying its sample (`vt_residency_class`: how many mips coarser than asked the page table makes it read, or the fallback) and writing the worst class of the pixel so far, plus one, into the pixel's residency word of the feedback buffer (`vt_residency_slot`); a module without virtual textures compiles to the same text either way. `MaterialRuntime::set_vt_residency` (the material feature sets it from `PrepareContext::debug_view` each frame) compiles that variant for Surface and Masked modules that sample a virtual texture, only while the renderer's `vt_residency` view is on, with G-buffer pipelines per cull state and a resolve pipeline when resolve is on, and an instance draws them in place of its module's own once they are ready; off, the next frame draws the module's own again. The variants share the module's bind group layout and go when their module does (`sweep_pipelines` keeps them). Translucent materials keep their own pipelines in the view. No standard or virtual texture module's text, hash or pipeline changed (`the_residency_variant_changes_only_virtual_texture_modules`, against the hashes on `main`). Tests: `tests/vt.rs` (`the_residency_view_matches_its_cpu_twin`, `with_nothing_resident_the_residency_view_shows_the_fallback`, `the_vt_counters_are_frame_report_rows`).

**Done (the card-capture variant, LGT-43).** `ShaderVariant::CardCapture` compiles a Surface or Masked graph (other domains are an error, `DomainNotBuilt` from `MaterialGraph::compile`) to a module of its own for lighting's surface cards: the view prelude made private, `euc_renderer::card_capture::CARD_CAPTURE_WGSL`'s uniform at group 0, `MATERIAL_CARD_WGSL`, the same `evaluate_material`, and the entries `vs_material_card` (the static vertex layout through the card's orthographic `mesh_to_clip`) and `fs_material_card` (the surface in mesh space, implicit derivatives, a Masked graph's cut-out discarded; writes the base colour times the vertex colour, the shading normal and depth in the card's box, the emissive, and roughness, metallic, occlusion and facing to `CARD_CAPTURE_FORMATS`; virtual textures write no feedback). `card_capture_pipeline` (`materials.<m>.card`: no culling, depth `Less`, groups 0 the card, 1 and 2 empty, 3 the material). The runtime compiles it only for the materials lighting names (`GpuScene::card_capture_requests`), keeps it on the module (swept with it; a failure kept), and publishes a `CardCaptureDraw` for each requested instance whose pipeline is ready, with a revision that moves whenever its block or group is written (`card_capture_status`, `card_capture_wgsl`, `frame_card_captures`). `PsoCook::set_card_capture` adds one `.card` record a Surface and Masked permutation; off, the manifest is unchanged, and the runtime's manifest lists them once any module compiled one. **No existing module's text or hash changes** (`STANDARD_OPAQUE_HASH` and the standard modules' pinned hashes hold); the new modules' PSOs must be cooked for projects that use SDF GI's material capture. Tests: `card_capture_compiles_for_surface_and_masked_only`, `the_card_variant_leaves_every_raster_and_resolve_module_unchanged`, `card_capture_records_enter_the_manifest_only_when_on`, and `tests/card_capture.rs` on lavapipe.

**Review (particle depth state, VFX-26).** Particle pipelines declare a depth state (`PARTICLE_DEPTH`: `Depth32Float`, no write, compare `Always`), so they draw inside the renderer's translucency queue pass, which holds `gbuffer.depth` as its read-only depth attachment; a caller's own pass must hold the scene depth the same way. Sprites still test and fade against the depth they sample, so no image changes. The particle PSO records change (no WGSL module hash does), so a game's cooked particle PSOs are cooked again once.

**Done (volume-lit particles, VFX-27, done).** `ParticleLighting` gains `Volume` and `VolumeIsotropic` beside `Unlit` and `Lit`; every lit variant sets the same header bit, so `fs_material_particle` is unchanged. A stage may declare `volume_entries` (`ParticleVolumeEntries { irradiance, isotropic }`); a volume material on such a stage draws with the entry its variant names and group 2 `materials.forward_volume` (`particle_volume_inputs_layout_desc`: the scene depth, the forward lighting at 2..=9, the fog at 10..=12 and the renderer's lighting volume at 13..=15, `ParticleInputs::ForwardVolume`); on a stage with only a `lit_entry` it is lit per vertex, and on one with neither it draws as `Lit` does there. The Particle domain includes `FORWARD_VOLUME_WGSL` after the fog, so **every particle material module's WGSL and hash changed** and cooked particle PSOs are cooked again once; the unlit and per-vertex lit pipelines keep their group 2 layouts. A stage with volume entries gets two more `standard.particle` fallbacks (`.volume`, `.volume_isotropic`).

**Review (per-pixel lit particles, VFX-17).** `ParticleLighting` gains `LitPerPixel`. `CompileOptions::particle_lighting` carries the material's mode to the compiler: a Particle graph compiled for `LitPerPixel` reads its `normal` output (the other modes still warn on it) and gains `ParticlePixelVarying` (`ParticleVarying`'s fields at the same locations, and a tangent at location 8) and `fs_material_particle_lit`, which lights the pixel before any branch. Every other module's text and hash are as they were. A stage may have a pixel part (`ParticleVertexStage::pixel`, a `ParticlePixelStage { wgsl, entry }`), appended to those modules only and named `particle_stage.<stage>_pixel` in diagnostics; such a material then has a second pipeline there, `materials.<material>.particle.<stage>_pixel`, with group 2 `materials.forward_lit`. Both are built and cooked together, so the material counts twice for that stage against `mat.particle_permutation_budget`. `particle_draw(material, stage, allow_per_pixel)` picks one and `ParticleDraw::per_pixel` says which; on a stage without a pixel part, and while its own pipelines compile, the material is lit per vertex. A stage name may not end in `_pixel`. `MaterialGraph::validate` does not know the mode, so it warns on a connected `normal`.

**Review (fog in front of translucent and particle materials, ENV-19).** Translucent-domain and Particle-domain modules include the renderer's `FORWARD_FOG_WGSL` after `FORWARD_LIGHT_WGSL`, and their colour leaves through `fwd_fog_apply`: `mat_forward` returns it of `translucent_shade`, and `fs_material_particle` of each blend's premultiplied colour (additive sprites, alpha 0, are only dimmed). Both particle group 2 layouts (`materials.forward`, `materials.forward_lit`) gain the fog part at bindings 10..=12, and `particle_inputs_group` and `particle_lit_inputs_group` take its entries (`euc_renderer::ForwardFogReads::entries`); the translucent modules use the renderer's translucent layout, which has it too. The environment publishes the fog (the `env_fog_apply()` of Integration points, now the renderer's `fwd_fog_apply`). **Every Translucent and Particle module's WGSL, and so its hash, changes, and their PSO records change with the layouts: a game's cooked translucent and particle PSOs are cooked again.** No opaque, masked, decal, terrain, foliage, volume, post or UI module changes. Without fog the image is unchanged.

**Done (lit particle stages and flipbook data, VFX-07).** A `ParticleVertexStage` may name a `lit_entry`, a second vertex entry that lights each vertex from the renderer's forward lighting; it must differ from `entry`. `ParticleInputs` names which group 2 a particle pipeline binds: `Depth` (`materials.forward`, the scene depth at binding 1) for Unlit materials and stages without a lit entry, `ForwardLit` (`materials.forward_lit`, `particle_lit_inputs_layout_desc`: the scene depth plus `forward_light_layout_entries` at 2..=9, all visible to both stages) for a Lit material on a stage with one; `ParticleDraw::inputs` says which, and `particle_lit_inputs_group` builds it from `ForwardLightReads::entries`. Particle modules include `FORWARD_LIGHT_WGSL`. Each stage compiles a second, lit `standard.particle` fallback, so lit instances draw while compiling, and the PSO cook matches the runtime record for record. `ParticleVarying` (`PARTICLE_VARYING_WGSL`) gains a flat `frame_size` at location 7 and `ParticleData` a `frame_size` output, and `standard.particle_flipbook` blends two flipbook frames, with motion-vector blending behind its `motion_vectors` switch. Tests: `particle_modules_include_forward_lighting`, `particle_data_frame_size`, `lit_stage_pipelines_pick_entry_and_group_2`, `lit_entry_is_checked`, `lit_fallback_draws_while_compiling`, `standard_flipbook_blends_frames_and_follows_motion` and `the_cook_matches_the_runtime_with_lit_particle_stages`.

**Done (translucent domain, REND-07, done).** Translucent materials are drawn by the renderer's translucency pass. Each Translucent module has forward pipelines (`MaterialPass::Forward`: `FS_FORWARD`, one premultiplied `Rgba16Float` target, read-only reverse-Z depth test, group 2 the renderer's `translucent_layout_desc`, through `SceneLayouts::translucent`) in all four winding bins (the two-sided draw bins reuse them, REND-16), labelled `materials.<m>.forward.<path>[.mirrored]`; a two-sided one also has back-face pipelines (`MaterialPass::ForwardBack`, cull front, `materials.<m>.two_sided.forward_back.*`), which the renderer draws before the front faces. `TranslucentOptions` (lighting `Lit` or `Unlit`, blend `Alpha` or `Additive`, and `preserve_specular`, which keeps reflections and emission at full strength at low opacity) is a material option in the parameter block's header (`u_mat.header.y`), not a permutation, so materials that differ only in options share one module; instances cannot override it. The module adds the renderer's `FORWARD_LIGHT_WGSL` and `TRANSLUCENT_WGSL` and `MATERIAL_FORWARD_WGSL`, whose `mat_forward` builds a `TranslucentSurface` from the material and the instance's tint and emission and shades it with `translucent_shade`. Translucent modules pass the fragment's position and pixel to `translucent_shade`, which takes the renderer's forward lighting v2 (LGT-14: local lights, sun cascades and probes). The runtime sets `MATERIAL_FLAG_TRANSLUCENT` on a translucent instance's renderer material when it is added, so the G-buffer and shadow passes never draw it, and registers a `TranslucentDraw` for each instance whose forward pipelines are ready; until then the renderer's default translucent pipelines draw it from its fallback parameters with the default options, not its own (a deviation from MAT-D3: the GPU scene's material entry has no room for options). `MaterialCounters::drawn` and `fallback` count translucent instances, and `status` reports them `Ready`, `Pending` or `Failed`. Translucent permutations count against `mat.surface_permutation_budget`, in the cook and in `MaterialLibrary::permutation_report`. Tests: `tests/translucent.rs` (`translucent_material_matches_the_cpu_twin`, `two_sided_translucent_draws_back_faces_first`, `translucent_options_shade_like_the_twin`, `translucent_options_add_no_permutations`, `translucent_fallback_draws_while_compiling`, `translucent_instances_leave_the_gbuffer`, `removing_a_translucent_instance_drops_its_draw`), `the_cook_matches_the_runtime_with_translucent_materials` in `tests/pso_cook.rs`, a Translucent graph in the every-node-kind GPU test, and the unit tests `translucent_options_round_trip_in_ron` and `translucent_counts_against_the_surface_budget`.

**Done (prewarm gate, MAT-06, done).** `PrewarmGate` counts frames from `MaterialCounters` after a warm-up: draws by the default material, particle draws with the fallback, decals skipped while compiling, and pipelines compiled. `MaterialCounters::pso_compiles` (the feature's `pso.compiles`) counts pipelines the runtime asked for that the RHI cache had neither compiled nor started. `PrewarmGate::passed` means no fallback draw and no compile. `tests/prewarm_gate.rs` cooks a generated level's payload with no device, warms a fresh device with it and plays a 96-frame headless recording of spawns, decals, particles and a respawn: `no_fallback_frames_after_warmup`, `the_gate_sees_a_level_that_was_not_warmed` and `a_payload_missing_a_material_fails_the_gate`. A game runs the same gate on its own recording and payload.

**Done (terrain domain, MAT-10, done).** A Terrain material shades one layer of the ground at one point, and the terrain render feature draws with it. The domain follows the particle domain's pattern: a caller registers a stage, each Terrain module gets one pipeline for each stage, and a standard material draws while a pipeline compiles.
- **The graph.** `evaluate_material(s, layer)` takes the surface and the layer being shaded. `material.terrain_layer` gives the layer's colour and roughness from the world's layer table, its tiled `uv` and its painted `weight`; `material.terrain_layer_texture` reads one of the layer's three maps (`TerrainMap`: colour, normal, and a surface map of occlusion, roughness, metallic and height). The outputs read are base colour, normal, roughness, metallic, occlusion and `height`, a new output pin (other domains warn when it is connected). Terrain modules hold no implicit derivative: the stage calls the material inside a loop over layers, so every sample is a `textureSampleGrad` with gradients carried through the graph by the chain rule, as in the resolve variant. Terrain has no resolve variant.
- **The template** (`TERRAIN_TEMPLATE_WGSL`; `terrain::twin` is its CPU twin). `mat_terrain_layer` clamps the material's answer. A layer's share of a blend is `weight^(1 + 8 × contrast) × 2^(16 × contrast × (height − 0.5))`: the weight alone without contrast, and TERR-05's weight power at the middle height. `mat_terrain_add` and `mat_terrain_finish` average the layers by share (unpainted ground is grey 0.35 at roughness 0.9). `mat_terrain_normal` turns the blended tangent-space normal to world space in a frame whose tangent is world +X laid on the ground, and `mat_terrain_gbuffer` writes the thin G-buffer: no emission, the standard shading model, id 0.
- **The stage** (`TerrainStage`). The caller's WGSL owns groups 1 (its data) and 2 (what its fragment needs to shade layers) and both entries, and defines `terrain_layer_texel(map, layer, uv, uv_dx, uv_dy)`. `MaterialRuntime::add_terrain_stage` compiles `standard.terrain` for it, blocking, and starts every Terrain module's pipeline (`materials.<m>.terrain.<stage>`: the G-buffer's five targets, reverse-Z depth, back faces culled). `terrain_draw(material, stage)` gives the pipeline and group 3: the instance's own; `standard.terrain` with `fallback: true` while that compiles (`mat.uber_fallback`); or `standard.terrain` when no material is named. The PSO manifest and `PsoCook::add_terrain_stage` hold the same records, with `materials.fallback.terrain.<stage>`. A stage's `targets` (TERR-06) draws into its own colour targets with no depth instead of the G-buffer: terrain's virtual texture compose stages draw one atlas each.
- **One material for every layer.** A terrain is drawn with one Terrain material; layers differ by their table row and maps. A material for each layer waits on bindless textures (MAT-08) and module linking (MAT-09); the graph's contract does not change for it.
- **Budget and counters.** `mat.terrain_permutation_budget` (each terrain material's static-switch combinations times the stages registered; the cook fails over it), `PermutationReport::terrain`, `MaterialCounters::terrain_stages` and `terrain_fallback` (counted by the prewarm gate), and the feature's `terrain.stages` and `terrain.fallback`. Terrain materials are not checked against the Surface cost limits.
- `MaterialOutput` gained `height`, so every material module's text and hash changed with this WP.

Tests: the Terrain cases in `compile.rs`, `terrain.rs`'s unit tests (`the_twin_constants_match_the_template`, `a_share_is_the_weight_until_contrast_brings_in_power_and_height`, `a_blend_is_the_average_by_share_and_height_picks_the_winner`, `the_tangent_frame_lies_east_and_north_on_the_ground`), `terrain_permutations_count_once_a_stage_against_their_budget`, `the_prewarm_gate_counts_a_terrain_fallback`, and on a device `euc_terrain_render`'s `tests/gpu.rs`, which draws real terrain through the domain against the twin.

**Built (post-process domain, MAT-17, done).** A PostProcess material says what one pixel of a view becomes, and post draws it. The domain follows the decal domain's pattern: one pipeline a module and no caller WGSL.
- **The graph.** `evaluate_material(s)` with `s.uv` the pixel's place on the target (0 to 1, top left at 0), `s.world_position` the point the depth puts there (on the sky, `post::twin::SKY_DEPTH_M`, 1,000 km, along the view) and `s.view_dir` the way back to the camera. Three nodes, refused in every other domain: `material.scene_color` (the view's HDR at a uv, linear, before the exposure and the grade), `material.scene_depth` (`linear` metres along the view, `raw` reverse-Z) and `material.screen` (`size` in pixels, `texel`). The outputs read are `emissive` (the new colour) and `opacity`; others warn. `MaterialOutput` is unchanged, so no other module's hash changed.
- **The template.** `POST_TEMPLATE_WGSL`: `vs_material_post` draws one triangle over the target, `fs_material_post` fills the surface, calls the material and writes `mat_post_blend(scene, emissive, opacity, weight)` = `mix(scene, max(emissive, 0), saturate(opacity) × saturate(weight))`, alpha kept; `post::twin::blend` is its CPU twin. Group 1 is the inputs (`post_inputs_layout_desc`: colour, depth, a filtering sampler), group 2 the draw's 16-byte block (`post_frame_layout_desc`, the weight), group 3 the instance. `post_pipeline` gives `materials.<m>.post`: no vertex buffers, no depth, one `Rgba16Float` target with no blend.
- **Drawing.** `MaterialRuntime::post_draw(MaterialId)` gives the pipeline and group 3 of a PostProcess instance once its pipeline is ready. While it compiles, or after it failed, it gives none and counts `post_pending`: the caller draws nothing, the image `standard.post` (the scene passed through) would draw. `post_drawn` counts the draws; the prewarm gate counts a pending one as a fallback. Post (`PostFeature::with_materials`) draws the materials of a view's `PostStack::materials`, in order and at their weights, after the lens effects and before the LUT and the tonemap; post volumes and camera overrides blend them (`PostOverrides::materials`).
- **Budget.** `mat.post_permutation_budget` (default 32), in the cook and in `MaterialLibrary::permutation_report`; `standard.post` is in the standard library. Post materials are not checked against the surface cost limits.
Tests: the PostProcess cases in `compile.rs`, `post.rs`'s unit tests, `post_permutations_count_against_their_budget`, `the_prewarm_gate_counts_a_pending_post_material`, and on a device `euc_post`'s `tests/materials.rs`, which draws post materials over a known image against the twin.

**Built (volume domain, MAT-16, done).** A Volume material says what a participating medium (fog, smoke, cloud) is at one point in space; a caller's compute stage evaluates it. The domain follows the terrain domain's pattern: a caller registers a stage, each Volume module gets one pipeline for each stage, and a standard material dispatches while a pipeline compiles. No caller exists yet: environment's volumetric fog (ENV-05) is its first, and `tests/volume.rs` drives it through a stage of its own.
- **The graph.** The outputs read are `density` (extinction per metre, a new output pin; other domains warn when it is connected), `base_color` (single-scattering albedo) and `emissive` (light given off per metre). `material.world_position` is the point in the view's world space, `material.tex_coord` its x and z, `material.time` the stage's time. Samples take the finest level (`textureSampleLevel`): a compute stage has no screen differences. `MaterialOutput` gained `density`, so every module's hash changed.
- **The template and its twin.** `VOLUME_TEMPLATE_WGSL`: `mat_volume_medium(world, time)` (the material's answer, clamped: density and emission at least 0, albedo 0 to 1), `mat_volume_transmittance(density, step)` = `exp(−density × step)`, and `mat_volume_begin` / `mat_volume_add`, a front-to-back march whose step integrates its source (`albedo × density × light + emission`) exactly for a medium constant over the step. `volume::twin` is the same sums.
- **The stage.** `VolumeStage` (WGSL owning groups 1 and 2 and a `@compute` entry) through `add_volume_stage`; `volume_pipeline` gives `materials.<m>.volume.<stage>`, groups the view, the stage's two, and the instance (`volume_material_layout_desc`, visible to every stage). `volume_dispatch(material, stage)` gives the pipeline and group 3, or `standard.volume` (a uniform grey medium) while compiling, after a failure (`fallback: true`, counted in `volume_fallback`) and for no material. The manifest and `PsoCook::add_volume_stage` hold the same records; `mat.volume_permutation_budget` (default 32) counts permutations times stages.
Tests: the Volume cases in `compile.rs`, `volume.rs`'s unit tests (a march over a uniform medium matches the closed form), `volume_permutations_count_once_a_stage_against_their_budget`, `the_prewarm_gate_counts_a_volume_fallback`, and on a device `tests/volume.rs` against the twin.

**Done (UI domain, MAT-18, done).** A Ui material shades one pixel of a UI quad, and the UI renderer draws it in its place in the draw list.
- **The graph.** `evaluate_material(s)` with `s.uv` the quad's uv (the command's `uv` rect laid over it), `s.color` its tint (linear, straight alpha: `material.vertex_color` reads it in the UI domain as in particles) and `s.world_position` the pixel in target pixels. The outputs read are `base_color` and `opacity`; others warn. UI modules bind no view: `u_view` is a private, zero variable, so `material.time` reads 0.
- **The contract with `euc_ui`.** `ui.rs` holds the UI's three layouts (`ui_globals_layout_desc`, `ui_textures_layout_desc`, `ui_depth_layout_desc`) and its instance (`ui_instance_layout`, `UI_INSTANCE_BYTES`, seven `vec4`s). A UI material's pipeline (`ui_pipeline`, `materials.<m>.ui.<format>`) has those as groups 0 to 2 and the instance as its vertex buffer, so the UI renderer switches only the pipeline and group 3 for a run of material quads. `UI_TEMPLATE_WGSL`'s `vs_material_ui` covers a quad's region inside its clip; `fs_material_ui` writes the material's colour as the UI writes one (`mat_ui_shade`: linear times the white on sRGB and float targets, sRGB-encoded on plain `Unorm` ones, straight alpha, alpha-blended); `ui::twin` is its CPU twin.
- **Drawing.** A UI renderer registers its target format (`MaterialRuntime::add_ui_target`); every Ui module gets a pipeline for each. `ui_draw(MaterialId, format)` gives the pipeline and group 3 once ready; until then the quad draws nothing and `ui_pending` counts it (the prewarm gate counts it as a fallback). `euc_ui` draws `DrawCmd::Material` quads with it behind its `materials` feature (`UiRenderer::set_materials`, `UiFeature::with_materials`); without it a material quad draws its tint.
- **Budget.** `mat.ui_permutation_budget` (default 32, permutations times target formats); `standard.ui` (an image times the tint) is in the standard library.
Tests: the Ui cases in `compile.rs`, `ui.rs`'s unit tests, `ui_permutations_count_once_a_target_against_their_budget`, `the_prewarm_gate_counts_a_pending_ui_material`, and on a device `euc_ui`'s `tests/ui_materials.rs`, which draws material quads on sRGB and `Unorm` targets against the twin.

**Done (shading-model registry, CHAR-02).** `shading.rs` holds the `ShadingModelRegistry`, the extension point of What to build 14 in its thin form: a crate exports a plain `euc_renderer::ShadingModelDesc` and the app registers it (`MaterialRuntime::register_shading_model`). The registry refuses id 0, id 15, ids above 15, a duplicate id, more than 7 parameter bits and any extended-target bytes (`ShadingModelError`, also `MaterialError::ShadingModel`), and `publish` hands the registered models to the GPU scene each frame, where lighting reads them. `CompileOptions::shading_models` lists the registered ids: a graph naming any other model fails with "shading model N is not registered", and a non-standard model outside the G-buffer domains fails too. The registered ids also reach the paths off the runtime (CHAR-14): `validate_with_models`, `MaterialLibrary::set_shading_models` (the `mat_*` tools get the client's, through `MaterialSurface::with_shading_models`), `PsoCook::set_shading_models` and `euc-materials pso-payload --shading-model ID`; the runtime's own PSO manifest compiles with them too (`a_registered_model_validates_compiles_and_cooks_off_the_runtime`). A graph with a registered model writes `gb_model_word(id, 0)` into emissive alpha after `mat_gbuffer`; standard graphs compile exactly as before and write word 0. The decal merge reads `gbuffer.emissive` and blends metallic only over standard pixels, so a roughness/metallic decal never bends another model's slot (`decal::twin::compose_over_model` is its CPU twin); decal pipelines still write emissive with mask `0b0111`. The G-buffer table above now reads: normal `w` is metallic or the model's slot, and emissive alpha is the model word (renderer, Data formats). No target, size or bandwidth changes: 32 B a pixel of colour targets plus depth. Ids:

  | Id | Model |
  |---|---|
  | 0 | `ShadingModelId::STANDARD`, built in |
  | 1 | skin (`euc_char_render`, CHAR-02) |
  | 2 | eye (`euc_char_render`, CHAR-03): param unused (0); slot = iris mask |
  | 3 | teeth (`euc_char_render`, CHAR-03): param bits 0..3 translucency, 4..6 zero; slot = metallic |
  | 4..=14 | assigned in the WP that builds each model, recorded here, under "Human review required" |
  | 15 | `ShadingModelId::EXTENDED`, reserved for the extended target (REND-15), refused by the registry |

  Tests: `registry_refuses_bad_ids`, `compile_accepts_registered_model_and_refuses_unregistered`, `decal_pipelines_never_write_emissive_alpha`, and in `tests/decals.rs` `standard_pixels_write_word_zero` and `decals_leave_the_metallic_slot_of_other_models`.

**Done (decal upload retries, MAT-19, done).** A failed decal upload loses nothing: unwritten slots are retried and a failed full upload is redone, and the dirty list is bounded by the slots.

**Built (foliage domain, TERR-21, done).** A Foliage material shades one point of a blade, card or leaf whose vertices a caller's stage makes, writes the G-buffer cut by its alpha mask, and draws the same cut into shadow views. Built in terrain's TERR-21 for ground cover, its first caller; it follows the terrain and volume domains' pattern.
- **The graph.** `evaluate_material(s)` with `s.uv` across the blade and from its tip (0) to its root (1), `s.color` the plant's colour from the stage (`material.vertex_color` reads it in the Foliage domain as in particles and UI), `s.normal` the stage's normal (a back face mirrors it across the vertical), `s.world_position` and screen differences. The outputs read are base colour, normal, roughness, metallic, emissive, occlusion, `opacity_mask` and `alpha_cutoff`; others warn. A registered shading model may be named (its id goes in the model word). `MaterialOutput` and the shared templates are unchanged, so **no other module's hash changed** (`other_modules_hash_as_before` holds the standard opaque module's).
- **The stage.** `FoliageStage` (WGSL owning groups 1 and 2, a vertex entry and an optional shadow vertex entry, both returning the template's `FoliageVarying`) through `add_foliage_stage`. Each Foliage module gets two pipelines for each stage (`foliage_pipeline`): `materials.<m>.foliage.<stage>` (`fs_material_foliage`, the G-buffer's targets and reverse-Z depth) and `materials.<m>.foliage_shadow.<stage>` (`fs_material_foliage_depth`, depth only, the renderer's shadow bias), no culling. `foliage_draw(material, stage, pass)` gives the pipeline and group 3, or `standard.foliage` (the stage's colour times a factor and an optional card map, cut at 0.5, roughness 0.85) while compiling, after a failure (`fallback: true`, counted in `foliage_fallback`) and for no material. The manifest and `PsoCook::add_foliage_stage` hold the same records; Foliage permutations times stages count against `mat.surface_permutation_budget`.
Tests: the Foliage cases in `compile.rs` (`the_standard_foliage_material_compiles_to_gbuffer_and_depth_entries`, `foliage_reads_the_surface_outputs_and_the_mask`, `vertex_colour_reads_the_stage_in_foliage`, `foliage_takes_a_registered_shading_model`, `other_modules_hash_as_before`), `foliage.rs`'s unit tests, `foliage_permutations_count_twice_a_stage_against_the_surface_budget`, `the_prewarm_gate_counts_a_foliage_fallback`, and on a device `euc_terrain_render`'s `tests/ground_cover.rs` (a Foliage material's colour and alpha cut in the G-buffer and in shadows).

**Still to do.**

- Slang codegen and the `ShaderCompiler` cache, with SPIR-V, DXIL and MetalLib targets.
- Bindless parameters. v1 binds one group per instance and replays the scene draw for each.
- Masked materials in the visibility buffer (an alpha-tested id raster), and resolve bins per pipeline with bindless parameters. Classification and bins are the renderer's (REND-06).
- A caller for the volume domain (ENV-05), coloured extinction and 3D texture parameters, and layered BSDFs. A UI clock for `material.time` and occlusion for material quads. Post materials after the tonemap and before bloom. A terrain material for each layer, compressed layer maps, and wetness and snow in the terrain domain. Decal culling and mip selection from depth.
- Masked surfaces in the renderer's `renderer.shadow_depth` pass, whose draws are GPU-culled and not split by material.
- UV set 1 for maps other than occlusion in the standard material, and for characters' deformed vertices.
- The session commands of the agent surface (`mat.pipelines`, `mat.prewarm`, `mat.uber_frames`) and the editor's graph view.

**Mipmaps and anisotropy (MAT-22, done).** `upload_texture` builds the full mip chain on the CPU (`euc_materials::mips::mip_chain`): sRGB levels averaged in linear light, normal maps renormalised (`TextureOptions::normal_map()`), alpha-cut textures keeping their coverage at the cutoff (`TextureOptions::masked(c)`); `upload_texture_with` takes the options and `TextureOptions::no_mips()` keeps one level. The default material sampler is anisotropic by `r.mat.anisotropy` (1 to 16, default 8, live).

**Resolve gradients under mips and anisotropy (MAT-23, done).** The resolve's analytic differences are the coarse ones: the forward differences at the 2 × 2 quad's top-left pixel on the triangle's plane, for all four pixels, as a raster takes implicit derivatives (its helper lanes extrapolate the same plane). With mips and anisotropy 1 this brings the resolve from albedo 5, occlusion 5 and normal 4.35e-2 of the raster to 3, 2 and 1.71e-2 on lavapipe. Under `r.mat.anisotropy` 8 the remaining gap on lavapipe (albedo 27, occlusion 9, normal 0.541) is the driver's: lavapipe lowers `textureSampleGrad` to an explicit-LOD sample (`lower_txd`), which llvmpipe never filters anisotropically, so its resolve under anisotropy 8 is its resolve under anisotropy 1 pixel for pixel and the gap is exactly the raster's own change from 1 to 8 (`lavapipe_resolves_gradient_samples_isotropically`). Devices that filter gradient samples anisotropically are held to the MAT-03 ceilings by `default_anisotropy_resolve_gap_is_pinned`; lavapipe keeps its measurement pinned. Resolve PSO hashes changed; raster ones did not.

**Built (leaves, MAT-25, review).** `Material::keep_normal` lights both sides of a two-sided surface alike, and `Material::light_through` lets light from behind through, by a registered lighting model (`leaf_shading_model`). Area lights, the sky and bounced light treat a leaf as opaque (MAT-26).

**Built (each material's own draws, REND-68, review).** `MaterialFeature` records a material's own draws from the renderer's sorted lists. Before, it recorded the whole scene for each material and dropped the rest in the vertex stage, which it still does on a device with no compute shaders or no first instance in indirect draws.

## Purpose and scope

This module owns everything between "an artist, designer or agent describes a surface" and "the
GPU has a ready pipeline that shades it without a hitch". That covers the shader language strategy
and toolchain, the shader module and permutation system, the material graph compiler, material
assets and instances with their GPU parameter buffers, the layered BSDF model every lit material
compiles to, material domains (surface, translucent, decal, terrain, volume, post, UI), the
visibility-buffer material resolve passes, PSO pre-compilation and caching, and hot reload.

The two hard requirements are **no shader-compile hitches ever** (competitive responsiveness) and
**bounded permutation counts** (GTA-scale content without a million pipelines).

**In scope**

- Shader source language (Slang) and the shared shader library; compilation to SPIR-V, DXIL, MSL and WGSL.
- `ShaderCompiler` service: local and distributed compilation, caching by content hash, reflection of bindings and push constants, error reporting with source maps.
- `ShaderModule`s (shared shader code units), entry points and `ShaderPermutation` control (static switches, feature levels, budgets).
- Material graph model and compiler (`MaterialGraph` → Slang), with type checking, constant folding and dead-node elimination.
- `Material` (compiled shader + parameter layout) and `MaterialInstance` (parameter overrides, no recompilation).
- Layered BSDF ("substrate-style" slabs and operators) and the shading-model extension point used by character rendering (skin, hair, eyes) and others.
- `MaterialDomain`s: Surface (opaque/masked), Translucent, Decal, Terrain, Volume, PostProcess, Ui, Foliage (TERR-21), plus registered domains from other crates.
- Visibility-buffer material resolve passes (per material bin) and forward passes for translucency.
- PSO key enumeration, manifests, pre-compilation (cook, install, boot), runtime fallback pipelines.
- Hot reload of shaders, graphs and instance parameters.

**Out of scope (owned elsewhere)**

- Graph editing UI and the `GraphModel` adapter over `MaterialGraph`: graph-tools (studio) (L6; this crate has no editor edge).
- Pipeline objects and the on-disk driver cache: [rhi](rhi.md) (`PipelineDesc`, `PipelineCache`).
- Material tile classification and binning: [renderer](renderer.md) (this crate provides the resolve shaders it dispatches).
- Lighting integrals, shadows and GI: [lighting-gi](lighting-gi.md) (consumes the thin G-buffer and the BSDF evaluation functions from here).
- Skin/hair/eye shading model internals: [character-rendering](character-rendering.md) (registers shading models through this crate's extension point).
- Texture compression and cooking: [asset-pipeline](../assets/asset-pipeline.md).
- Harness-made textures and material graphs: imported by [asset-pipeline](../assets/asset-pipeline.md) with `Origin::Generated` (README D13: the engine runs no model). This crate validates them like any other material.

## What to build

1. **Shader library (`shaders/`)**: Slang modules for common code: GPU scene access, view constants, bindless helpers, VT sampling, visibility-buffer attribute fetch (provided by geometry), BRDF/BSDF functions, colour spaces, noise. Generated headers from `GpuPod` types for every CPU/GPU shared struct.
2. **`ShaderCompiler` service (`euc_shader_compiler`)**: compiles `(module, entry, permutation, target)` to bytecode; targets SPIR-V (Vulkan), DXIL (D3D12), MSL/metallib (Metal), WGSL (wgpu v1), console formats via private plugins; returns bytecode, reflection and diagnostics.
3. **Compiler cache**: content-addressed by `ContentHash(source closure + defines + compiler version + target)`; local disk + the shared [asset-pipeline](../assets/asset-pipeline.md) `DerivedDataCache`.
4. **Distributed compile**: compile jobs farmed to cook workers; deterministic outputs; per-job timeout and retry.
5. **Shader reflection**: bindings, push-constant layout, workgroup sizes, resource usage; validated against the engine's single bindless pipeline layout (any non-bindless binding is a compile error).
6. **`ShaderModule` system**: module manifests (`.shader.ron`) declaring entry points, imports, permutation axes and domains; modules are assets with `AssetId`s.
7. **`ShaderPermutation` control**: typed permutation axes (bool or enum) with per-axis "static" vs "dynamic branch" choice; per-module and global permutation budgets; a permutation reducer that collapses rarely used combinations into dynamic branches.
8. **Material graph model (`MaterialGraph`)**: typed nodes (math, texture sample, VT sample, parameters, world position, time, wind, wetness, vertex colour, custom Slang function, layer operators), pins with types (`f32..f32x4`, `Texture2D`, `BsdfSlab`, `MaterialLayer`), subgraphs (material functions).
9. **Material graph compiler**: graph → typed IR → optimisations (constant folding, CSE, dead-node elimination, texture-sample merging, uniform hoisting) → Slang function `evaluate_material(SurfaceContext) -> MaterialOutput`; deterministic output and stable parameter layout.
10. **`Material` asset**: compiled graph + domain + shading model + parameter layout + default values + permutation set; registered with the renderer to obtain a `MaterialId` and a `MaterialGpuInfo` entry.
11. **`MaterialInstance`**: parameter overrides (scalars, vectors, textures, static switches only if pre-declared); no new shaders unless static switches change; written into a GPU parameter buffer at `params_offset`.
12. **Dynamic material parameters**: per-entity parameter overrides via an ECS component (`MaterialOverrides`) mapped to GPU-scene extension columns (e.g. damage tint, wetness boost, highlight) without new instances.
13. **Layered BSDF**: slab model (base: diffuse + specular GGX with multiple-scattering compensation; optional coat, sheen, transmission, subsurface hook, anisotropy, thin-film); operators `Mix(a, b, w)` and `Coat(top, bottom, thickness)`; compiled to a bounded closure (≤ 4 slabs after flattening) in the thin G-buffer plus an extended-data buffer for complex pixels.
14. **Shading-model extension point**: crates register `ShadingModel`s (skin, hair, eye, cloth, foliage two-sided) with their G-buffer encoding and evaluation functions; IDs fit in 4 bits of the G-buffer material flags.
15. **Material domains (`MaterialDomain`)**: each domain defines required outputs, allowed nodes, entry points and passes: Surface, Masked (alpha test), Translucent (forward+), Decal (deferred decals, DBuffer), Terrain (layered blend, VT), Volume (fog/clouds density functions used by [environment](environment.md)), PostProcess, Ui, Particle ([vfx](vfx.md)).
16. **Visibility-buffer resolve passes**: per material bin, an entry that reconstructs barycentrics and derivatives from the visibility buffer, fetches vertex attributes (geometry-provided functions), evaluates the material, encodes the thin G-buffer; one pipeline per (material, shading model) combination. On the wgpu backend the entry is a fragment shader drawn over each bin's tiles, because WebGPU cannot write `Rgba8UnormSrgb` or `Rg16Float` from compute; a compute entry may replace it where typed storage writes allow.
17. **Masked and WPO hooks**: compiled alpha-test and world-position-offset functions callable from geometry's cull/raster shaders through a function table (by `masked_shader_index`).
18. **Uber-material fallback**: one precompiled pipeline per domain that evaluates any material instance of the "standard" shading model via parameters only; used while a specific PSO is pending, and as the default for generated or low-importance content.
19. **PSO key enumeration**: compute the set of `PipelineDesc`s each material needs (domain × passes × vertex path × shading model × target formats) without running the game.
20. **PSO manifests and prewarm**: merge enumerated keys with keys recorded in playtests and bot runs; cook-time compile; install-time and boot-time prewarm through RHI `PipelineCache::prewarm`; progress reporting to UI.
21. **Hot reload**: file and asset watchers → incremental recompile (only affected permutations) → atomic pipeline swap at frame boundary; material instance parameter edits apply next frame without recompile.
22. **Validation and linting**: material cost estimate (ALU, texture samples, registers) per domain with budgets; lint rules (unbounded loops, derivative use in compute without explicit derivatives, missing LOD on VT samples, NaN-unsafe ops).
23. **Editor integration**: graph data and preview hooks for graph-tools (studio)' material adapter, live preview world with standard lighting rigs, instance parameter inspector, permutation and PSO stats panel, shader error panel with click-through.
24. **Agent surface**: compile, validate, cost estimates, create graphs/instances from JSON, PSO coverage (see Agent surface).

## How it works

### Toolchain overview

```mermaid
flowchart LR
    subgraph Authoring
        G[Material graph<br/>editor or agent JSON] --> MC[Graph compiler<br/>IR, optimise]
        H[Hand-written Slang<br/>shaders/ library, features]
    end
    MC --> SL[Generated Slang<br/>evaluate_material]
    SL --> SC[ShaderCompiler<br/>slangc front end]
    H --> SC
    SC -->|SPIR-V| VK[Vulkan]
    SC -->|DXIL| DX[D3D12]
    SC -->|MSL -> metallib| MT[Metal]
    SC -->|WGSL| WG[wgpu v1]
    SC --> RF[Reflection + diagnostics]
    SC --> CC[(Compiler cache / DDC)]
    CC --> PK[PSO key enumeration + manifest]
    PK --> PW[Prewarm: cook, install, boot<br/>rhi PipelineCache]
```

**Why Slang**: one source language with modules, generics and interfaces (needed for the material
compiler's typed output and for shading-model extension), first-class targets for every API we
need including WGSL, automatic differentiation (useful for neural and inverse-rendering features
in v3), and a permissive licence. Hand-written WGSL is allowed in P1 only, for the bootstrap 2D
path; from P2 all shaders are Slang. If Slang's WGSL output proves insufficient for v1, the
fallback is SPIR-V → `naga` → WGSL.

### Shader modules and permutations

- A module manifest declares entry points and **permutation axes**, e.g.
  `axis USE_VT: bool (static)`, `axis QUALITY: enum {Low, High} (static)`,
  `axis HAS_DETAIL_NORMAL: bool (dynamic)`. Static axes create separate bytecode; dynamic axes
  become uniform branches (cheap on modern GPUs when coherent).
- **Budgets**: each module declares `max_permutations` (default 16); the global budget per domain
  is enforced at cook time (default 4,096 compiled permutations for Surface, 512 for Decal and
  1,024 for Particle, where particle permutations count once per vertex stage). Exceeding a budget
  fails the cook with a report listing the axes to demote to dynamic.
- **Reducer**: playtest/bot telemetry counts which static combinations are actually used; unused
  combinations are dropped from the manifest, rare ones (< 0.1% of draws) are served by a more
  general permutation.

### Material graph compilation

```text
MaterialGraph (nodes + typed pins)
  -> type check (pins, domain-allowed nodes, required outputs)          errors with node ids
  -> lower to SSA IR (one value per output pin)
  -> optimise: constant fold, CSE, dead nodes, merge samples of same texture+uv,
               hoist instance-uniform math to CPU (parameters), clamp derivative-sensitive ops
  -> parameter layout: sort by type/size, pack into 16-byte rows; stable across edits
     when names are unchanged (instances survive graph edits)
  -> emit Slang: struct MaterialParams {...}; MaterialOutput evaluate_material(SurfaceContext s)
  -> cost estimate (ALU ops, samples, registers from compiler reflection)
```

- **Determinism**: same graph + compiler version → byte-identical Slang. Node IDs, not node order,
  drive naming, so moving nodes in the editor never changes output.
- **Stable parameter layout** lets instances keep values when the parent graph changes, and lets
  agents edit instances without recompiling.
- **Material functions** (subgraphs) are inlined at compile time; they are also assets, versioned.

### Layered BSDF

```text
MaterialOutput {
  layers: [Slab; <=4] flattened from operators,  // Coat(top, Mix(a, b, w)) etc.
  normal, emissive, opacity, ao, shading_model_id, extra (model-specific)
}
Slab = { base_color, metallic, roughness, specular, anisotropy?, sheen?, thin_film?,
         transmission?, sss_profile_id?, coverage, thickness }
Encode -> thin G-buffer (simple pixels: 1 slab) + extended buffer (complex pixels: 2..4 slabs)
Evaluate (lighting): energy-conserving vertical layering with albedo-scaling approximations
                     (Kulla-Conty multiple-scattering compensation for GGX)
```

- Most pixels in a city are one slab (concrete, metal, asphalt) and pay nothing extra; car paint
  (coat over flakes over metal), wet surfaces (water coat), and skin use more slabs.
- A per-tile "complex pixel" classification lets lighting run a cheap path for one-slab tiles.
- **Wetness and weather**: every Surface material gets an engine-provided `Coat` water layer driven
  by `SurfaceWetness` from [time-weather](../world/time-weather.md). This crate does not depend on
  time-weather: [environment](environment.md) writes wetness into a renderer frame constant and
  wetness mask texture that the shader library reads, so rain looks right on all content without
  per-material work.

### Visibility-buffer resolve

```text
renderer: classify tiles by MaterialId -> bins + indirect args
for each bin (one dispatch, pipeline = (material, shading model, permutation)):
   for each pixel in bin tiles:
     (instance, cluster, tri) = vis_buffer[p]
     attrs, barycentrics, ddx/ddy = geometry_fetch(instance, cluster, tri, p)   // analytic derivatives
     out = evaluate_material(SurfaceContext{attrs, derivs, view, instance_params})
     gbuffer[p] = encode(out)
```

- Analytic derivatives from barycentrics replace hardware quad derivatives so texture LOD and
  filtering are correct in compute.
- On the wgpu backend the resolve is a fragment entry drawn over each bin's 8 × 8 tile quads
  (`draw_indirect`), not a compute dispatch, because WebGPU cannot write `Rgba8UnormSrgb` or
  `Rg16Float` from compute. A compute entry may replace it where typed storage writes allow.
- Pipelines pending in the RHI cache fall back to the uber-material for their bin; the frame
  never stalls.

### PSO pipeline (no hitches by construction)

1. **Enumerate** at cook time: for each material, domain rules expand to the exact `PipelineDesc`
   list (vertex path: static/skinned/WPO; passes: resolve/depth/shadow/forward; target formats).
2. **Record**: playtests and bots log every key actually requested (`rhi.pso_requests`); CI merges
   logs into `pso_manifest.ron`.
3. **Compile**: cook compiles bytecode for every key in the manifest; packaging stores it.
4. **Prewarm**: install time (driver blobs), boot (missing blobs, background, progress in menus),
   streaming (materials in a cell prewarm when the cell enters the load radius, seconds before use).
5. **Fallback**: any key still pending at draw time uses the domain's uber-material; a metric
   counts these frames and a gate fails CI if bots see any after warm-up.

### Hot reload

```text
file change (.slang / graph asset / instance) -> dependency graph lookup (which modules, materials)
  -> recompile affected permutations on the compiler service (parallel, cached)
  -> new bytecode hashes -> rhi PipelineCache::get_or_create (async)
  -> at frame boundary: swap MaterialId's pipeline handles when Ready; keep old until then
instance parameter edit -> GPU parameter buffer write next frame (no compile)
```

Targets: instance edit visible next frame; single-material graph edit ≤ 1 s; shared-library edit
affecting 1,000 materials ≤ 30 s on a workstation with the compile farm.

### Memory and threading

- Compilation never runs on the main or render thread; the runtime compiler (editor/tools only)
  runs on kernel `Background` jobs or out-of-process workers (crash isolation for compiler bugs).
- Material parameter buffer: one GPU buffer (default 64 MB) with free-list allocation per instance;
  dynamic overrides use GPU-scene extension columns.
- Shipping builds contain no compiler; all bytecode is cooked.

## Public API sketch

Signatures only. `ShaderModule`, `ShaderPermutation`, `MaterialGraph`, `Material`,
`MaterialInstance`, `MaterialDomain` and `ShaderCompiler` are canonical names.

```rust
// ---------- Shader modules and permutations ----------
#[derive(Reflect, Clone, Debug)]
pub struct ShaderModule {
    pub id: AssetId,
    pub source: AssetRef<SlangSource>,
    pub entries: Vec<EntryPointDesc>,          // name, stage, workgroup size
    pub axes: Vec<PermutationAxis>,
    pub max_permutations: u16,
    pub domains: Vec<MaterialDomain>,          // which domains may use it (empty = library)
}

#[derive(Reflect, Clone, Debug)]
pub struct PermutationAxis {
    pub name: SmolStr,
    pub values: AxisValues,                    // Bool | Enum(Vec<SmolStr>)
    pub mode: AxisMode,                        // Static | Dynamic
}

/// A concrete choice of static axis values. Hash is part of every compile key.
#[derive(Reflect, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ShaderPermutation { pub values: SmallVec<[(AxisId, u8); 8]> }

// ---------- Compiler ----------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub enum ShaderTarget { SpirV { vk_version: u8 }, Dxil { sm: u8 }, Msl { version: u8 }, Wgsl, Console(u16) }

#[derive(Clone, Debug, Reflect)]
pub struct CompileRequest {
    pub module: AssetId,
    pub entry: SmolStr,
    pub permutation: ShaderPermutation,
    pub target: ShaderTarget,
    pub debug_info: bool,
    pub optimisation: OptLevel,
}

pub struct CompiledShader {
    pub hash: ContentHash,                     // bytecode hash; RHI ShaderStageRef uses this
    pub bytecode: std::sync::Arc<[u8]>,
    pub reflection: ShaderReflection,          // push constants, workgroup, resource usage
    pub cost: ShaderCost,                      // ALU, samples, registers (backend estimate)
    pub diagnostics: Vec<ShaderDiagnostic>,
}

/// Local or remote compiler service. Tools/editor builds only.
pub trait ShaderCompiler: Send + Sync {
    fn compile(&self, req: &CompileRequest) -> CompileTicket;
    fn poll(&self, ticket: CompileTicket) -> Option<Result<CompiledShader, ShaderError>>;
    fn compile_batch(&self, reqs: &[CompileRequest]) -> BatchTicket;
    fn version(&self) -> CompilerVersion;      // part of every cache key
}

/// Runtime bytecode store (cooked); implements the RHI's BytecodeSource.
pub struct ShaderLibrary { /* hash -> bytecode per target, streamed from packages */ }
impl BytecodeSource for ShaderLibrary { /* ... */ }

// ---------- Domains and shading models ----------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub enum MaterialDomain {
    Surface, Masked, Translucent, Decal, Terrain, Volume, PostProcess, Ui, Particle,
    /// Registered by other crates (e.g. hair strands); id < 64.
    Custom(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub struct ShadingModelId(pub u8);            // 4 bits used in the G-buffer

/// Registered by crates that add shading models (character-rendering: skin, hair, eye).
pub trait ShadingModel: Send + Sync + 'static {
    fn id(&self) -> ShadingModelId;
    fn name(&self) -> &'static str;
    /// Slang module implementing encode/decode and the lighting evaluation interface.
    fn module(&self) -> AssetId;
    fn extra_gbuffer_bytes(&self) -> u8;        // 0..=8 in the extended buffer
    /// The model keeps its own scalar in the metallic slot (`gbuffer.normal.w`).
    fn uses_metallic_slot(&self) -> bool;
    /// Bits of the 7-bit parameter in the G-buffer's model word the model uses.
    fn param_bits(&self) -> u8;
}

pub struct MaterialRegistry { /* domains, shading models, MaterialId allocation via renderer */ }
impl MaterialRegistry {
    pub fn register_shading_model(&mut self, model: Box<dyn ShadingModel>) -> Result<(), MaterialError>;
    pub fn register_domain(&mut self, desc: DomainDesc) -> Result<MaterialDomain, MaterialError>;
}

// ---------- Material graph ----------
#[derive(Reflect, Clone, Debug)]
pub struct MaterialGraph {
    pub domain: MaterialDomain,
    pub shading_model: ShadingModelId,
    pub nodes: Vec<MaterialNode>,              // stable NodeId inside
    pub edges: Vec<MaterialEdge>,              // (from NodeId, pin) -> (to NodeId, pin)
    pub parameters: Vec<ParameterDecl>,        // name, type, default, range, group, ui hints
    pub static_switches: Vec<PermutationAxis>,
}

impl MaterialGraph {
    pub fn validate(&self, reg: &MaterialRegistry) -> Vec<GraphDiagnostic>;
    pub fn compile(&self, reg: &MaterialRegistry) -> Result<CompiledGraph, MaterialError>;
}

// graph-tools wraps MaterialGraph in its own `GraphModel` adapter; no editor types here.

pub struct CompiledGraph {
    pub slang: String,                          // deterministic
    pub layout: ParameterLayout,                // stable offsets
    pub cost: ShaderCost,
}

// ---------- Materials and instances ----------
#[derive(Reflect, Clone, Debug)]
pub struct Material {
    pub id: AssetId,
    pub graph: AssetRef<MaterialGraph>,
    pub domain: MaterialDomain,
    pub shading_model: ShadingModelId,
    pub layout: ParameterLayout,
    pub defaults: ParameterBlock,
    pub permutations: Vec<ShaderPermutation>,  // the allowed static combinations
    pub flags: MaterialFlags,                   // MASKED, TWO_SIDED, WPO, TRANSLUCENT, DECAL
    pub wpo_max_m: f32,
}

#[derive(Reflect, Clone, Debug)]
pub struct MaterialInstance {
    pub id: AssetId,
    pub parent: AssetRef<Material>,            // or another instance (chain depth <= 4)
    pub overrides: Vec<ParameterOverride>,     // by parameter name; validated against layout
    pub static_switches: Vec<(AxisId, u8)>,    // must match a permutation the parent allows
}

/// Runtime handle cache: MaterialInstance asset -> renderer MaterialId + GPU params.
pub struct MaterialRuntime { /* ... */ }
impl MaterialRuntime {
    pub fn resolve(&mut self, instance: AssetId) -> Result<MaterialId, MaterialError>;
    pub fn set_parameter(&mut self, instance: AssetId, name: &str, value: ParameterValue) -> Result<(), MaterialError>;
    pub fn pipelines_ready(&self, id: MaterialId) -> PipelineReadiness;  // Ready | Fallback | Failed
    pub fn prewarm(&mut self, instances: &[AssetId], deadline: Deadline) -> PrewarmTicket;
}

/// Per-entity dynamic parameter overrides without new instances (damage tint, highlight).
#[derive(Component, Reflect, Clone, Default)]
pub struct MaterialOverrides { pub values: SmallVec<[(ParamSlot, [f32; 4]); 2]> }

// ---------- PSO enumeration ----------
pub fn enumerate_pipelines(material: &Material, ctx: &EnumerationContext) -> Vec<PipelineDesc>;

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum MaterialError {
    #[error("graph invalid: {0} diagnostics")]
    InvalidGraph(usize),
    #[error("permutation budget exceeded in {module}: {count} > {budget}")]
    PermutationBudget { module: String, count: u32, budget: u32 },
    #[error("parameter {0} not in layout")]
    UnknownParameter(String),
    #[error("static switch combination not allowed by parent material")]
    SwitchNotAllowed,
    #[error(transparent)]
    Shader(#[from] ShaderError),
}

#[derive(thiserror::Error, Debug)]
pub enum ShaderError {
    #[error("compile failed: {0:?}")]
    Compile(Vec<ShaderDiagnostic>),
    #[error("non-bindless binding {0} in shader; all resources must use the bindless heap")]
    NonBindless(String),
    #[error("compiler service unavailable")]
    Unavailable,
}
```

## Data formats and schemas

- **Shader module (`.shader.ron`)**: entry points, imports, permutation axes (`AxisMode::Static` or
  `Dynamic`), `max_permutations` (default 16), domains. Source is Slang (`AssetRef` to `.slang`).
  P1 may still store hand-written WGSL; from P2 the cook rejects WGSL.
- **Compile key**: `ContentHash` of the source closure, axis values, `CompilerVersion`, and
  `ShaderTarget`. Bytecode is stored in the derived-data cache and in packages under that hash.
  The runtime `ShaderLibrary` maps hash → bytes per target. Shipping packages contain no compiler.
- **Material graph (`.mgraph`, RON)**: domain, shading model, nodes, edges, parameters, static
  switches. Cook emits `CompiledGraph` Slang plus a `ParameterLayout` (name, type, offset, default).
  Layout is stable for a given graph hash; adding a parameter appends, it does not renumber.
- **Material (`.mmat`)**: graph ref, domain, shading model, layout, defaults, allowed
  `ShaderPermutation`s, flags (`MASKED`, `TWO_SIDED`, `WPO`, `TRANSLUCENT`, `DECAL`), `wpo_max_m`.
- **Instance (`.minst`, RON)**: parent ref (chain depth ≤ 4), overrides, static switches that must
  match a parent permutation. No bytecode of its own.
- **Parameter buffer**: one GPU buffer, default 64 MB, free-list suballocation. Each instance
  records `params_offset` and size. Dynamic `MaterialOverrides` are GPU-scene columns, not buffer
  reallocations.
- **PSO manifest (`pso_manifest.ron`)**: enumerated `PipelineDesc` keys plus keys recorded by
  playtests (`rhi.pso_requests`). Cook compiles every key. Packaging stores bytecode; install and
  boot prewarm through RHI `PipelineCache`.
- **Cost report (JSON)**: per permutation `{alu, texture_samples, registers, warnings[]}` from
  `ShaderCost`. Cook fails the domain budget (see Performance budgets).
- **CVars owned**: `mat.max_permutations` (16), `mat.surface_permutation_budget` (4096),
  `mat.decal_permutation_budget` (512), `mat.particle_permutation_budget` (1024),
  `mat.param_buffer_mb` (64), `mat.uber_fallback` (true), `mat.hot_reload` (editor/tools only),
  `mat.cost_samples_max` (16 for Surface), `mat.cost_alu_max` (256 for Surface),
  `r.mat.debug_bins` (off).

## Integration points

| Module | Materials consumes | Materials provides |
|---|---|---|
| [renderer](renderer.md) | `RenderGraph`, `MaterialId` allocation, `GpuScene` extension columns, `MaterialGpuInfo` table | Resolve shaders, `MaterialRuntime`, parameter buffer, uber-material pipelines |
| [rhi](rhi.md) | `PipelineDesc`, `PipelineCache`, `BindlessHeap`, `ShaderStageRef` | `BytecodeSource` via `ShaderLibrary` |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor`, `DerivedDataCache`, `ContentHash` | Shader, graph and PSO-manifest processors |
| [asset-database](../assets/asset-database.md) | `AssetId`, `ValidationRule` | Permutation-budget and cost rules (they also run on harness-made `Origin::Generated` graphs and instances before save) |
| [io-streaming](../assets/io-streaming.md) | `StreamHandle` for bytecode pages | — |
| [geometry](geometry.md) | Visibility-buffer attribute fetch (shader functions geometry owns) | Masked and WPO function table indexed by `masked_shader_index`; domain flags on `MaterialGpuInfo` |
| [character-rendering](character-rendering.md) | Registered `ShadingModel`s (skin, eye, teeth, hair, cloth) | `ShadingModelId` (4 bits), `MaterialDomain::Custom`, parameter layout |
| [lighting-gi](lighting-gi.md) | `lighting.slang` light loop, imported at shader level (no crate edge; lighting depends on this crate) | Surface BSDF evaluation and a hit-lighting permutation (albedo, normal, emissive) |
| [environment](environment.md) | — | `MaterialDomain::Volume` density functions |
| [vfx](vfx.md) | — | `MaterialDomain::Particle` |
| [terrain-foliage](../world/terrain-foliage.md) | — | `MaterialDomain::Terrain`, `MaterialDomain::Foliage` (TERR-21) |
| [post-upscaling](post-upscaling.md) | — | `MaterialDomain::PostProcess` |
| [ui-runtime](../gameplay/ui-runtime.md) | — | `MaterialDomain::Ui` |
| graph-tools (studio) | — | `MaterialGraph`, `ShaderCompiler` and preview hooks for its material adapter |
| [packaging-deployment](../build-ops/packaging-deployment.md) | — (L5; its installer calls our prewarm) | PSO manifest and bytecode for its install-time `prewarm_pso` step |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `mat.*` commands |

**Interface requests**

- **renderer**: keep `MaterialGpuInfo` (masked flag, `wpo_max_m`, shading model, pipeline readiness)
  as the table geometry reads, so `euc_geometry` does not depend on this crate. Geometry already
  asked for this; this doc confirms the fields.
- **character-rendering**: five shading models fit in the 4-bit id. Strand lighting should use
  `MaterialDomain::Custom` so it does not consume another G-buffer id. See that module's request.
- **lighting-gi**: every `MaterialDomain::Surface` material compiles a hit-lighting permutation
  (albedo, normal, emissive only), as lighting already requested.
- **rhi**: `PipelineCache::prewarm` reports per-key `Ready | Pending | Failed`. This crate's
  fallback metric counts frames spent in `Pending`.

## Performance budgets

Console baseline. Material resolve is part of the GPU frame (README §2.3, ≤ 16 ms at 60 fps,
≤ 8 ms at 120 fps). Hitch means a frame over 2× budget.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Surface permutations compiled per cook | ≤ 4,096 | 4,096 | cook report; overflow fails the cook |
| Decal permutations compiled per cook | ≤ 512 | 512 | cook report; overflow fails the cook. 1/8 of Surface: 32 decal materials × 16 permutations, or about 128 with two switches |
| Particle permutations × vertex stages per cook | ≤ 1,024 | 1,024 | cook report; overflow fails the cook. 256 per stage for the four planned renderer kinds (sprite, mesh, ribbon, beam) |
| Per-module static permutations | ≤ 16 | 16 | module manifest |
| Surface shader cost | ≤ 16 texture samples, ≤ 256 ALU | 24 samples, 384 ALU | `ShaderCost` at cook |
| Parameter buffer | 64 MB | 96 MB | `MemTag::Materials` |
| Instance edit visible | next frame | 2 frames | editor test |
| One-graph hot reload | ≤ 1 s | 2 s | watcher test |
| Shared-library edit, 1,000 materials | ≤ 30 s | 60 s | workstation with the compile farm |
| PSO miss after boot prewarm, bot run | 0 frames on uber fallback | 0 | `mat.uber_frames` metric |
| Material resolve, city view, 1440p | ≤ 2.0 ms GPU | 3.0 ms | GPU timestamp `euc.materials.resolve` |
| Resolve, competitive 1080p | ≤ 1.0 ms GPU | 1.5 ms | `bench_150_materials` |
| CPU of `MaterialRuntime::resolve` cache hit | ≤ 50 ns | 200 ns | `bench_resolve` |
| Allocations on the resolve hot path | 0 | 0 | allocation harness |

## Open-source starting points

Verify current versions at implementation time.

| Library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| shader-slang (`slangc`) | 2025.x line, verify at implementation | 1 | Front end: Slang → SPIR-V, DXIL, MSL, WGSL | WGSL output has lagged other targets; compiler bugs must not crash the editor | Isolated cook worker. If WGSL is short for the wgpu v1 backend, SPIR-V → `naga` → WGSL as the documented fallback. Apache-2.0 |
| `naga` | latest stable | 0 | SPIR-V to WGSL fallback and reflection cross-check | Not a material compiler; no Slang | Keep as a fallback only. MIT or Apache-2.0 |
| DXC | latest stable | 0 | Reference for DXIL validation when Slang's DXIL fails a driver | NCSA/University of Illinois licence (BSD-like, not MIT/Apache). Flag for legal review before shipping the binary | Cook-time validator only, not a runtime dependency |
| `rspirv` | latest stable | 0 | Tests that bytecode parses | No optimisation | Keep in tests |

No crate is a material-graph compiler or a PSO manifest planner at this scale. Those are
in-house. Slang stays Tier 1: we pin a version, we do not fork unless a target is missing for
more than one phase.

## Everything needed to be fully operational

- **Slang toolchain** pinned in the repo, plus a cook worker that crashes without taking the editor down.
- **Shader library** (`shaders/`): GPU-scene access, bindless helpers, visibility-buffer fetch, BSDF functions. P1 ships the sprite subset only.
- **Standard materials**: lit surface, masked foliage, terrain layer blend, UI, particle. One uber pipeline per domain, compiled at cook and present in every shipping package.
- **Preview rigs**: three lighting environments (noon, night, studio) for graph-tools, fed by the same resolve shaders.
- **PSO recording** turned on for verification bots so `pso_manifest.ron` stays current.
- **Install prewarm** UI progress from `PipelineCache` (packaging owns the installer; this crate owns the manifest).
- rustdoc on `ShaderCompiler`, `MaterialGraph` and `MaterialRuntime`, plus a crate `AGENT.md` with the permutation-budget rule.

### Definition of done

- [ ] P1: hand-written shaders draw the P1 ring through the RHI. No graph compiler required.
- [ ] P2: material graphs compile to Slang, instances override parameters without a new shader, hot reload of one graph ≤ 1 s.
- [ ] P3: PSO manifest prewarms the P3 mission; bot run records zero uber-fallback frames after boot.
- [ ] P4: terrain domain ships, with the terrain permutation inside the 4,096 surface-equivalent budget for that domain.
- [ ] P5 (v2): layered BSDF (≤ 4 slabs) and character shading-model registration.
- [ ] P6: cost gates on in CI, held at competitive budgets.
- [ ] P7 (v3): hit-lighting permutation for every surface, shared-library reload of 1,000 materials ≤ 30 s.
- [ ] Shipping builds contain no compiler. `#![forbid(unsafe_code)]` in `euc_materials` (the cook worker may shell out; it does not embed `unsafe`).

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Graph validate rejects cycles, type mismatches and unknown parameters | All fixture graphs |
| Unit | Constant folding: a graph of literals compiles to a shader with no texture samples | Sample count 0 |
| Property | Instance chain depth > 4 is an error; legal chains round-trip through RON | 1k random chains |
| Golden | Compiled Slang for the standard surface graph | Exact string match; diffs need human approval |
| Integration | Hot reload swaps a pipeline at a frame boundary without a device loss | 100 reloads, zero lost devices |
| Integration | Pending PSO draws the uber material and increments `mat.uber_frames` | Metric matches the forced-pending count |
| Cook | Permutation overflow fails with the axis report | Exit code ≠ 0 and the report names the module |
| Perf | Budget table | Hard limits block merge |
| Fuzz | RON graph parser | 1 CPU-hour nightly, zero panics |
| Visual | Standard materials under the three preview rigs | Golden frames, PSNR ≥ 40 dB or a waiver |

## Implementing with AI

### Task slicing (in order)

1. **P1 shader path**: Slang (or temporary WGSL) through `ShaderLibrary` and RHI. Gate: P1 ring frame.
2. **Module manifests and permutation keys**. Gate: budget overflow fails.
3. **Compiler service** with content-hash cache, out of process. Gate: second compile is a cache hit.
4. **Graph model and validator** (no codegen yet). Gate: unit tests.
5. **Codegen to Slang** for the standard surface subset. Gate: golden Slang.
6. **Instances and the parameter buffer**. Gate: edit visible next frame.
7. **PSO enumerate and prewarm**. Gate: zero uber frames after warm-up in the P3 mission.
8. **Domains** (masked, decal, terrain, particle, UI, post, volume) one task each.
9. **Layered BSDF and shading-model registration** (P5). Gate: ≤ 4 slabs after flatten; custom model shows up in the G-buffer id.
10. **Hot reload and the agent surface**.

### Invariants

1. Shipping builds do not contain a compiler.
2. A static permutation over the module budget fails the cook. Do not demote axes silently.
3. Instance edits must not produce a new `PipelineDesc` unless a static switch changed.
4. Bindless only. A non-bindless binding is `ShaderError::NonBindless`.
5. `#![forbid(unsafe_code)]` in the runtime crate.
6. Graph codegen is deterministic: same graph, same Slang bytes.

### Known traps

- Compiling on the render thread "just for this preview". Previews use the compiler service.
- Letting generated materials add static switches without a parent permutation (blows the 4,096 cap).
- Hashing only the file, not the import closure, and shipping stale bytecode.

### Human review required

Shading-model id assignments, any rise in the permutation budgets, golden Slang diffs, and taking a dependency on DXC.

## Agent surface

Registered under `mat.` with [engine-mcp](../ai-tooling/engine-mcp.md). Reads need `asset.read`
(`world.read` for `mat.pipelines` and `mat.uber_frames`), `mat.compile` and `mat.create_instance`
need `asset.write`, and `mat.set_parameter` and `mat.prewarm` need `world.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `mat.validate` | `{graph}` | `{diagnostics, cost}` | None |
| `mat.compile` | `{module, entry, permutation, target}` | `{hash, diagnostics}` | Fills the compiler cache |
| `mat.create_instance` | `{parent, overrides}` | `{asset}` | Writes an instance asset |
| `mat.set_parameter` | `{instance, name, value}` | `{ok}` | Next-frame GPU update if the instance is resident |
| `mat.pipelines` | `{material}` | `{ready, fallback, failed}` | None |
| `mat.permutation_report` | `{domain}` | `{count, budget, axes}` | None |
| `mat.prewarm` | `{instances, deadline_ms}` | `{ticket}` | Queues PSO compiles |
| `mat.uber_frames` | `{frames}` | `{count}` | None |

## Evolution path

Roadmap maturity, matching the header: PSO precompile at P3, the terrain domain at P4, layered
BSDF at P5 (v2), v3 at P7.

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1–P4 | P1 sprites and the toolchain; P2 graphs and instances; P3 PSO manifest and prewarm; P4 terrain domain | P5 city needs layered materials and character shading models |
| v2 | P5–P6 | P5 layered BSDF (≤ 4 slabs) and character shading models; P6 cost gates held at competitive budgets | Hit-lighting and the 1,000-material reload budget are required for the flagship cook |
| v3 | P7 | Hit-lighting permutation on every surface, automatic differentiation left available in Slang for inverse rendering, permutation reducer driven by bot telemetry | — |

## Risks and open questions

- **Header vs roadmap.** Resolved: the header now matches the roadmap (PSO precompile at P3, terrain domain at P4, layered BSDF at P5).
- **Slang WGSL.** v1 wgpu backend may need the `naga` fallback. Mitigation: that fallback is part of the toolchain diagram already, and a CI job compiles the standard set to all four targets.
- **DXC licence** is NCSA, not MIT/Apache. Mitigation: validator only, legal review before the binary is vendored.
- **4-bit shading models** shared with character rendering, terrain and foliage. Mitigation: the interface request above; if the field overflows, extended-buffer ids are a v3 change owned by the renderer.
  Resolution (delegated review, 2026-10-26): id 15 is the extended escape; extra data goes to REND-15.
- **Permutation telemetry** can lock out a rare but required cinematic shader. Mitigation: manifests union *recorded* keys with *enumerated* keys; the reducer only drops keys that enumeration itself marks optional.
- **Proposed:** no new module. The cook worker is a binary of `euc_shader_compiler`, already named in the header, not a separate module.
- **Open question:** should dynamic branches replace static axes by default for quality enums? Current lean: quality stays static so low-end GPUs do not pay the high path.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| MAT-D1 | Slang as the only source language from P2 | One compiler for SPIR-V, DXIL, MSL and WGSL | Hand-written WGSL forever; HLSL via DXC as the source of truth |
| MAT-D2 | Static permutations capped at 16 per module and 4,096 per surface domain | Hitch-free PSO sets at city scale | Unlimited ubershaders |
| MAT-D3 | Uber material per domain while a PSO is pending | Missing pipelines draw something instead of hitching | Stall the frame for compile |
| MAT-D4 | Instances never invent pipelines unless a declared static switch changes | Parameter edits stay on the CPU upload path | Recompile on every colour change |
| MAT-D5 | Layered BSDF flattens to ≤ 4 slabs | Bounds the G-buffer and the resolver | Unbounded shader graphs at runtime |
| MAT-D6 | Shading models are a 4-bit registered id | Character, terrain and foliage extend lighting without forking the resolver | One giant shader with a branch per feature |
| MAT-D7 | Compiler only in tools/editor; bytecode is cooked | Shipping binaries stay small and hitch-free | Runtime `slangc` on the player machine |
| MAT-D8 | Bindless-only shaders | One pipeline layout, no per-material descriptor sets | Classic binding groups |
