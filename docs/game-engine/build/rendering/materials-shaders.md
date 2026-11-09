# Materials and shaders build spec (`euc_materials`)

| | |
|---|---|
| Module spec | [rendering/materials-shaders.md](../../modules/rendering/materials-shaders.md) |
| Crates | `euc_materials` (L3); `euc_shader_compiler` is specified, not built |
| Level now | v1 with the P3 PSO manifest and prewarm |
| Next level | v1 gaps (M1), visibility-buffer resolve and domains for the 3D slice (P3a), Slang and terrain domain (P4), layered BSDF (P5) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- Material graph to WGSL (naga-validated), node library for a PBR surface, errors naming node and
  pin, RON `Material`/`MaterialInstance` (four-deep chains), 256-byte parameter blocks,
  standard opaque/masked/translucent material, `MaterialFeature` into the G-buffer, permutation
  budgets, PSO manifest and `.mpso` blobs, `PsoPrewarmer`, `PsoCook`, the `euc-materials` binary,
  hot reload with last-good fallback, uber fallback while compiling, cut-out shadows from masked
  materials in lighting's shadow maps (MAT-01, review), a device-free `MaterialLibrary` and the
  `mat_*` agent tools (MAT-05, review), material occlusion in the G-buffer's albedo alpha with
  glTF occlusion maps on UV set 0 or 1 (MAT-02, review), run-time removal of materials and
  instances and per-entity tint and emissive overrides in the GPU scene (MAT-04, review). 9 of 10 settings live.
- Prewarm gate (MAT-06, review): `PrewarmGate` and the `pso_compiles` counter check that a recording
  after warm-up draws no fallback frame and compiles nothing.
- Visibility-buffer resolve (MAT-03, review): a resolve variant of every Surface material from the
  same compile, with chain-rule texture gradients, drawn over each bin's tiles by
  `MaterialFeature` when `set_resolve` is on and the visibility resources are in the graph.
- Decal and particle domains (MAT-07, review): box decals drawn by `MaterialFeature` after the
  resolve into each material's selected G-buffer channels, with a normal merge; particle
  materials drawn by their caller over registered vertex stages, with a fallback while compiling;
  two permutation budgets.
- **Missing:** Slang and the compiler service, bindless parameters, masked materials in the
  visibility buffer, terrain, volume, post and UI
  domains, layered BSDFs, masked surfaces in `renderer.shadow_depth`, the session
  commands of the agent surface.

## Work packages

### MAT-01 Masked shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** Shadow depth passes use the masked permutation for masked materials, so foliage and fences
cast cut-out shadows.

**Tests.** A shadow golden with a masked quad; permutation count stays within budget.

**Done when.** `cargo test -p euc_materials -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** Opaque shadow cost unchanged.

### MAT-02 Occlusion channel and second UV set

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** glTF occlusion textures and UV set 1 are used: the G-buffer gains a material AO channel
that lighting multiplies with GTAO.

**Read first.** Module spec G-buffer layout; lighting's resolve.

**Change.** A G-buffer layout change is a module spec change first (update the layout table in the
same PR, flagged for a person's review).

**Tests.** `gltf_occlusion_reaches_gbuffer`; lighting golden with material AO.

**Done when.** `cargo test -p euc_materials -p euc_renderer -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** G-buffer size and bandwidth recorded in the PR.

### MAT-04 Run-time removal and per-entity overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** Materials and instances can be removed at run time (their parameter blocks and bind groups
freed), and an entity can override a few parameters (tint, emissive) in the GPU scene without its
own instance.

**Tests.** `removed_instance_frees_block`, `override_changes_one_entity_only`.

**Done when.** `cargo test -p euc_materials -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.** No use-after-free of bind groups (deferred destruction).

### MAT-05 Material agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** `mat.*` tools: list materials and instances, read and set parameters, compile a graph and
return errors by node and pin, report permutation counts.

**Tests.** Contract tests per tool.

**Done when.** `cargo test -p euc_materials -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Writes need the asset write permission.

### MAT-03 Visibility-buffer classify and resolve

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | — | review |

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

### MAT-06 Prewarm gate on the 3D slice

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | RHI-05 | review |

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

### MAT-07 Decal and particle domains

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | — | review |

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

### MAT-08 Bindless parameters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | RHI-12 | todo |

**Scope.** Parameters and textures through the bindless heap, ending one bind group per instance.

**Spec.** Still to do; Evolution path v1.

### MAT-09 Slang and the compiler service

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | MAT-08 | todo |

**Scope.** `euc_shader_compiler` with Slang codegen, an out-of-process content-hash cache, SPIR-V,
DXIL and MetalLib targets. Check Slang's licence before adding it.

**Spec.** Task slicing steps 3 and 5.

### MAT-10 Terrain, volume, post and UI domains

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | MAT-07 | todo |

**Scope.** The remaining domains, one at a time, terrain first for TERR-05.

**Spec.** Task slicing step 8.

### MAT-11 Layered BSDF and character shading models

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | MAT-09, REND-15 | todo |

**Scope.** Layered BSDF flattened to at most four slabs; registering shading models (skin, eyes, hair,
cloth) with a G-buffer id.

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
| P3a | S | REFL-09 | review |

**Scope.** The `mat_*` tools live in `euc_engine_mcp/src/materials.rs` today. Move them into `euc_materials`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

### MAT-15 Heap corruption at exit in the `pso_cook` test binary

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | review |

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

## Module rules for implementers

1. A failed compile keeps the last good pipeline; no panic, no black frame.
2. Permutation budgets fail the cook; nobody raises a budget without a person's review.
3. Errors name the graph node and pin, or the include and line.
