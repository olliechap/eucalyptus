# Materials and shaders build spec (`euc_materials`)

| | |
|---|---|
| Module spec | [rendering/materials-shaders.md](../../modules/rendering/materials-shaders.md) |
| Crates | `euc_materials` (L3); `euc_shader_compiler` is specified, not built |
| Level now | v1 with the P3 PSO manifest and prewarm |
| Next level | v1 gaps (M1), visibility-buffer resolve and domains for the 3D slice (P3a), terrain domain (P4, MAT-10, review), Slang (P4), layered BSDF (P5) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- Material graph to WGSL (naga-validated), node library for a PBR surface, errors naming node and
  pin, RON `Material`/`MaterialInstance` (four-deep chains), 256-byte parameter blocks,
  standard opaque/masked/translucent material, `MaterialFeature` into the G-buffer, permutation
  budgets, PSO manifest and `.mpso` blobs, `PsoPrewarmer`, `PsoCook`, the `euc-materials` binary,
  hot reload with last-good fallback, uber fallback while compiling, cut-out shadows from masked
  materials in lighting's shadow maps (MAT-01, done), a device-free `MaterialLibrary` and the
  `mat_*` agent tools (MAT-05, done), material occlusion in the G-buffer's albedo alpha with
  glTF occlusion maps on UV set 0 or 1 (MAT-02, done), run-time removal of materials and
  instances and per-entity tint and emissive overrides in the GPU scene (MAT-04, done). 10 of 11 settings live.
- Prewarm gate (MAT-06, done): `PrewarmGate` and the `pso_compiles` counter check that a recording
  after warm-up draws no fallback frame and compiles nothing.
- Visibility-buffer resolve (MAT-03, done): a resolve variant of every Surface material from the
  same compile, with chain-rule texture gradients, drawn over each bin's tiles by
  `MaterialFeature` when `set_resolve` is on and the visibility resources are in the graph.
- Decal and particle domains (MAT-07, done): box decals drawn by `MaterialFeature` after the
  resolve into each material's selected G-buffer channels, with a normal merge; particle
  materials drawn by their caller over registered vertex stages, with a fallback while compiling;
  two permutation budgets.
- Terrain domain (MAT-10, done): a Terrain material shades one layer of the ground at one
  point; the terrain render feature's stage, registered with the runtime as VFX registers a
  particle stage, blends a point's layers by weight, contrast and the material's `height` and
  writes the G-buffer. `standard.terrain`, the nodes `material.terrain_layer` and
  `material.terrain_layer_texture`, `terrain_draw` with `standard.terrain` while a pipeline
  compiles, and `mat.terrain_permutation_budget`.
- Card-capture variant (lighting's LGT-43, done): `ShaderVariant::CardCapture` of Surface and
  Masked graphs, a module of its own compiled only for the materials lighting's surface cache
  asks for, published as `euc_renderer::CardCaptureDraw`s; `PsoCook::set_card_capture` cooks
  its `.card` records. No existing module's hash changed.
- **Missing:** Slang and the compiler service, bindless parameters, masked materials in the
  visibility buffer, volume, post and UI
  domains (MAT-16 to MAT-18), layered BSDFs, masked surfaces in `renderer.shadow_depth`, the
  session commands of the agent surface.

## Work packages

### MAT-01 Masked shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** Shadow depth passes use the masked permutation for masked materials, so foliage and fences
cast cut-out shadows.

**Tests.** `masked_surfaces_cast_cut_out_shadows`, a numeric check accepted in place of a golden (`reviews/done-sweep/batch16-ruling-c.md` C3); `masked_shadow_pipelines_do_not_count_against_the_permutation_budget`.

**Done when.** `cargo test -p euc_materials -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** Opaque shadow cost unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-c.md` C3 (sample, passed), with its Tests line corrected and MAT-21 filed; record `reviews/done-sweep/MAT-01.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### MAT-02 Occlusion channel and second UV set

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** glTF occlusion textures and UV set 1 are used: the G-buffer gains a material AO channel
that lighting multiplies with GTAO.

**Read first.** Module spec G-buffer layout; lighting's resolve.

**Change.** A G-buffer layout change is a module spec change first (update the layout table in the
same PR, flagged for a person's review).

**Tests.** `gltf_occlusion_reaches_gbuffer`; `material_occlusion_darkens_indirect_light_with_gtao`, a
numeric ratio check accepted in place of a lighting golden with material AO (`reviews/done-sweep/batch2-ruling-b.md` B3).

**Done when.** `cargo test -p euc_materials -p euc_renderer -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** G-buffer size and bandwidth recorded in the PR.

- Person check (delegated, Decision Maker, 2026-11-20): G-buffer layout table in materials-shaders.md:34-38 approved: no new target, still 32 B a pixel; occlusion in albedo alpha.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-b.md` B3; record `reviews/done-sweep/MAT-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MAT-04 Run-time removal and per-entity overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** Materials and instances can be removed at run time (their parameter blocks and bind groups
freed), and an entity can override a few parameters (tint, emissive) in the GPU scene without its
own instance.

**Tests.** `removed_instance_frees_block`, `override_changes_one_entity_only`.

**Done when.** `cargo test -p euc_materials -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.** No use-after-free of bind groups (deferred destruction).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-c.md` C4 (class C read); record `reviews/done-sweep/MAT-04.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### MAT-05 Material agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** `mat.*` tools: list materials and instances, read and set parameters, compile a graph and
return errors by node and pin, report permutation counts.

**Tests.** Contract tests per tool.

**Done when.** `cargo test -p euc_materials -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Writes need the asset write permission.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-c.md` C1 (sample, passed; class C); record `reviews/done-sweep/MAT-05.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### MAT-03 Visibility-buffer classify and resolve

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | — | done |

**Goal.** Each material compiles a resolve shader that reads the visibility buffer's ids,
reconstructs attributes and derivatives, and writes the G-buffer, for REND-06's bins.

**Read first.** Module spec visibility-buffer section; REND-06's goal.

**Tests.** Resolve output matches `MaterialFeature`'s G-buffer within tolerance on the shared test
scene.

**Done when.** `cargo test -p euc_materials`; `cargo run -p xtask -- ci`.

**Review.** One code path generates both the raster and resolve variants from the graph.

**Built.** `compile()` takes a `ShaderVariant`; `Resolve` (Surface only) shares the raster's
`evaluate_material` text and changes only the template, `textureSampleGrad` with chain-rule
gradients (a zero gradient and a warning for dependent reads and custom code) and the entries.
The resolve is a fragment shader over the bin's 8 × 8 tile quads (`draw_indirect`), because
WebGPU cannot write the G-buffer's sRGB and `Rg16Float` targets from compute. The contract
(`euc_renderer::vis`, `VIS_FETCH_WGSL`, `VIS_RESOLVE_WGSL`, the CPU twin `vis::barycentrics`)
and the shared test scene (`test-scene` feature) are in the renderer. `MaterialRuntime::set_resolve`,
`MATERIAL_FLAG_RESOLVED` and `MATERIAL_FLAG_TWO_SIDED`, resolve records in the manifest and
`PsoCook::set_resolve`; masked and pending materials stay on the raster. The id raster and
classification are REND-06's; `tests/visbuffer.rs` uses a test-only id raster. The fragment
resolve is the only v1 path (ratified in `reviews/mat03-mat07-mirrored-decisions.md`). The
reference's implicit-LOD derivatives may be taken once per 2 × 2 quad, which every API allows, so
the derivative test checks its ceilings at each quad's top-left pixel, where coarse and fine
derivatives are the forward difference, and at every pixel that the reference's LOD lies within
the resolve's range over its quad.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/conformance-ruling-1.md` C13 to C16; conformance record `reviews/done-sweep/MAT-03.md` against `reviews/mat03-visbuffer-resolve.md` and section 1 of `reviews/mat03-mat07-mirrored-decisions.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

`VisCluster::to_words` keeps the visible list's 28-bit slot (slots stay below `r.max_instances`
≤ 16,000,000); a `debug_assert!` on the slot and triangle ranges, as `encode_vis_id` has, is to be
added when `vis.rs` is next changed (`reviews/done-sweep/conformance-ruling-1.md` C14).

### MAT-06 Prewarm gate on the 3D slice

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | RHI-05 | done |

**Goal.** Zero uber-fallback frames after warm-up in the P3a game, checked by a test that plays a
recording and counts fallback draws.

**Tests.** `no_fallback_frames_after_warmup` on a headless recording.

**Done when.** `cargo test -p euc_materials`; `cargo run -p xtask -- ci`.

**Review.** The game's materials are in its PSO payload.

**Built.** `PrewarmGate` counts a recording frame by frame from `MaterialCounters`: draws by the
default material, particle draws with the fallback and decals skipped while compiling, plus
`pso_compiles`, a new counter of pipelines the runtime asked for that the RHI cache had not
compiled or started (also the feature's `pso.compiles` counter). `passed()` means no fallback draw
and no compile. The game is in its own repository, so `tests/prewarm_gate.rs` stands in for its
level with generated content: six materials (opaque, masked, translucent, a two-switch surface, a
decal, a particle material on a stage) and two-sided culls, cooked with `PsoCook` and no device,
prewarmed on a fresh device with `PsoPrewarmer`, then a 96-frame headless recording that spawns
props as the camera moves, adds two decals, draws particles, and removes and respawns a prop.
`no_fallback_frames_after_warmup` passes with 856 own-pipeline draws, no fallback and no compile.
The same recording without the warm-up compiles 39 pipelines and falls back on every frame
(`the_gate_sees_a_level_that_was_not_warmed`). A payload cooked without the switched material
compiles exactly its 16 pipelines from its first prop's frame
(`a_payload_missing_a_material_fails_the_gate`). The engine needed no other change: a pipeline
the warm-up compiled is a cache hit when `add_instance` asks for it, so the instance binds before
the frame's scene upload. A game runs the same gate on its own recording and payload; that check
is its review item.

Still open:
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-22): MAT-06: in a game's own repository, run `PrewarmGate` over a headless recording of its level with the PSO payload its package carries; record zero fallback draws and zero compiles after warm-up, with the game and its commit.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-b.md` B4 (sample, passed), with the game-side gate run carried to VER-23; record `reviews/done-sweep/MAT-06.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### MAT-07 Decal and particle domains

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | — | done |

**Goal.** Decal (deferred, writes selected G-buffer channels) and particle (lit or unlit, soft)
domains, which VFX's decals and lit particles use.

**Tests.** A golden per domain; `decal_writes_only_selected_channels`.

**Done when.** `cargo test -p euc_materials -p euc_vfx`; `cargo run -p xtask -- ci`.

**Review.** Permutation budgets updated in the settings file.

**Built.** Decal and Particle are Raster-only domains. `MATERIAL_COMMON_WGSL` keeps what every
domain shares and `MATERIAL_GBUFFER_WGSL` the G-buffer write; `DECAL_TEMPLATE_WGSL`,
`DECAL_MERGE_WGSL`, `FORWARD_WGSL` and `PARTICLE_TEMPLATE_WGSL` are the new templates. Decals:
`DecalDesc` and the `Decals` table, records rebased to the scene origin and uploaded in coalesced
ranges, runs ordered by sort, material and age, `materials.decal` then `materials.decal_copy` and
`materials.decal_merge` after `materials.gbuffer`, write masks from `DecalChannels`, receiver
flags from the renderer (`FLAG_NO_DECALS`, `MATERIAL_FLAG_NO_DECALS`,
`MATERIAL_FLAG_NO_DECAL_NORMALS`), pending and invalid decals counted and skipped. Particles:
`ParticleVertexStage` and `add_particle_stage`, one pipeline per module and stage,
`particle_draw` with the `standard.particle` fallback, lighting and blend in the block header.
Nodes `material.vertex_color` and `material.particle_data`; settings
`mat.decal_permutation_budget` and `mat.particle_permutation_budget`, which the cook reads. The
decal golden's camera is closer than the design's, which covered too few pixels at 64 × 64, and
`decals_apply_after_the_resolve` centres its decal on Bender for the same reason; no tolerance
changed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/conformance-ruling-4.md` N6 to N8, with MAT-19 filed; conformance record `reviews/done-sweep/MAT-07.md` against `reviews/mat07-decal-particle-domains.md`, `reviews/mat07-addendum-after-mat03.md` and `reviews/mat03-mat07-mirrored-decisions.md` §2, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MAT-08 Bindless parameters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-12e | todo |

**Scope.** Parameters and textures through the bindless heap, ending one bind group per instance.

**Spec.** Still to do; Evolution path v1.

### MAT-09 Slang and the compiler service

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | MAT-08 | todo |

**Scope.** `euc_shader_compiler` with Slang codegen, an out-of-process content-hash cache, SPIR-V,
DXIL and MetalLib targets. Check Slang's licence before adding it.

**Spec.** Task slicing steps 3 and 5.

### MAT-10 Terrain domain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | MAT-07, TERR-04, TERR-05 | done |

**Goal.** The ground is drawn by a material. A Terrain-domain graph says how one layer of a
world's terrain looks at one point; the terrain render feature blends the layers that have weight
there and writes the G-buffer. A world layer can have a colour map, a normal map and a surface
map, so TERR-05's painted layers show textures.

This WP was "Terrain, volume, post and UI domains". It keeps the terrain domain, which TERR-05
waits on. The other three are MAT-16 (volume), MAT-17 (post-process) and MAT-18 (UI): each has a
different caller and pass, and is reviewed on its own.

**Read first.** Module spec: What to build items 15, 18 and 19, "Permutations", the PSO
section, Standard materials, and the Done paragraphs for the decal and particle domains (the
particle domain is the pattern: a caller's stage, one pipeline per module and stage, a fallback
while compiling). Terrain's module spec: What to build item 4, the API sketch (Layers),
TERRAIN-D3. `euc_materials/src/particle.rs`, `compile.rs` (the resolve variant's explicit
gradients), `shader.rs`, and the particle parts of `runtime.rs`. `euc_terrain_render/src/
feature.rs`, `shader.rs` and `layers.rs` as TERR-05 left them.

**Change.**
- `euc_materials`: `src/terrain.rs` (new: `TerrainStage`, `TerrainStageId`, `TerrainDraw`,
  `terrain_module`, the CPU twin); `graph.rs` (`Terrain` built and drawn, `is_staged`,
  `TerrainMap`, the two nodes, the `height` output); `compile.rs` (the terrain function, explicit
  gradients); `shader.rs` (`TERRAIN_TEMPLATE_WGSL`, `terrain_pipeline`, `height` in
  `MaterialOutput`); `material.rs` (`standard_terrain_material`); `runtime.rs` (stages, draws,
  the manifest and `PsoCook`); `settings.rs`, `library.rs`, `pso.rs`, `feature.rs` (budget,
  report, gate and counters).
- `euc_terrain_render`: depends on `euc_materials`; `src/maps.rs` (new: a layer's maps and their
  levels); `shader.rs` split into the tiles and the surface, the surface written against the
  domain's contract; `feature.rs` (the stage, the layer maps, `TerrainSurface`, the material);
  `layers.rs` (the blend is the domain's twin); `tests/gpu.rs`.
- `engine/layers.ron`: the peer edge `("euc_terrain_render", "euc_materials")`.
- `materials-shaders.settings.ron`: `mat.terrain_permutation_budget`. `terrain-foliage.settings.ron`:
  `terrain.layer_map_size`.

**API.**

```rust
// euc_materials
pub enum TerrainMap { BaseColor, Normal, Surface }
// NodeOp gains TerrainLayer (outputs color, roughness, uv, weight) and
// TerrainLayerTexture { map: TerrainMap } (input uv, outputs rgba, rgb, r, g, b, a).
// The output node gains `height`. MaterialDomain gains is_staged().
pub const STANDARD_TERRAIN: &str = "standard.terrain";
pub fn standard_terrain_material() -> Material;
pub const TERRAIN_TEMPLATE_WGSL: &str;

pub struct TerrainStage {
    pub name: String,
    pub wgsl: String,
    pub vertex_entry: String,
    pub fragment_entry: String,
    pub layout: BindGroupLayoutDesc,         // group 1
    pub layers_layout: BindGroupLayoutDesc,  // group 2
    pub topology: PrimitiveTopology,
    pub vertex_buffers: Vec<VertexBufferLayout>,
}
pub struct TerrainStageId(pub u32);
pub struct TerrainDraw { pub pipeline: PipelineHandle, pub bind_group: BindGroup, pub fallback: bool }
pub fn terrain_module(compiled: &CompiledGraph, stage: &TerrainStage) -> (String, ContentHash);
pub fn terrain_pipeline(label: &str, compiled: &CompiledGraph, stage: &TerrainStage,
    scene: &SceneLayouts) -> PsoRecord;
pub mod terrain::twin { Surface, share, blend, world_normal, the constants }

impl MaterialRuntime {
    pub fn add_terrain_stage(&mut self, stage: TerrainStage) -> Result<TerrainStageId, MaterialError>;
    pub fn terrain_stage(&self, name: &str) -> Option<TerrainStageId>;
    pub fn terrain_draw(&mut self, material: Option<MaterialId>, stage: TerrainStageId)
        -> Option<TerrainDraw>;
}
impl PsoCook { pub fn add_terrain_stage(&mut self, stage: TerrainStage) -> Result<(), MaterialError>; }
// MaterialCounters gains terrain_stages, terrain_fallback; MaterialSettings and
// PermutationReport gain the terrain budget.

// euc_terrain_render
pub const TERRAIN_STAGE: &str = "cdlod";
pub const GROUND_WRAP_M: f64 = 1024.0;
pub fn terrain_stage() -> TerrainStage;
pub struct TerrainLayerMaps<'a> { pub size: u32, pub base_color: Option<&'a [u8]>,
    pub normal: Option<&'a [u8]>, pub surface: Option<&'a [u8]> }
pub enum TerrainMapError { BadSize { size: u32, pool: u32 }, BadLength { map: &'static str, bytes: usize }, PoolFull }
pub struct TerrainSurface;  // Clone: a handle on a feature's material and layer maps
impl TerrainSurface {
    pub fn set_material(&self, material: Option<MaterialId>);
    pub fn material(&self) -> Option<MaterialId>;
    pub fn set_layer_maps(&self, layer: TerrainLayerId, maps: &TerrainLayerMaps<'_>) -> Result<(), TerrainMapError>;
    pub fn clear_layer_maps(&self, layer: TerrainLayerId);
    pub fn layers_with_maps(&self) -> usize;
}
impl TerrainFeature {
    pub fn new(runtime: SharedRuntime, config: TerrainRenderConfig) -> TerrainFeature;  // was new(config)
    pub fn surface(&self) -> TerrainSurface;
    // and the same four calls as TerrainSurface
}
// TerrainRenderConfig gains layer_map_size.
```

**Steps.**
1. **What a Terrain graph is.** It shades one layer at one point: `evaluate_material(s, layer)`.
   The `material.terrain_layer` node gives the layer's table colour, roughness, tiled uv and
   painted weight; `material.terrain_layer_texture` reads one of its three maps. The outputs
   read are base colour, normal (tangent space), roughness, metallic, occlusion and `height`.
   One material shades every layer of a terrain; layers differ by their table row and maps.
2. **Explicit gradients.** A stage calls the material inside a loop over layers, where a
   shader may not take screen derivatives. Terrain modules sample as the resolve variant does:
   `textureSampleGrad` with gradients carried through the graph by the chain rule from the
   one-pixel differences the stage supplies.
3. **The template and its twin.** `mat_terrain_layer` (the material's answer, clamped),
   `mat_terrain_share`, `mat_terrain_add`, `mat_terrain_finish`, `mat_terrain_normal` and
   `mat_terrain_gbuffer`. A layer's share is `weight^(1 + 8 × contrast) × 2^(16 × contrast ×
   (height − 0.5))`: without contrast it is the weight, and at the middle height it is TERR-05's
   blend, so plain layers draw as they did.
4. **The stage.** As for particles: a caller registers WGSL that owns groups 1 and 2 and both
   entries and defines `terrain_layer_texel`; every Terrain module gets one pipeline for each
   stage; `standard.terrain` is compiled for the stage when it is registered, blocking, and
   draws while a material's own pipeline compiles (`mat.uber_fallback`) and when no material is
   named. The manifest and `PsoCook` hold the same records.
5. **The terrain feature.** Its shader becomes the stage. Each world layer's maps live in three
   array textures (colour sRGB, normal, surface), one array layer a world layer, with every
   level made on the CPU; a layer without a map reads the map's neutral value without a
   sample. The layer table gains a row. The depth-only pipeline stays the feature's own.
6. **Budget and counters.** `mat.terrain_permutation_budget` (permutations times stages), the
   report, the prewarm gate and the feature's counters.

**Tests.** `euc_materials`, in `compile.rs`:
`the_standard_terrain_material_compiles_to_a_layer_function`,
`terrain_modules_take_no_implicit_derivative`,
`terrain_nodes_are_refused_outside_the_terrain_domain`,
`terrain_reads_height_and_other_domains_warn_on_it`,
`a_terrain_sample_through_an_underived_node_warns_and_takes_the_finest_mip`,
`terrain_has_no_resolve_and_the_catalogue_lists_its_nodes`. In `terrain.rs`:
`a_stage_is_checked_before_anything_compiles`, `the_twin_constants_match_the_template`,
`a_share_is_the_weight_until_contrast_brings_in_power_and_height`,
`a_blend_is_the_average_by_share_and_height_picks_the_winner`,
`the_tangent_frame_lies_east_and_north_on_the_ground`. In `runtime.rs`:
`terrain_permutations_count_once_a_stage_against_their_budget`. In `pso.rs`:
`the_prewarm_gate_counts_a_terrain_fallback`. `euc_terrain_render`, in `maps.rs`:
`maps_are_checked_for_size_and_length`,
`the_levels_go_down_to_one_texel_and_average_what_is_above`, `colour_is_averaged_as_light`.
In `feature.rs`: `layer_maps_take_a_place_in_the_pool_and_reach_the_table`,
`the_stage_meets_the_terrain_domains_contract`, and the layer table and settings tests cover
the new row and key. In `tests/gpu.rs` (on an adapter):
`a_layers_colour_map_shows_on_the_ground_where_its_tiling_puts_it`,
`a_height_map_decides_a_blend_between_layers_with_contrast` (albedo, occlusion, roughness and
metallic against the twin), `a_normal_map_tilts_the_grounds_normal_east_and_north`,
`a_terrain_material_of_ones_own_draws_the_ground_and_the_cook_has_its_pipeline` and
`the_ground_is_standard_terrain_while_its_material_compiles`. TERR-05's seven GPU tests pass
unchanged through `standard.terrain`.

**Settings.** `mat.terrain_permutation_budget` (Int 4 to 64, default 64, Project, live).
`terrain.layer_map_size` (Int 64 to 2048, default 512, Game, restart, live).

**Done when.** `cargo test -p euc_materials -p euc_terrain_render` and `cargo run -p xtask --
ci` pass, with the GPU tests run on an adapter.

**Review.** The WGSL template and `terrain::twin` are the same sums. A Terrain module holds no
implicit derivative. The cook's manifest equals the runtime's with a stage registered. Plain
layers draw exactly as TERR-05 drew them. `MaterialOutput` gained a field, so every material
module's text and hash changed: a PSO payload cooked before this WP is cooked again.

**Built (review).** As above. Provisional on: TERR-05 (review). Choices the module specs leave open or that differ from their text, made here and for
a person to confirm:
- **One terrain material shades every layer.** Terrain's spec gives each `TerrainLayer` a
  material reference; materials' spec calls the standard terrain material "terrain layer
  blend". Here a Terrain graph is one layer's surface, and a terrain is drawn with one such
  material: layers differ by their row of the table and their maps. A material for each layer
  needs every layer's code and textures in one module, which wants bindless textures (MAT-08)
  and module linking (MAT-09). The graph's contract (one layer in, one surface out) is the one
  that design needs too, so a later WP can give layers their own graphs without changing what
  a Terrain graph is.
- **The stage owns the blend loop; the material owns the sums.** The terrain feature knows
  tiles, weights and the layer table, so its fragment walks the layer slots. The share, the
  accumulation, the tangent frame and the G-buffer write are the template's, with one CPU twin.
- **Height counts only with contrast.** A layer's `height` output scales its share by `2^(16 ×
  contrast × (height − 0.5))`. With no contrast a layer blends by weight alone, and at height
  0.5 the blend is TERR-05's weight power, which stays.
- **Maps are three fixed kinds in array textures the terrain feature owns**, not parameters of
  the material: colour (sRGB), normal, and a surface map with occlusion, roughness, metallic
  and height in its four channels. One array layer a world layer, all at
  `terrain.layer_map_size`, uncompressed RGBA8. At the default 512 the three arrays are 64 MB
  once any layer has a map; until then they are one texel. A layer's maps are given as texels
  through `TerrainSurface`; a `TerrainLayer` still has no asset reference.
- **`TerrainFeature::new` takes the material runtime.** The feature has no pipeline of its own
  for the G-buffer any more; with no material named it draws `standard.terrain`.
- **A terrain material's `s.uv` is the ground in metres, wrapped every 1,024 m**, so it stays
  exact far from the origin; its differences are exact across the wrap. A layer's uv is placed
  from the window's anchor in the world's precision, so maps do not swim as the window moves.
- **`MaterialOutput` gained `height`** for every domain (other domains warn when it is
  connected). Every module's hash changed.
- **Terrain materials are not checked against the surface cost limits**
  (`mat.cost_samples_max`, `mat.cost_alu_max`): a terrain pixel runs the material up to eight
  times, and its budget wants its own numbers.
- **The `mat_*` tools are unchanged.** `MaterialLibrary::permutation_report` has the terrain
  count and budget; `mat_permutation_report`'s schema does not carry them yet.

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): run cargo test -p euc_terrain_render --test gpu on real GPU hardware; here it ran on lavapipe only. The tests compare numbers, and no golden image was added.
- Carried to TERR-15 (delegated review, Decision Maker, 2026-11-20): golden views of textured terrain under lighting (goldens is a protected area), with TERR-04's and TERR-05's.
- Person check (delegated, Decision Maker, 2026-11-20): the layers.ron peer edge ("euc_terrain_render", "euc_materials"): met, reviews/done-sweep/batch8-ruling-b.md B6.
- Person check (delegated, Decision Maker, 2026-11-20): one terrain material for all layers as v1: met, reviews/done-sweep/batch8-ruling-b.md B6 item 4 (a); a material for each layer is MAT-20.
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-20): confirm the share formula (TERRAIN_CONTRAST_POWER 8, TERRAIN_HEIGHT_POWER 16) by eye on real content, in a game whose terrain has painted layers with layer maps and contrast.
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): measure terrain.draw on the reference GPU with eight textured layers in view against its budget; a software adapter cannot.
- Compressed layer maps (BC7, BC5), maps from texture assets, and a layer's maps by asset
  reference on `TerrainLayer`; a material for each layer; triplanar projection on steep ground;
  a terrain entry in `mat_permutation_report` (MAT-20). Wetness and snow in the terrain domain
  are ENV-09's; the virtual texture composing these materials into pages is TERR-06's.
- The agent board was not updated: the `eucalyptus` MCP server does not connect in the build
  container.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch8-ruling-b.md` B6, cleared by `reviews/done-sweep/batch23-ruling-a.md` Part 2 (TERR-04 and TERR-05 are done; no terrain code has changed since 9c05445d); record `reviews/done-sweep/MAT-10.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### MAT-16 Volume domain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MAT-07 | done |

**Goal.** Fog, smoke and clouds can be authored as materials. A Volume-domain graph says what
the medium is at one point in space: how dense it is, what colour it scatters, what light it
gives off. A caller's compute stage (environment's froxel inject and cloud march, ENV-05 and
later) evaluates it at the points it needs and integrates the answers. Environment's
volumetric fog is not built yet, so this WP defines the domain, its stage, its template and its
CPU twin, and tests them on numbers through a stage of its own; the consumer comes later. Split
from MAT-10.

**Read first.** Module spec: What to build items 15 and 18, "Permutations", the PSO section,
Standard materials, the Integration points row for environment, and the Done paragraphs for the
terrain and post-process domains (the terrain domain is the pattern: a caller's stage, a
pipeline per module and stage, a standard material while compiling). Environment's module spec:
Volumetric fog (inject, light, integrate) and Volumetric clouds. `euc_materials/src/terrain.rs`,
the terrain parts of `runtime.rs`, `compile.rs` (explicit gradients) and `shader.rs`.

**Change.**
- `euc_materials`: `src/volume.rs` (new: `VolumeStage`, `VolumeStageId`, `VolumeDispatch`,
  `volume_module`, the CPU twin); `graph.rs` (`Volume` built and staged; the output node gains
  `density`); `compile.rs` (the module: explicit samples at the finest level, the outputs read);
  `shader.rs` (`VOLUME_TEMPLATE_WGSL`, `volume_pipeline`, `density` in `MaterialOutput`);
  `material.rs` (`standard_volume_material`); `runtime.rs` (stages, dispatches, the manifest and
  `PsoCook`); `settings.rs`, `library.rs`, `pso.rs`, `feature.rs` (budget, report, gate and
  counters); `tests/volume.rs`.
- `materials-shaders.settings.ron`: `mat.volume_permutation_budget`.

**API.**

```rust
// euc_materials
// The output node gains `density` (extinction per metre, Volume only). MaterialDomain::Volume
// is built and staged.
pub const STANDARD_VOLUME: &str = "standard.volume";
pub fn standard_volume_material() -> Material;
pub const VOLUME_TEMPLATE_WGSL: &str;

pub struct VolumeStage {
    pub name: String,
    pub wgsl: String,          // groups 1 and 2 and a @compute entry
    pub entry: String,
    pub layout: BindGroupLayoutDesc,         // group 1
    pub inputs_layout: BindGroupLayoutDesc,  // group 2
}
pub struct VolumeStageId(pub u32);
pub struct VolumeDispatch { pub pipeline: PipelineHandle, pub bind_group: BindGroup, pub fallback: bool }
pub fn volume_module(compiled: &CompiledGraph, stage: &VolumeStage) -> (String, ContentHash);
pub fn volume_pipeline(label: &str, compiled: &CompiledGraph, stage: &VolumeStage,
    scene: &SceneLayouts) -> PsoRecord;
pub mod volume::twin { Medium, sample, transmittance, Integration }

impl MaterialRuntime {
    pub fn add_volume_stage(&mut self, stage: VolumeStage) -> Result<VolumeStageId, MaterialError>;
    pub fn volume_stage(&self, name: &str) -> Option<VolumeStageId>;
    pub fn volume_dispatch(&mut self, material: Option<MaterialId>, stage: VolumeStageId)
        -> Option<VolumeDispatch>;
}
impl PsoCook { pub fn add_volume_stage(&mut self, stage: VolumeStage) -> Result<(), MaterialError>; }
// MaterialCounters gains volume_stages, volume_fallback; settings and the report gain the
// volume budget.
```

**Steps.**
1. **What a Volume graph is.** It says what the medium is at one point:
   `mat_volume_medium(world, time)` fills the surface (`material.world_position` the point in
   the view's world space, `material.time`, `material.tex_coord` the point's x and z) and calls
   the material. The outputs read are `density` (extinction per metre), `base_color` (the
   single-scattering albedo) and `emissive` (radiance given off per metre). `density` is a new
   output pin; other domains warn when it is connected.
2. **No derivatives.** A stage is a compute shader: every sample is at the finest level
   (`textureSampleLevel(.., 0.0)`), as no screen difference exists.
3. **The template and its twin.** `mat_volume_medium` (the material's answer, clamped:
   density at least 0, albedo 0 to 1, emission at least 0), `mat_volume_transmittance(density,
   step)` = `exp(-density × step)`, and `mat_volume_add` / `MatVolumeIntegration`: a front-to-back
   march that adds each step's in-scattered and emitted light, integrated exactly over the step
   (`(S - S × T) / density`), and multiplies the transmittance. `volume::twin` is the same sums.
4. **The stage.** As for terrain: a caller registers WGSL that owns groups 1 and 2 and a
   `@compute` entry; every Volume module gets one compute pipeline for each stage;
   `standard.volume` (a uniform grey medium from its parameters) is compiled for the stage when
   it is registered, blocking, and dispatches while a material's own pipeline compiles. The
   manifest and `PsoCook` hold the same records.
5. **Budget and counters.** `mat.volume_permutation_budget` (permutations times stages, Int 4
   to 64, default 32), the report, the prewarm gate and the feature's counters.

**Tests.** `euc_materials`, in `compile.rs`: `the_standard_volume_material_compiles_to_a_medium`,
`volume_reads_density_albedo_and_emission_and_other_domains_warn_on_density`,
`volume_modules_take_no_derivative`. In `volume.rs`: `a_stage_is_checked_before_anything_compiles`,
`the_twin_constants_match_the_template`, `a_medium_is_clamped_into_range`,
`transmittance_falls_off_with_density_and_distance`,
`a_march_matches_the_closed_form_of_a_uniform_medium`. In `runtime.rs`:
`volume_permutations_count_once_a_stage_against_their_budget`. In `pso.rs`:
`the_prewarm_gate_counts_a_volume_fallback`. In `tests/volume.rs` (on an adapter, with a test
stage that evaluates a material at a row of points and marches a ray):
`a_volume_material_matches_the_twin_at_points_and_along_a_march` and
`standard_volume_dispatches_for_no_material_and_for_one_that_fails`.

**Settings.** `mat.volume_permutation_budget` (Int 4 to 64, default 32, Project, live).

**Done when.** `cargo test -p euc_materials` and `cargo run -p xtask -- ci` pass, with the GPU
tests run on an adapter.

**Review.** The WGSL template and `volume::twin` are the same sums. A Volume module holds no
derivative. The cook's manifest equals the runtime's with a stage registered.
`MaterialOutput` gains `density`, so every material module's text and hash change: a PSO payload
cooked before this WP is cooked again.

**Built (review).** As above. Provisional on: MAT-17 and MAT-18 (review), whose changes this
extends. Choices the module specs leave open or that differ from their text, made here and for a
person to confirm:
- **A Volume graph is one point of a medium; the caller owns the march.** Environment's froxel
  inject, its cloud march and a smoke volume each walk space differently, so the domain gives
  them the medium (`mat_volume_medium`) and the integration step (`mat_volume_add`), not a
  march. The stage is a compute shader the caller registers, as terrain's stage is a raster one.
- **`density` is a new output pin**, extinction per metre, rather than `opacity` read as a
  density: the name says what it is to authors and agents. `base_color` is the
  single-scattering albedo and `emissive` the light given off per metre, as other engines read
  them. `MaterialOutput` gained `density`, so **every material module's text and hash changed:
  a PSO payload cooked before this WP must be cooked again.**
- **One extinction for all channels.** Coloured extinction (a `vec3` density) is not built; the
  albedo colours the scattered light.
- **The integration is exact for a medium constant over a step**: the source
  `albedo × density × light + emission` integrated against the step's transmittance,
  `(S − S × T) / density`, and `S × step` where the medium is thinner than 1e-6 per metre. A
  uniform medium marched in any number of steps gives the closed form.
- **Samples take the finest level** (`textureSampleLevel(.., 0.0)`): a compute stage has no
  screen differences. The surface's differences are zero. Textures are 2D only; a 3D noise
  texture parameter waits for 3D texture parameters.
- **`material.tex_coord` is the point's x and z** in the view's world space, so a 2D noise or
  coverage map can be laid over the ground without a node of its own.
- **A volume module's group 3 is visible to every stage** (`volume_material_layout_desc`), so
  the compute stage can read it; no other domain's layouts or records changed.
- **`standard.volume` dispatches while a material compiles or after it failed**, as
  `standard.terrain` draws (MAT-D3), and for no material at all: a uniform grey medium, density
  0.02 per metre.
- **Not checked against the surface cost limits**, as terrain and post materials are not.

Still open:
- The consumer: environment's volumetric fog (ENV-05) and clouds register stages and dispatch
  volume materials; nothing in the engine does yet. Its froxel layout, lighting and temporal
  blend are environment's.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-B.md P-MAT-16. Run `cargo test -p euc_materials --test volume` on real GPU hardware; here it ran
  on lavapipe only.
- Coloured extinction; 3D texture parameters for noise; a phase function in the domain (the
  caller's light term carries it now); `mat_permutation_report`'s volume count.
- The agent board was not updated: the `eucalyptus` MCP server does not connect in the build
  container.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #612 retro-reviewed and clear (`reviews/done-sweep/retro-MAT-16.md`); carry: a real GPU run to VER-20; record `reviews/done-sweep/MAT-16.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### MAT-17 Post-process domain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MAT-07 | done |

**Goal.** A material can be a screen effect. A PostProcess-domain graph says what one pixel of
the view becomes, from the scene's colour and depth there and around it; post draws the effects
a view's stack names, in order, over its HDR image before the exposure and the grade, each at
the weight its post volumes give it. Split from MAT-10.

**Read first.** Module spec: What to build items 15 and 18, "Permutations", the PSO section,
Standard materials, the Integration points row for post-upscaling, and the Done paragraphs for
the decal and particle domains (the decal domain is the pattern: one pipeline a module, no
caller WGSL). Post's module spec: the pass order, `PostVolume`, and POST-09's Built paragraph
(how a view's stack is blended). `euc_materials/src/shader.rs` (`DECAL_TEMPLATE_WGSL`,
`decal_pipeline`), `compile.rs` (module assembly, `domain_reads`), the decal parts of
`runtime.rs`; `euc_post/src/feature.rs` (`build`, from the bloom composite to the tonemap),
`stack.rs`, `volume.rs`.

**Change.**
- `euc_materials`: `src/post.rs` (new: `PostDraw`, the group 1 and group 2 layouts, the
  frame block, the CPU twin); `graph.rs` (`PostProcess` built and caller-drawn, the nodes
  `material.scene_color`, `material.scene_depth` and `material.screen`); `compile.rs` (the
  nodes, the module, the outputs read); `shader.rs` (`POST_TEMPLATE_WGSL`, `post_pipeline`);
  `material.rs` (`standard_post_material`); `runtime.rs` (one pipeline a module,
  `post_draw`, the manifest and `PsoCook`); `settings.rs`, `library.rs`, `pso.rs`,
  `feature.rs` (budget, report, gate and counters).
- `euc_post`: depends on `euc_materials`; `stack.rs` (`PostStack::materials`, `PostMaterial`);
  `volume.rs` (`PostOverrides::materials` and their blend); `feature.rs`
  (`PostFeature::with_materials`, one pass a material).
- `engine/layers.ron`: the peer edge `("euc_post", "euc_materials")`.
- `materials-shaders.settings.ron`: `mat.post_permutation_budget`.

**API.**

```rust
// euc_materials
// NodeOp gains SceneColor (input uv, outputs rgba, rgb, r, g, b, a), SceneDepth (input uv,
// outputs linear, raw) and Screen (outputs size, texel): PostProcess only.
// MaterialDomain gains is_caller_drawn(): Particle, Terrain and PostProcess.
pub const STANDARD_POST: &str = "standard.post";
pub fn standard_post_material() -> Material;
pub const POST_TEMPLATE_WGSL: &str;
pub const VS_POST: &str = "vs_material_post";
pub const FS_POST: &str = "fs_material_post";
pub const POST_FORMAT: Format = Format::Rgba16Float;

pub mod post {
    pub fn post_inputs_layout_desc() -> BindGroupLayoutDesc;   // group 1: colour, depth, sampler
    pub fn post_frame_layout_desc() -> BindGroupLayoutDesc;    // group 2: the frame block
    pub const POST_FRAME_BYTES: u64 = 16;
    pub fn post_frame_bytes(weight: f32) -> [u8; 16];
    pub struct PostDraw { pub pipeline: PipelineHandle, pub bind_group: BindGroup }
    pub mod twin { blend, SKY_DEPTH_M }
}
pub fn post_pipeline(label: &str, compiled: &CompiledGraph, scene: &SceneLayouts) -> PsoRecord;

impl MaterialRuntime {
    /// The pipeline and group 3 of a PostProcess instance this frame, or None while it
    /// compiles, when it failed, or when the id names no PostProcess instance.
    pub fn post_draw(&mut self, material: MaterialId) -> Option<PostDraw>;
}
// MaterialCounters gains post_drawn, post_pending; MaterialSettings and PermutationReport
// gain the post budget.

// euc_post
pub struct PostMaterial { pub material: MaterialId, pub weight: f32 }
// PostStack gains materials: Vec<PostMaterial> (drawn in order); PostOverrides gains
// materials: Option<Vec<PostMaterial>>.
pub const MAX_POST_MATERIALS: usize = 8;
impl PostFeature { pub fn with_materials(runtime: SharedRuntime) -> PostFeature; }
```

**Steps.**
1. **What a PostProcess graph is.** It says what one pixel of the view becomes.
   `material.tex_coord` is the pixel's place on the screen (0 to 1, top left at 0);
   `material.scene_color` reads the view's HDR there or at another uv, with no filtering
   between levels; `material.scene_depth` reads the opaque scene's depth (`linear`, metres
   along the view, or `raw`, the device value); `material.screen` gives the size in pixels and
   one pixel in uv. `material.world_position` is the point the depth puts there and
   `material.view_direction` the way back to the camera. The outputs read are `emissive` (the
   new colour, linear, scene-referred) and `opacity` (how much of it replaces the scene).
2. **The template and its twin.** `vs_material_post` draws one triangle over the target;
   `fs_material_post` fills the surface, calls the material and writes `mat_post_blend(scene,
   emissive, opacity, weight)`: `mix(scene, max(emissive, 0), saturate(opacity) ×
   saturate(weight))`, the scene's alpha kept. Where the depth is the sky, the point is
   `SKY_DEPTH_M` along the view ray. `post::twin` is the same sums.
3. **Pipelines.** One pipeline a PostProcess module, `materials.<m>.post`: no vertex buffers,
   no depth, one `Rgba16Float` target with no blend. Groups: the view, the inputs (group 1),
   the frame block (group 2), the material (group 3). The module binds once its pipeline is
   ready, as a decal's does.
4. **No pass-through draw while compiling.** `standard.post` is the domain's standard
   material and is cooked like any other, but a post material still compiling is skipped and
   counted (`post_pending`): the image without the effect is what a pass-through draws, for a
   full-screen pass. The prewarm gate counts a pending post material as a fallback frame.
5. **Post.** `PostStack::materials` names the materials a view draws, each at a weight. Post
   volumes blend them as they blend the rest (POST-09): a volume's materials fade in from
   nothing by its weight, and a material already on the stack moves to the volume's weight.
   The base stack's, then the volumes' by rising priority, keep their order; at most
   `MAX_POST_MATERIALS` are drawn. `PostFeature::with_materials` draws each with weight above
   zero as its own pass, `post.material.<i>`, after the lens effects and before the LUT and
   the tonemap, at the output size; the capture stage `PreGrade` sees them. Without
   `with_materials` nothing changes.
6. **Budget and counters.** `mat.post_permutation_budget` (Int 4 to 64, default 32), the
   report, the gate and the feature's counters (`post.drawn`, `post.pending`).

**Tests.** `euc_materials`, in `compile.rs`: `the_standard_post_material_passes_the_scene_through`,
`post_nodes_are_refused_outside_the_post_domain`, `post_reads_emissive_and_opacity_and_warns_on_the_rest`,
`post_modules_have_no_scene_group_and_no_resolve`. In `post.rs`:
`the_twin_constants_match_the_template`, `a_blend_is_the_scene_until_opacity_and_weight_bring_the_material_in`,
`the_frame_block_holds_the_weight`. In `runtime.rs`: `post_permutations_count_against_their_budget`
(the cook's records, budget and the pipeline's targets and groups). In `pso.rs`:
`the_prewarm_gate_counts_a_pending_post_material`. `euc_post`, in `volume.rs`:
`a_volume_fades_its_post_materials_in_by_weight`; in `tests/materials.rs` (on an adapter, where
post draws them): `a_post_material_matches_the_twin_over_a_known_image`,
`post_materials_draw_before_the_grade_in_order`, `scene_depth_reads_metres_and_the_sky`,
`a_post_material_that_fails_draws_nothing_and_is_counted` and
`without_materials_post_draws_as_before`.

**Settings.** `mat.post_permutation_budget` (Int 4 to 64, default 32, Project, live).

**Done when.** `cargo test -p euc_materials -p euc_post` and `cargo run -p xtask -- ci` pass,
with the GPU tests run on an adapter.

**Review.** The WGSL template and `post::twin` are the same sums. The cook's manifest equals
the runtime's with a post material. Post without `with_materials`, or with an empty list, builds
the same passes as before. No other module's text or hash changes (no `MaterialOutput` field is
added).

**Built.** As above, with the GPU tests in `euc_post/tests/materials.rs` (where post
draws the materials) rather than a test file in `euc_materials`. Provisional on: nothing; every
dependency is `done`. Choices the module specs leave open or that differ from their text, made
here and for a person to confirm:
- **Post owns the pass; the materials crate owns the shader.** `euc_post` depends on
  `euc_materials` (a new peer edge, as the terrain feature and VFX depend on it) and asks the
  runtime for each material's pipeline and group 3 with `post_draw`. The domain needs no caller
  WGSL and no stage registry: every post module has one pipeline, so the cook needs nothing from
  post to list it.
- **One point in the chain: before the exposure and the grade**, after TAA, depth of field,
  motion blur, bloom and the lens effects, in linear scene-referred HDR at the output size. That
  is where most screen effects want to read colour (outlines, fog tints, scan effects,
  desaturation); a point after the tonemap (display-referred) and one before bloom are not built.
- **The outputs read are `emissive` and `opacity`**, so `MaterialOutput` gains no field and no
  other module's text or hash changes. The draw blends `mix(scene, emissive, opacity × weight)`.
- **Skipped, not passed through, while compiling.** A pending or failed post material draws
  nothing (`post_pending`), which is the image `standard.post` would draw, without a full-screen
  pass. `standard.post` exists as the domain's standard material and the starting graph; it is
  cooked like any material but is not a runtime fallback (MAT-D3 asks for a fallback that draws
  something; here drawing nothing is that). The prewarm gate counts a pending post material as
  a fallback frame.
- **Post volumes carry materials.** `PostOverrides::materials` fades a volume's materials in
  from nothing by its weight, after the stack's own, and moves one already on the stack to its
  weight, as POST-09 blends every other effect that is off. A camera's overrides apply at full
  weight. At most `MAX_POST_MATERIALS` (8) with weight are drawn a view.
- **The sky's depth is 1,000 km** (`post::twin::SKY_DEPTH_M`), so `scene_depth.linear` is a
  finite number a fog or outline material can divide by; `raw` is 0 there.
- **The depth is the opaque scene's**, read from the nearest texel (it may be at the render
  size), unjittered by the material: its point and the colour's can differ by the TAA jitter.
- **Post materials are not checked against the surface cost limits** (`mat.cost_samples_max`,
  `mat.cost_alu_max`), as terrain materials are not: a full-screen pass wants its own numbers.

Still open:
- architect approval (delegated, Decision Maker, 2026-12-08) of the `layers.ron` peer edge `("euc_post", "euc_materials")`: given, reviews/done-sweep/batch39-ruling-a.md Q2c. Person check: the new peer edge `("euc_post", "euc_materials")` in `engine/layers.ron`
  (protected).
- (Carried to VER-23, batch39-ruling-a.md P1.) Person check: run `cargo test -p euc_post --test materials` on real GPU hardware; here it ran
  on lavapipe only. The tests compare numbers with the twin; no golden image was added.
- Person check (delegated, Decision Maker, 2026-12-08): decided, the competitive profile does not refuse post materials, reviews/done-sweep/batch39-ruling-a.md P6. Person check: whether the competitive profile should refuse post materials, or a list of
  them, as it refuses other effects; nothing refuses them now.
- Post materials after the tonemap and before bloom; the view's exposure in a post material;
  the `mat_permutation_report` schema's post count; `post_*` tools to set a view's materials.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect in the build
  container.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-a.md` row 6; record `reviews/done-sweep/MAT-17.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`. Carried to VER-23: see its Person-check lines.

### MAT-18 UI domain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MAT-07 | done |

**Goal.** A UI quad can be drawn by a material: an animated button, a dissolving icon, a
gradient panel, a scan-line overlay. A Ui-domain graph says what one pixel of a quad looks
like from its uv, its tint and the material's parameters; the UI renderer draws a material
quad in its place in the draw list, clipped like any other, unlit and blended like any other.
Split from MAT-10.

**Read first.** Module spec: What to build items 15 and 18, "Permutations", the PSO section,
Standard materials, the Integration points row for ui-runtime, and the Done paragraphs for the
particle and post-process domains. UI's module spec: the renderer integration and the colour
rules (draw-list colours are straight-alpha sRGB; linear on sRGB and float targets; white at
the paper white on scRGB). `euc_ui/src/gpu.rs` (instances, batches, `UiDraw::record`) and
`ui.wgsl`; `euc_ui_core/src/draw.rs` and `raster.rs`.

**Change.**
- `euc_materials`: `src/ui.rs` (new: the UI domain's contract with the UI renderer: its three
  layouts, the instance layout, `UiMaterialDraw`, the CPU twin); `graph.rs` (`Ui` built and
  caller-drawn; `material.vertex_color` reads the quad's tint); `compile.rs` (the module: a
  private `u_view`, the outputs read); `shader.rs` (`UI_TEMPLATE_WGSL`, `ui_pipeline`);
  `material.rs` (`standard_ui_material`); `runtime.rs` (UI targets, one pipeline a module and
  target, `ui_draw`, the manifest and `PsoCook`); `settings.rs`, `library.rs`, `pso.rs`,
  `feature.rs` (budget, report, gate and counters).
- `euc_ui_core`: `DrawCmd::Material`; the CPU rasteriser draws its tint.
- `euc_ui`: depends on `euc_materials` (layer 4 on layer 3, no peer edge); `gpu.rs` takes its
  layouts and instance layout from `euc_materials::ui`, gives material quads their own batches
  and draws them with the material's pipeline; `UiRenderer::set_materials`,
  `UiFeature::with_materials`.
- `materials-shaders.settings.ron`: `mat.ui_permutation_budget`.

**API.**

```rust
// euc_materials
pub const STANDARD_UI: &str = "standard.ui";
pub fn standard_ui_material() -> Material;
pub const UI_TEMPLATE_WGSL: &str;
pub const VS_UI: &str = "vs_material_ui";
pub const FS_UI: &str = "fs_material_ui";
pub mod ui {
    pub const UI_INSTANCE_BYTES: u64 = 112;
    pub fn ui_instance_layout() -> VertexBufferLayout;
    pub fn ui_globals_layout_desc() -> BindGroupLayoutDesc;   // group 0
    pub fn ui_textures_layout_desc() -> BindGroupLayoutDesc;  // group 1 (the UI's own)
    pub fn ui_depth_layout_desc() -> BindGroupLayoutDesc;     // group 2 (the UI's own)
    pub struct UiMaterialDraw { pub pipeline: PipelineHandle, pub bind_group: BindGroup }
    pub mod twin { srgb_decode, srgb_encode, shade }
}
pub fn ui_pipeline(label: &str, compiled: &CompiledGraph, format: Format) -> PsoRecord;
impl MaterialRuntime {
    pub fn add_ui_target(&mut self, format: Format) -> Result<(), MaterialError>;
    pub fn ui_draw(&mut self, material: MaterialId, format: Format) -> Option<UiMaterialDraw>;
}
impl PsoCook { pub fn add_ui_target(&mut self, format: Format) -> Result<(), MaterialError>; }
// MaterialCounters gains ui_targets, ui_drawn, ui_pending; settings and the report gain the
// UI budget.

// euc_ui_core
DrawCmd::Material { rect: Rect, material: u32, uv: Rect, tint: Color }
// euc_ui
impl UiRenderer { pub fn set_materials(&mut self, runtime: SharedRuntime) -> Result<(), UiRenderError>; }
impl UiFeature { pub fn with_materials(self, runtime: SharedRuntime) -> UiFeature; }
```

**Steps.**
1. **What a Ui graph is.** It shades one pixel of a quad. `material.tex_coord` is the quad's
   uv (its `uv` rect laid over it), `material.vertex_color` its tint (linear, straight alpha),
   `material.world_position` the pixel in target pixels. The outputs read are `base_color`
   (linear) and `opacity`. UI is unlit: no normal, no light, no time from the UI.
2. **The contract with the UI renderer.** A material quad is an instance in the UI's own
   format (seven `vec4`s: rect, uv rect, the region inside the clip, tint, unused, kind,
   occluder), and its pipeline has the UI's groups 0 to 2, so the UI's bound groups stay bound
   when it switches to a material pipeline and only group 3 changes. The materials crate owns
   these layouts; the UI renderer takes them from it.
3. **The template and its twin.** `vs_material_ui` covers the quad's region;
   `fs_material_ui` fills the surface, calls the material and writes `base_color` and
   `opacity` as the UI writes a colour: linear (times the white) on sRGB and float targets,
   sRGB-encoded on plain `Unorm` ones, straight alpha, alpha-blended. `ui::twin::shade` is the
   same sums.
4. **Targets.** A UI renderer registers its target's format (`add_ui_target`); each Ui module
   gets one pipeline for each format, `materials.<m>.ui.<format>`. The cook takes the same
   formats.
5. **Drawing.** `ui_draw(material, format)` gives the pipeline and group 3 once the pipeline
   is ready; while it compiles, the quad draws nothing and `ui_pending` counts it (as post
   materials, MAT-17). A material quad batches only with quads of the same material.
6. **Budget and counters.** `mat.ui_permutation_budget` (permutations times targets, Int 4 to
   64, default 32), the report, the gate and the feature's counters.

**Tests.** `euc_materials`, in `compile.rs`: `the_standard_ui_material_reads_its_image_and_tint`,
`ui_reads_base_color_and_opacity_and_warns_on_the_rest`, `ui_modules_bind_no_view`. In `ui.rs`:
`the_twin_matches_the_template`, `shade_writes_linear_or_srgb_as_the_ui_does`. In
`runtime.rs`: `ui_permutations_count_once_a_target_against_their_budget`. In `pso.rs`:
`the_prewarm_gate_counts_a_pending_ui_material`. `euc_ui_core`, in `raster.rs`:
`a_material_quad_rasterises_as_its_tint`. `euc_ui`, in `tests/ui_materials.rs` (on an adapter):
`a_ui_material_matches_the_twin_on_srgb_and_unorm_targets`,
`a_material_quad_is_clipped_and_drawn_in_list_order`,
`a_ui_material_that_fails_draws_nothing_and_is_counted`, and
`the_ui_and_materials_share_the_ui_layouts`.

**Settings.** `mat.ui_permutation_budget` (Int 4 to 64, default 32, Project, live).

**Done when.** `cargo test -p euc_materials -p euc_ui -p euc_ui_core` and `cargo run -p xtask --
ci` pass, with the GPU tests run on an adapter.

**Review.** The WGSL template and `ui::twin` are the same sums, and the UI's own colour rules.
A UI without material quads draws exactly as before. No other module's text or hash changes.

**Built.** As above. Provisional on: MAT-17 (review), whose post-process domain this
extends (`is_caller_drawn`, the counters' pattern). Choices the module specs leave open or that
differ from their text, made here and for a person to confirm:
- **The UI renderer owns the pass; the materials crate owns the shader and the contract.** A
  material quad is an instance in the UI's own format and its pipeline has the UI's groups 0 to
  2, so a run of material quads switches only the pipeline and group 3. `euc_materials::ui`
  defines those layouts; `euc_ui` builds the same ones (`layout_descs`, `instance_layout`), and
  `the_ui_and_materials_share_the_ui_layouts` holds the two together.
- **Behind `euc_ui`'s `materials` feature, off by default.** A 2D client must link no material
  system (KERN-16, `xtask check-server`'s lean rows), so `euc_ui` depends on `euc_materials`
  only with the feature (layer 4 on layer 3: no peer edge). Without it, or without
  `set_materials`, a material quad draws its tint, as the CPU rasteriser does. Two CI steps
  build and test the feature (`clippy ui materials`, `test ui materials` in
  `engine/ci/pre-merge.ron`), since no workspace crate turns it on.
- **A UI module binds no view.** UI pipelines draw outside the 3D renderer too (straight into a
  swapchain), and group 0 is the UI's globals: a UI module's `u_view` is a private, zero
  variable, so the shared helpers compile. `material.time` reads 0 in the UI domain; a material
  animates through its parameters (`set_parameter`) until the UI has a clock to hand over.
- **The outputs read are `base_color` and `opacity`**, written as the UI writes a colour: linear
  times the white on sRGB and float targets, sRGB-encoded on plain `Unorm` ones, straight alpha,
  alpha-blended. `material.vertex_color` is the quad's tint, linear. `MaterialOutput` is
  unchanged, so no other module's hash changed.
- **One pipeline a module and target format**, registered by each UI renderer
  (`add_ui_target`); `mat.ui_permutation_budget` counts permutations times formats.
- **Skipped while compiling**, as post materials are: a material quad whose pipeline is not
  ready draws nothing and counts `ui_pending`, which the prewarm gate counts as a fallback.
  `standard.ui` (an image times the tint) is the domain's standard material and starting graph.
- **Material quads do not hide behind the scene.** A world-layer run's `DrawCmd::Occlude` test
  is the UI's own shader's; material quads in it draw in front.

Still open:
- Person check: run `cargo test -p euc_ui --features materials --test ui_materials` on real GPU
  hardware; here it ran on lavapipe only. The tests compare bytes with the twin; no golden
  image was added.
- Person check: the two new CI steps in `engine/ci/pre-merge.ron`.
- The game client does not turn the feature on or hand its runtime to `UiFeature`; a 3D game
  that wants UI materials does both. A UI clock for `material.time`; occlusion for material
  quads; `mat_permutation_report`'s UI count; material quads from `.mui` templates and style
  sheets.
- The agent board was not updated: the `eucalyptus` MCP server does not connect in the build
  container.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-a.md` MAT-18; record `reviews/done-sweep/MAT-18.md`. Carried to VER-23: `cargo test -p euc_ui --features materials --test ui_materials` on real GPU hardware. The two pre-merge steps approved (qa-lead, delegated).

### MAT-11 Layered BSDF and character shading models

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | MAT-09, REND-15 | todo |

**Scope.** Layered BSDF flattened to at most four slabs, and the shading models that need the extended
data. Skin and eyes are built (CHAR-02, CHAR-03), leaves are model 4 (MAT-25), and **cloth is CHAR-44's**,
model 5. Hair is CHAR-10's. The slab's `sheen` is the layered BSDF's own lobe and stays here; when it is
built, it should use CHAR-44's lobe and its bound, so one fabric looks the same in both.

Registration and the thin encoding came with CHAR-02 (`ShadingModelRegistry`, the model word in
`gbuffer.emissive` alpha). MAT-11 keeps the layered BSDF and the extended data, and depends on
REND-15.

**Spec.** Task slicing step 9.

### MAT-12 Competitive cost gates

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | MAT-11 | todo |

**Scope.** Cost gates held at competitive budgets for every material in a shipped game.

**Spec.** Evolution path v2.

### MAT-13 v3: hit lighting everywhere

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | MAT-12 | todo |

**Scope.** A hit-lighting permutation on every surface, a permutation reducer driven by bot telemetry,
1,000-material reload budget.

**Spec.** Evolution path v3.

### MAT-14 Move the `mat_*` agent surface into `euc_materials`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | REFL-09 | done |

**Scope.** The `mat_*` tools live in `euc_engine_mcp/src/materials.rs` today. Move them into `euc_materials`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_materials --features tools`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-b.md` B6, with the Done when line added; record `reviews/done-sweep/MAT-14.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### MAT-15 Heap corruption at exit in the `pso_cook` test binary

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Seen.** In full CI on commit `2fa9ce1d` (tree `763f32db`), all 7 tests in
`euc_materials/tests/pso_cook.rs` passed. The process then aborted with
`double free or corruption (!prev)` (SIGABRT) after `test result: ok`. The excerpt is in
`/mnt/project-files/ci-logs/pso-cook-double-free/tele13-ci-excerpt.log`.

Running the same test binary in a loop (logs in that folder) gave these results:
- 1 abort in 50 default runs (`free(): invalid size`);
- 0 failures in 100 runs with `--test-threads=1`;
- 2 failures in 100 parallel runs: one `free(): invalid pointer` abort and one SIGSEGV.

It shows only when several tests create a `Device::headless` (wgpu on lavapipe) at the same time.
It is memory corruption whether the driver or our code causes it.

**Scope.** Find whether our teardown order is at fault or the driver is. Our teardown order would
be at fault if a device or instance went before the pipeline caches, PSOs, `MaterialRuntime` or
`Renderer` built on it, or if a static outlived it. Run the binary under ASan or valgrind on
lavapipe. Repeat with the tests that open a device cut to one at a time, and with a device shared
across tests, to find the smallest repro.

If the fault is ours, fix the drop order and add a test that drops in the bad order. If it is the
driver's, record the Mesa version and the upstream issue. Then make the tests that open a device
share one, or serialise them, and say why in the test file. Either way, 200 parallel runs pass.

Until this is fixed, a CI run that aborts on it is not evidence: rerun it, and name this flake in
the PR.

**Spec.** This module's spec; [rhi](../../modules/rendering/rhi.md) for device lifetime.

**Built (2026-11-09).** The fault was ours. Under gdb, two crashes in 150 runs caught it:
- a detached `euc_rhi.pso` thread (`PipelineCache::send`) was still in lavapipe's `create_graphics_pipelines`, or in `llvm::MCJIT::~MCJIT`, after `main` had returned;
- the main thread was meanwhile running the exit handlers.

Each job upgraded the thread's `Weak`, so a compile outlived the test that dropped its device. The traces are in `/mnt/project-files/ci-logs/pso-cook-double-free/gdb_crash_*.log`.

The fix (euc_rhi, `src/pipeline.rs`; the protected edit was approved in `reviews/mat15-rhi-fix-ruling.md`):
- The thread's `Sender` and `JoinHandle` live in a `WorkerSlot` that only the cache's handles hold. The thread keeps a `Weak<CacheInner>` and the shared stop, busy and exited flags.
- The slot's drop, which runs when the last handle drops, sets stop and takes the thread out under its mutex. It releases the mutex, then drops the `Sender` and joins.
- The thread finishes only the compile in flight; queued jobs stay `Pending`, and later requests compile in the caller.
- The join never runs on the thread itself, since the thread holds no handle; that branch is a `debug_assert`.

Three new unit tests:
- `shutdown_joins_the_compile_thread_and_leaves_the_queue_pending`
- `dropping_the_device_joins_the_compile_thread`
- `a_handle_on_another_thread_keeps_the_worker_without_deadlock`

They passed 30 runs in a row. With the fix, `pso_cook` passed 200 of 200 parallel runs (`fixed-200-parallel.log`). Before it, 2 of 100 parallel runs and 1 of 50 default runs failed. Mesa 25.2.8 (lavapipe on LLVM 20.1), Ubuntu 24.04.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the MAT-15 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### MAT-19 Decal uploads survive a failed write

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | MAT-07 | done |

**Goal.** A failed decal upload loses nothing: the next successful frame uploads every slot not yet
written, and the dirty list is bounded by the slot count. Today `update_decals` takes the dirty list
(`euc_materials/src/runtime.rs`:1740) and returns early on a failed `write_buffer(..)?` (:1766), so
the unwritten slots keep stale records until they change again. On growth the new `DecalGpu` is
created with `origin` already set (:1724 to :1730), so a failure mid-loop leaves every other slot's
record in the new buffer zero and those decals vanish. `set` and `set_fade` push to `dirty` without
deduplication (`decal.rs`:242, :251). Off the P3b → P4 gate. Filed by the MAT-07 done ruling
(`reviews/done-sweep/conformance-ruling-4.md` N6, N7).
- Put unwritten slots back into `table.dirty` on error, or take them only after success.
- Keep a "needs full upload" flag, cleared only after a full upload succeeds, instead of setting
  `DecalGpu::origin` at creation.
- Replace the dirty `Vec` with a per-slot dirty bit.

**Tests.** Factor the upload loop over a writer closure and test it with a writer that fails on the
k-th range: `a_failed_decal_upload_retries_every_unwritten_slot`, for the incremental and the growth
path; `decal_dirty_list_is_bounded_by_the_slots` (10,000 `set_fade` calls on 10 decals with no frame
leave at most 10 entries).

**Spec.** [materials-shaders.md](../../modules/rendering/materials-shaders.md) (decals).

**Built.** The decal upload loop is `upload_decal_records(table, full, origin, write)`, over a writer closure. On a failed write the slots not yet written are marked dirty again, so the next frame retries them. `DecalGpu` has a `needs_full` flag, set when the buffer is made or the origin moves and cleared only after a full upload succeeds, in place of setting `origin` at creation; `sync_decal_records` reads and clears it, and `update_decals` calls it. The dirty `Vec` holds each slot once, with a per-slot dirty bit, so it never outgrows the slots. Tests: `runtime::tests::a_failed_decal_upload_retries_every_unwritten_slot` (the growth path through `sync_decal_records` and the flag: a failed full upload keeps it set, and with the re-marks dropped the next upload is still full and leaves no slot at zero, which fails if the flag is ignored; then the incremental path failing its second of three ranges) and `decal::tests::decal_dirty_list_is_bounded_by_the_slots` (10,000 `set_fade` and `set` calls on 10 decals leave 10 entries).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row MAT-19; the #589 HOLD (M1) closed by 5102dee6 (recheck in the ruling); record `reviews/done-sweep/MAT-19.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### MAT-20 Terrain layer maps from assets and a material per layer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MAT-10, MAT-08, MAT-09 | todo |

**Goal.** Off the P3b → P4 gate. Filed by the MAT-10 ruling (`reviews/done-sweep/batch8-ruling-b.md` B6) for MAT-10's unowned Still-open
items. The per-layer material needs MAT-08 (bindless) and MAT-09 (module linking); the rest needs
only MAT-10.
- Compressed layer maps (BC7, BC5).
- Layer maps from texture assets, by asset reference on `TerrainLayer`.
- A material for each layer.
- Triplanar projection on steep ground.
- A terrain entry in `mat_permutation_report`'s schema.

Wetness and snow are ENV-09's, and the virtual texture is TERR-06's.

**Spec.** [materials-shaders.md](../../modules/rendering/materials-shaders.md) (terrain domain).

### MAT-21 Masked shadow casters grouped once per frame

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | MAT-01 | done |

**Goal.** Off the P3b → P4 gate. Filed by the MAT-01 done ruling (`reviews/done-sweep/batch16-ruling-c.md` C3).
`euc_lighting/src/feature.rs` (the shadow views' caster draws in `build_view`) groups casters in
O(casters × masked²) every frame. Bucket casters by material in one pass (a `BTreeMap`), not
`position()` per caster per group, with the same draws.

**Read first.** MAT-01 above. `euc_lighting/src/shadow.rs` (`Caster`, `collect_casters`,
`build_caster_draws`) and the caster grouping in `euc_lighting/src/feature.rs`.

**Change.** `euc_lighting/src/shadow.rs`: `group_casters`, its unit test.
`euc_lighting/src/feature.rs`: the shadow views' draws group through it.

**API.** `euc_lighting::shadow::group_casters(casters: &[Caster], masked: &[MaterialId]) ->
Vec<Vec<Caster>>`: group 0 draws solid, group `k + 1` with `masked[k]`'s pipeline, the first entry
for a material listed twice, each group in the casters' order.

**Tests.** `masked_surfaces_cast_cut_out_shadows` is unchanged; a test with many masked materials
draws the same casters (`casters_group_by_masked_material_in_one_pass`: 2,000 casters over 300
materials, 120 masked and one listed twice, against the old search).

**Done when.** `cargo test -p euc_lighting -p euc_materials`; `cargo run -p xtask -- ci`.

**Review.** The same groups in the same order as before, so the same draws.

**Built.** As above: one `BTreeMap` from material to group (the first entry wins, as
`position()` did), then one pass over the casters, O(casters × log masked). The groups and their
order are those of the old search, which the unit test keeps as its reference.
- Provisional on: MAT-01 (done).
- `group_casters` is public in `euc_lighting::shadow` beside `build_caster_draws`, so it is
  tested without a device.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server did not connect, so the board was not updated.
- Person check: none beyond the review.

**Spec.** [materials-shaders.md](../../modules/rendering/materials-shaders.md) (masked shadows).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-a.md` row 7, built in #653 (`f4cfdae2`), with GEOM-26; record `reviews/done-sweep/MAT-21.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`.

### MAT-22 Mipmaps and anisotropic filtering for material textures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** Filed from a game's engine request. `MaterialRuntime::upload_texture` wrote one mip
level and the default sampler had no anisotropy, so any repeating texture on far ground or
foliage shimmered into moiré. Build the full mip chain on upload, correctly for colour, normal
maps and alpha-cut cards, and filter anisotropically by a setting.

**Tests.** `euc_materials` unit tests in `mips` (chain sizes down to 1 × 1, sRGB averaged in
linear light, normals renormalised, alpha coverage kept for a cutoff); `euc_client`
`tests/look.rs` `mipmapped_textures_stay_smooth_into_the_distance` (a fine checker ground seen at
a grazing angle: the far rows' neighbour-to-neighbour roughness falls well below the unmipped
texture's); `euc_materials` `tests/visbuffer.rs` `mipmapped_resolve_stays_near_the_raster` (with
mips the visibility-buffer resolve stays near the raster G-buffer; measured 5 and 4.4e-2, and
3 and 1.71e-2 since MAT-23's coarse gradients) and `default_anisotropy_resolve_gap_is_pinned` (the
shipped default, mips with anisotropy 8, pinned at its lavapipe measurement × 1.3, above the
MAT-03 ceilings; MAT-23). The texel-exact parity tests there upload one level and set anisotropy
1, as MAT-03 defines them.

**Spec.** [materials-shaders.md](../../modules/rendering/materials-shaders.md) (Implementation
status).

**Built (review).** `euc_materials::mips`: `TextureOptions { mips, normal_map, alpha_cutoff }`
(`Default` builds mips; `no_mips()`, `normal_map()`, `masked(cutoff)`), `mip_count` and
`mip_chain(rgba8, w, h, srgb, options)`: a 2 × 2 box filter in linear light for sRGB, normals
decoded, averaged and renormalised, and for a cutoff each level's alpha scaled so the share of
texels over the cutoff matches level 0 (cards keep their density in the distance).
`upload_texture` builds mips by default; `upload_texture_with(.., TextureOptions)` chooses.
Builtin 1 × 1 textures have none. The setting `r.mat.anisotropy` (1 to 16, default 8, live) sets
the default sampler's anisotropy; changing it rebuilds the material bind groups. A change from
the request: the chain is built on the CPU at upload (no GPU blit pass), so it is the same on
every backend and needs no extra pipeline; cooked textures with their own mips are unchanged.

Still open:
- On lavapipe, anisotropic filtering differs between `textureSampleGrad` (the visibility-buffer
  resolve) and implicit samples (the raster path), by up to about 30 steps of albedo on a
  grazing textured floor; check on real hardware whether resolved and raster materials agree
  under `r.mat.anisotropy` 8 (MAT-23). That gate is superseded by MAT-23's finding (reviews/done-sweep/batch27-ruling-B.md C2); the check is carried to VER-20 with MAT-23's.
- An alpha-cut texture keeps its coverage only when uploaded with `TextureOptions::masked`;
  `upload_texture`'s defaults build plain mips, which thin a `Mask` card out with distance.
- Cooked PSO payloads made before the 60-byte vertex (REND-35) are not misread but miss: those
  pipelines compile on first use, a hitch until the payload is cooked again (`pso.misses`).
- GPU mip generation for textures written at run time, if a caller needs it.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20 with MAT-23's per-vendor check, reviews/done-sweep/batch27-ruling-B.md P-MAT-22. A run on real GPU hardware.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, approved in `reviews/look-pr720-review.md` with its S1 in; the hardware gate superseded by MAT-23's finding (C2); carry: the per-vendor run to VER-20 with MAT-23; record `reviews/done-sweep/MAT-22.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### MAT-23 Visibility-buffer resolve within the parity ceilings under anisotropy

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | MAT-22 | done |

**Goal.** Filed from MAT-22's review. With mips and `r.mat.anisotropy` 8, the shipped default, the
resolve's `textureSampleGrad` and the raster's implicit samples part on lavapipe by albedo max 27,
occlusion 10 and normal max 0.55: far over the MAT-03 ceilings (albedo 4, normal 1e-2).
`default_anisotropy_resolve_gap_is_pinned` holds those measurements. First run MAT-22's hardware
check: if real GPUs agree, the gap is lavapipe's and the pinned bounds come down to the ceilings
there. If not, give the resolve anisotropic analytic gradients (the footprint's major and minor
axes from the chain-rule derivatives), or a person chooses anisotropy 1 for resolved bins or
ceilings for the anisotropic case.

**Tests.** `default_anisotropy_resolve_gap_is_pinned` within the MAT-03 ceilings on the devices
the hardware check covers.

**Spec.** [materials-shaders.md](../../modules/rendering/materials-shaders.md).

**Built.** The hardware check could not run here (only lavapipe), so the cause was
found on lavapipe instead, and it is lavapipe's. Lavapipe runs `nir_lower_tex` with `lower_txd`
(Mesa 25.2 `src/gallium/frontends/lavapipe/lvp_pipeline.c`): every `textureSampleGrad` becomes an
explicit-LOD sample, and llvmpipe turns anisotropy off for explicit LOD (`lp_bld_sample_soa.c`).
So the resolve is filtered isotropically there whatever its gradients, while the raster's
implicit samples are anisotropic. The new test `lavapipe_resolves_gradient_samples_isotropically`
shows it: the resolve under anisotropy 8 is the resolve under anisotropy 1 pixel for pixel, and
the raster's own change from 1 to 8 is the whole gap (albedo 27, occlusion 9, normal 0.541).
Hardware Vulkan, D3D12 and Metal drivers filter gradient samples anisotropically from the
gradients given, so no shader-side anisotropy was added.
- The resolve's gradients are now the coarse ones (`MATERIAL_RESOLVE_WGSL`): the forward
  differences at the 2 × 2 quad's top-left pixel on the triangle's own plane, for all four
  pixels, falling back to the pixel's own when that point is degenerate. That is how rasters take
  implicit derivatives (lavapipe and, typically, hardware), so the LOD and the anisotropic
  footprint are the raster's for the whole quad. With mips and anisotropy 1 the gap fell from
  albedo 5, occlusion 5, normal 4.35e-2 to 3, 2 and 1.71e-2; derivatives are only used for
  texture gradients, and a derived tangent frame is the same anywhere on a planar triangle.
- `default_anisotropy_resolve_gap_is_pinned` asserts the MAT-03 ceilings on any adapter that is
  not llvmpipe, and on llvmpipe pins the measurement × 1.3.
  `resolve_derivatives_track_hardware_derivatives` now checks one LOD per quad (spread 0 on the
  linear chains) and every pixel against the raster (mean ≤ 0.0539, p99 ≤ 0.2501 measured; the
  per-pixel differences measured 0.196 and 0.541), in place of the per-pixel envelope.
- **PSO hashes:** every Surface material's resolve module text changed, so its resolve PSO
  hashes change, and cooked resolve records miss once (compiled on first use). Raster, shadow
  and other domain pipelines and every material hash are unchanged; the resolve is off by
  default, so manifests cooked with it off are unchanged.
- No setting, crate or layer edge added; no storage buffer added to the cull.
- Provisional on: MAT-22 (review).
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Still open:
- Whether resolved and raster materials agree within the MAT-03 ceilings under
  `r.mat.anisotropy` 8 on real GPUs; `default_anisotropy_resolve_gap_is_pinned` checks it on any
  hardware adapter. If one fails, the options remain shader-side anisotropy for resolved bins
  or anisotropy 1 for them, a person's choice.
- With mips the resolve stays a few steps above the texel-exact MAT-03 ceilings even at
  anisotropy 1 on lavapipe (LOD from lowered gradients against llvmpipe's implicit LOD
  approximation; equal derivatives at quad top-left pixels still part by about 0.03 LOD).
- (Carried to VER-20, the existing "MAT-22/MAT-23" line, reviews/done-sweep/batch39-ruling-a.md row 8.) Person check: run `cargo test -p euc_materials --test visbuffer` on at least one hardware
  adapter per vendor (MAT-22's check).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-a.md` row 8; record `reviews/done-sweep/MAT-23.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`. Carried to VER-20: see its Person-check lines.

### MAT-24 Material permutations within WebGPU's storage budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | REND-48 | done |

Marked done: `reviews/done-sweep/p4w-batch-a-ruling.md` (delegated, Decision Maker, 2026-12-02). Met by REND-48, merged as c144f777 (#912); filing D1 is in VER-42.

**Goal.** Filed by the RHI-35 audit (`plans/p4w-rhi35-audit.md`; ruling
`reviews/p4w-rhi35-plan-ruling.md` Q1 and Q2). The material resolve (vertex 12, fragment 11; the
virtual-texture ground 12/12), forward and `forward_back` (fragment 11) and decal (vertex 9)
permutations keep their own bindings within the 5 storage buffers per stage that REND-48 leaves.
It re-sizes itself from REND-48's recount when it starts, and is closed as met by REND-48 if the
recount shows nothing is left.
- Met by REND-48 (#912): the recount (`ci-logs/p4w/rend48-recount-counts.log`) finds no
  pipeline of this module over 8 in a stage, and its tests pass under the profile at 8
  (`ci-logs/p4w/rend48-web-profile-at-8.log`). Person check delegated by Ollie; ruling
  `reviews/p4w-pr912-review.md`. Marked done with REND-48.

**Tests.** euc_materials' GPU tests pass under `EUC_RHI_WEB_PROFILE=1`; its entries leave VER-42's
allow-list.

**Spec.** [materials-shaders.md](../../modules/rendering/materials-shaders.md).

## Module rules for implementers

1. A failed compile keeps the last good pipeline; no panic, no black frame.
2. Permutation budgets fail the cook; nobody raises a budget without a person's review.
3. Errors name the graph node and pin, or the include and line.

### MAT-25 Leaves: two sides lit alike, and light through

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | MAT-05 | review |

**Goal.** From a game's feedback list, entry 4. A two-sided leaf card turned its normal over for its back, so one bush was half bright and half dark, and no leaf glowed with the sun behind it.

**Built (review).**
- `Material::keep_normal`: a two-sided surface keeps its front normal on the back, so both sides are lit
  the same.
- `Material::light_through` (0 to 1): how much of the light on one side shows on the other, in the
  surface's own colour.
- Both can be set for one use of a material on `MaterialInstance`.
- `euc_materials::leaf_shading_model()` is the registered lighting model behind `light_through`. The client
  registers it; a renderer set up by hand calls `LightingFeature`'s registration itself.
- `ShadingModelDesc::lit_from_behind` keeps such a surface out of its own shadow.

**Limits.** Area lights, the sky and bounced light treat a leaf as opaque. The Foliage domain is as it
was: it bends its normals already.

**Changed for everyone.** The material header's last word is now the lighting model, `mat_keeps_normal`
reads a new flag, the view's block holds the lens shift (REND-66), and UI materials follow rounded clips
(UI-46), so every material's shader text differs from before by those lines.
`STANDARD_HASHES_BEFORE_VT` was set again for that reason alone.

**Tests.** `a_leaf_can_be_lit_alike_from_both_sides_or_let_light_through` in `euc_materials`'
`tests/shadow.rs`.

**Decided (the Decision Maker, 2026-12-25, not Ollie).** See `reviews/engine-feedback-5-ruling.md`.

**Spec.** [materials-shaders.md](../../modules/rendering/materials-shaders.md).

### MAT-26 Leaves under lamps with area, the sky and bounced light

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | MAT-25 | todo |

**Scope.** Outline; expand before starting. The light a leaf lets through from area lights, the sky and bounced
light.

**Spec.** [materials-shaders.md](../../modules/rendering/materials-shaders.md).
