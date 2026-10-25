# Lighting and GI build spec (`euc_lighting`)

| | |
|---|---|
| Module spec | [rendering/lighting-gi.md](../../modules/rendering/lighting-gi.md) |
| Crates | `euc_lighting` (L3); `euc_lighting_bake` is specified, not built (the baker lives in `euc_lighting`) |
| Level now | P2 path: clustered direct, cascades, local shadows, GTAO, SSGI, probes |
| Next level | v1 gaps for the 3D slice (P3a), VSM and real-time GI (P4), RT GI and the night city (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `LightingFeature`, `LightingHandle`, light components in physical units, GPU clustered assignment
  with a CPU oracle, GGX/Lambert resolve, stabilised sun cascades, spot and point shadows, GTAO,
  SSGI, temporal and à-trous denoiser, L2 SH probe volumes and `bake_probes`. 15 of 27 settings
  live; GPU tests on the software driver. Slope-scaled raster bias on shadow casters, and
  `light_list`, `light_get_settings` and `light_pass_timings` in the engine MCP server (LGT-01, review).
- `bench.rs`: the city-block `LightingBench` and `measurable`; `tests/bench.rs` has
  `bench_city_day`, which records only on a real GPU with timestamps (LGT-02, review).
- Contact shadows in the resolve and screen-space reflections with probe fallback; GGX
  materials and point lights in the path-traced reference; `bench_city_night_rain` (LGT-04, review).
- Rectangle, disc and triangle area lights shaded by LTC with a self-fitted table
  (`ltc.rs`, `ltc_fit.rs`, `examples/fit_ltc.rs`), emissive-mesh lights posed from the GPU scene
  (`emitters.rs`), `lighting.gi_source`, area lights in the reference, and
  `bench_city_night_signs` (LGT-05, review).
- The forward light for translucent passes (REND-07, review): the directional lights and sky
  published to the renderer's `ForwardLight` each frame; translucent instances cast no shadows.
- **Missing:** VSM and RT shadows, lightmaps, SDF and HWRT GI, ReSTIR,
  the path-traced reference, reflection captures and traced reflections, IES and tube lights, night-city
  aggregation, half-res GTAO, runtime probe relighting, the bake crate split, most of the agent surface,
  more than one shadowed directional light, benchmarks for the other budget rows. No reference-GPU samples are recorded yet.

## Work packages

### LGT-01 Slope-scaled bias and the agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** Raster slope-scaled depth bias for shadow maps (less acne on grazing surfaces) and `light.*`
tools (list lights, read shadow and GI settings, pass timings).

**Tests.** A grazing-angle shadow golden; contract tests.

**Done when.** `cargo test -p euc_lighting -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Peter-panning checked on the existing shadow goldens.

### LGT-02 Real-GPU budget measurement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | DIAG-05 | review |

**Goal.** A benchmark scene and `euc-verify` budget rows that record lighting pass times on a real GPU
when one is present (skipped on the software driver), so budgets stop being unmeasured.

**Tests.** The bench runs headless and writes its rows; skips cleanly without hardware.

**Done when.** `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** Software-driver timings never fail a budget.

### LGT-03 Path-traced reference

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | — | review |

**Goal.** A compute path tracer over the test scenes (BVH on the CPU, traversal in compute) as ground
truth for every later lighting WP.

**Tests.** The furnace test; convergence within tolerance at N samples.

**Done when.** `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** Reference only: never on a shipping path.

**Built.** `euc_lighting::reference` behind the `reference` feature (the crate's tests enable it through a dev-dependency on the crate itself), so it is never compiled into a shipping build: a CPU median-split BVH, the compute tracer `PathTracer` and the CPU oracle `trace_cpu`, Lambertian emissive materials, a uniform sky and a sun. Furnace, convergence, Lambert, BVH and GPU-against-CPU tests in `tests/reference.rs`. GGX materials, local lights and ground-truth images for LGT-04 and LGT-05 goldens come with those WPs.

### LGT-04 Contact shadows and SSR

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** Screen-space contact shadows for the sun and nearby lights, and screen-space reflections
with probe fallback, for the slice's wet night scene.

**Tests.** Goldens against LGT-03 within FLIP tolerance; `ssr_falls_back_offscreen`.

**Done when.** `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** Both toggle by settings; the competitive preset keeps their cost in budget.

**Built.** Contact shadows traced inline in `lighting.resolve` for the sun and the shadow-mapped local lights (`r.shadow.contact`, `contact_length_m`, `contact_steps`; `LightCommon::contact_shadows`), and `lighting.ssr` (`src/reflections.rs`, `SSR_WGSL`): a GGX visible-normal ray per pixel marched in screen space, last frame's HDR at hits, the probes or the sky elsewhere, denoised by the temporal pass with variance clipping into `lighting.reflections` (`r.gi.reflections` with a new `probes` option, `ssr_steps`, `ssr_max_roughness`). Four competitive rules fix both on and cap their steps at Medium. `view_pos` takes the TAA jitter into account; `brdf_cos` moved to `BRDF_WGSL`, which the reference kernel shares. The reference gains GGX materials and point lights on CPU and GPU. Goldens by FLIP against the reference in `tests/screen_space.rs`, five new reference tests, and the `bench_city_night_rain` benchmarks.

### LGT-05 Emissive and area lights

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** Rectangle and disc area lights (LTC) and emissive meshes counted as lights in the clustered
list, for floodlights and signage.

**Tests.** LTC against LGT-03 within tolerance; `emissive_mesh_lights_neighbour`.

**Done when.** `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Built.** `AreaLight` (rectangle or disc, in nits, one- or two-sided) and `LightDesc::rect`, `disc`, `quad` and `triangle`, packed into the same 64-byte `GpuLight` with kinds 2 to 4; the froxel test adds a one-sided light's half-space, on the GPU and in `assign_lights`. `ltc.rs` is the CPU twin of `LTC_WGSL`: the edge integral with Hill's fit, horizon clipping, the disc's sphere-clipped form factor, and `area_radiance` over the LTC table that `ltc_fit` fits to `brdf_cos` (`examples/fit_ltc.rs` regenerates it). `r.light.area_shading` (`ltc`, or `point` on Low) and `r.light.emissive_meshes`. `EmitterMesh`, `LightingHandle::add_emitter` and `EmissiveMeshLight` turn an instance's emission into at most 32 quad and triangle parts each frame; the resolve writes `lighting.gi_source` without drawn parts' emission, and the history copy, SSGI, SSR and probe bakes read it. Cube shadows from the centre for shadowed rectangles and discs. The reference gains `RefArea` with next-event estimation and per-light MIS. Tests in `tests/area_lights.rs` (the FLIP goldens share LGT-04's rig, now `tests/common`), three new GPU tests, five new reference tests and the LTC unit tests; `bench_city_night_signs`.

**Review.** CPU oracle updated with the GPU path.

### LGT-06 Virtual shadow maps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | GEOM-08 | todo |

**Scope.** Sun clipmap then local lights, with page caching. Gate: VSM cache property test,
`bench_vsm_*`.

**Spec.** Task slicing step 3.

### LGT-07 Bake crate and lightmaps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | APIPE-09 | todo |

**Scope.** Move the baker to `euc_lighting_bake` as an asset-pipeline processor; lightmaps and the
`r.shadow.method = baked` option for low-end. Gate: goldens against LGT-03.

**Spec.** Task slicing step 6.

### LGT-08 Surface cards and mesh SDFs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | LGT-07 | todo |

**Scope.** Cook processors for surface cards and mesh distance fields. Gate: cook determinism; size
budgets.

**Spec.** Task slicing step 8.

### LGT-09 SDF real-time GI

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | LGT-08, LGT-03 | todo |

**Scope.** Surface cache, radiance cache and screen probes (three sub-PRs), integrated. Gate: goldens
at Medium and High, response test, leaking test.

**Spec.** Task slicing step 9.

### LGT-10 Hardware RT GI and hit lighting

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | LGT-09, RHI-16 | todo |

**Scope.** HWRT tracing backend for GI and shadows, hit lighting.

**Spec.** Task slicing step 10.

### LGT-11 Reflections, ReSTIR DI and the night city

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | LGT-10 | todo |

**Scope.** Hybrid reflections, ReSTIR direct lighting, night-city light aggregation, in-house
denoisers. Gate: `city_block_night_rain` budgets.

**Spec.** Task slicing step 11.

### LGT-12 v3: path-traced tier

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | LGT-11 | todo |

**Scope.** Path-traced High tier with ReSTIR GI, an in-house ML denoiser trained on our own goldens,
work-graph VSM.

**Spec.** Evolution path v3.

### LGT-13 Move the `light_*` agent surface into `euc_lighting`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | MCP-15 | review |

**Scope.** The `light_*` tools live in `euc_engine_mcp/src/lighting.rs` today. Move them into `euc_lighting`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

### LGT-14 Forward lighting v2

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | REND-07 | todo |

**Scope.** Lighting publishes its froxel light lists and packed lights, the sun's cascades and the
probe volume, per view, through the renderer's forward-light contract (group 2 bindings 3 and up of
`translucent_layout_desc`), so translucent surfaces and lit particles take local lights, received
shadows and probes. Decided in `reviews/rend07-scope-decisions.md` item 3.

**Spec.** This module's spec; renderer spec, translucency; `reviews/rend07-translucency-forward.md`
planning note 5.

## Module rules for implementers

1. Every GPU lighting path has a CPU oracle or the path-traced reference to test against.
2. Lights are in physical units (lumens, lux, nits) everywhere.
3. Software-driver timings are not budgets.
