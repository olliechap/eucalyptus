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
  `light_list`, `light_get_settings` and `light_pass_timings` in the engine MCP server (LGT-01, done).
- `bench.rs`: the city-block `LightingBench` and `measurable`; `tests/bench.rs` has
  `bench_city_day`, which records only on a real GPU with timestamps (LGT-02, review).
- Contact shadows in the resolve and screen-space reflections with probe fallback; GGX
  materials and point lights in the path-traced reference; `bench_city_night_rain` (LGT-04, done).
- Rectangle, disc and triangle area lights shaded by LTC with a self-fitted table
  (`ltc.rs`, `ltc_fit.rs`, `examples/fit_ltc.rs`), emissive-mesh lights posed from the GPU scene
  (`emitters.rs`), `lighting.gi_source`, area lights in the reference, and
  `bench_city_night_signs` (LGT-05, done).
- The forward light for translucent passes (REND-07, done): the directional lights and sky
  published to the renderer's `ForwardLight` each frame; translucent instances cast no shadows;
  and the forward-lighting contract filled per view: froxel lists, packed lights, sun cascades,
  probes (LGT-14, done).
- **Missing:** VSM and RT shadows, lightmaps, SDF and HWRT GI, ReSTIR,
  the path-traced reference, reflection captures (LGT-17) and traced reflections, IES and tube lights, night-city
  aggregation, half-res GTAO, runtime probe relighting, the bake crate split, most of the agent surface,
  more than one shadowed directional light, benchmarks for the other budget rows. No reference-GPU samples are recorded yet.

## Work packages

### LGT-01 Slope-scaled bias and the agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** Raster slope-scaled depth bias for shadow maps (less acne on grazing surfaces) and `light.*`
tools (list lights, read shadow and GI settings, pass timings).

**Tests.** A grazing-angle shadow golden; contract tests.

**Done when.** `cargo test -p euc_lighting -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Peter-panning checked on the existing shadow goldens.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-c.md` C6 (sample, passed); record `reviews/done-sweep/LGT-01.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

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
| P3a | L | — | done |

**Goal.** A compute path tracer over the test scenes (BVH on the CPU, traversal in compute) as ground
truth for every later lighting WP.

**Tests.** The furnace test; convergence within tolerance at N samples.

**Done when.** `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** Reference only: never on a shipping path.

**Built.** `euc_lighting::reference` behind the `reference` feature (the crate's tests enable it through a dev-dependency on the crate itself), so it is never compiled into a shipping build: a CPU median-split BVH, the compute tracer `PathTracer` and the CPU oracle `trace_cpu`, Lambertian emissive materials, a uniform sky and a sun. Furnace, convergence, Lambert, BVH and GPU-against-CPU tests in `tests/reference.rs`. GGX materials, local lights and ground-truth images for LGT-04 and LGT-05 goldens come with those WPs.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-b.md` B10; record `reviews/done-sweep/LGT-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### LGT-04 Contact shadows and SSR

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | LGT-03 | done |

**Goal.** Screen-space contact shadows for the sun and nearby lights, and screen-space reflections
with probe fallback, for the slice's wet night scene.

**Tests.** Goldens against LGT-03 within FLIP tolerance; `ssr_falls_back_offscreen`.

**Done when.** `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** Both toggle by settings; the competitive preset keeps their cost in budget.

**Built.** Contact shadows traced inline in `lighting.resolve` for the sun and the shadow-mapped local lights (`r.shadow.contact`, `contact_length_m`, `contact_steps`; `LightCommon::contact_shadows`), and `lighting.ssr` (`src/reflections.rs`, `SSR_WGSL`): a GGX visible-normal ray per pixel marched in screen space, last frame's HDR at hits, the probes or the sky elsewhere, denoised by the temporal pass with variance clipping into `lighting.reflections` (`r.gi.reflections` with a new `probes` option, `ssr_steps`, `ssr_max_roughness`). Four competitive rules fix both on and cap their steps at Medium. `view_pos` takes the TAA jitter into account; `brdf_cos` moved to `BRDF_WGSL`, which the reference kernel shares. The reference gains GGX materials and point lights on CPU and GPU. Goldens by FLIP against the reference in `tests/screen_space.rs`, five new reference tests, and the `bench_city_night_rain` benchmarks.

- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): `bench_city_night_rain_competitive` on the reference GPU (1920 × 1080, Medium, 200 lamps): the median with SSR and contact shadows on, the median with both off, and their difference, judged against the competitive lighting budget (≤ 2.0 ms target, 2.5 ms hard limit, lighting spec Performance budgets); and `bench_city_night_rain#2` against the "Reflections (High, wet city)" row (≤ 1.0 ms, 1.6 ms).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/conformance-ruling-3.md` C9 to C13, with LGT-17 filed and the competitive budget carried to VER-20; conformance record `reviews/done-sweep/LGT-04.md` against `reviews/lgt04-contact-shadows-ssr.md` and `reviews/lgt04-test-deviations.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### LGT-05 Emissive and area lights

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | LGT-03, LGT-04 | done |

**Goal.** Rectangle and disc area lights (LTC) and emissive meshes counted as lights in the clustered
list, for floodlights and signage.

**Tests.** LTC against LGT-03 within tolerance; `emissive_mesh_lights_neighbour`.

**Done when.** `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Built.** `AreaLight` (rectangle or disc, in nits, one- or two-sided) and `LightDesc::rect`, `disc`, `quad` and `triangle`, packed into the same 64-byte `GpuLight` with kinds 2 to 4; the froxel test adds a one-sided light's half-space, on the GPU and in `assign_lights`. `ltc.rs` is the CPU twin of `LTC_WGSL`: the edge integral with Hill's fit, horizon clipping, the disc's sphere-clipped form factor, and `area_radiance` over the LTC table that `ltc_fit` fits to `brdf_cos` (`examples/fit_ltc.rs` regenerates it). `r.light.area_shading` (`ltc`, or `point` on Low) and `r.light.emissive_meshes`. `EmitterMesh`, `LightingHandle::add_emitter` and `EmissiveMeshLight` turn an instance's emission into at most 32 quad and triangle parts each frame; the resolve writes `lighting.gi_source` without drawn parts' emission, and the history copy, SSGI, SSR and probe bakes read it. Cube shadows from the centre for shadowed rectangles and discs. The reference gains `RefArea` with next-event estimation and per-light MIS. Tests in `tests/area_lights.rs` (the FLIP goldens share LGT-04's rig, now `tests/common`), three new GPU tests, five new reference tests and the LTC unit tests; `bench_city_night_signs`.

**Review.** CPU oracle updated with the GPU path.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/conformance-ruling-4.md` N1 to N5, with LGT-18 filed and the LTC table regenerated byte-equal from `examples/fit_ltc.rs` (N4, `ci-logs/done-sweep/extra-c4-ltc.log`); conformance record `reviews/done-sweep/LGT-05.md` against `reviews/lgt05-area-emissive-lights.md` and `reviews/lgt05-ltc-accuracy.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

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
| P3a | S | MCP-15 | done |

**Scope.** The `light_*` tools live in `euc_engine_mcp/src/lighting.rs` today. Move them into `euc_lighting`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. The tools reach a session through the session access that MCP-15 adds, not through `euc_engine_mcp`'s `Sessions`. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_engine_mcp --test lighting`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-b.md` B6, with the Done when line added; record `reviews/done-sweep/LGT-13.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### LGT-14 Forward lighting v2

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | REND-07 | done |

**Goal.** Lighting publishes its froxel light lists and packed lights, the sun's cascades and the
probe volume, per view, through the renderer's forward-lighting contract (group 2 bindings 2..=9 of
`translucent_layout_desc`), so translucent surfaces and lit particles take local lights, received
shadows and probes. Decided in `reviews/rend07-scope-decisions.md` item 3; the design is
`reviews/lgt14-forward-lighting-v2.md`.

**Read first.** `reviews/lgt14-forward-lighting-v2.md`; `reviews/rend07-translucency-forward.md`
(API and test rules); `euc_renderer/src/translucency.rs`, `shaders.rs` (`FORWARD_LIGHT_WGSL`,
`TRANSLUCENT_WGSL`), `scene.rs` (forward light), `graph.rs` (`import_buffer`, `PassBuilder::buffer`,
compile-time setup); `euc_lighting/src/feature.rs` (`build_view`), `shaders.rs` (`COMMON_WGSL`,
`AMBIENT_WGSL`, `RESOLVE_WGSL`'s `sun_shadow`, `froxel_of`, the light loop), `lights.rs`,
`probes.rs`; `euc_materials/src/shader.rs` (`MATERIAL_FORWARD_WGSL`, `FORWARD_WGSL`), `compile.rs`
(the `FS_FORWARD` entry).

**Tests.** Renderer: the packing, constant, layout and twin unit tests in `forward_light.rs`,
`twin_shade_with_none_is_shade`, `forward_bindings_are_the_fallbacks`, and the GPU tests
`published_forward_lighting_matches_the_cpu_twin` and `missing_forward_inputs_fall_back_per_binding`
(`tests/forward_light.rs`, a test-local publisher). Lighting (`tests/forward.rs`):
`translucent_at_full_opacity_matches_its_opaque_twin` (the golden: the opaque resolve is the
oracle), `one_cascade_still_shadows_translucent_surfaces`, `forward_view_light_follows_the_view`,
`gpu_light_is_the_forward_record`, `forward_local_twin_matches_the_lighting_oracles` and
`forward_probe_twin_matches_probe_volume_sample`. Materials:
`forward_light_composes_with_the_particle_forward_template`. Every existing renderer, materials
and lighting test passes without edits.

**Done when.** `cargo test -p euc_renderer`; `cargo test -p euc_lighting` (and `--features tools`);
`cargo test -p euc_materials` (and `--features tools`); `cargo test -p euc_vfx -p euc_geometry
-p euc_char_render -p euc_env_render -p euc_post -p euc_engine_mcp`; `cargo run -p xtask --
check-settings`; `cargo run -p xtask -- ci`.

**Review.** The renderer names no feature: `forward_light.rs` and `translucency.rs` have no
`lighting` string or import, and lighting's four constants equal the renderer's. No physical
buffer is imported under two names, and shadow pass names are unchanged. Feature order is
unchanged (no `uses` added). The WGSL does not depend on present features: with nothing published
every flag is 0 and the shade is v1's. The twin moved with the WGSL term for term. The opaque
resolve's output is unchanged. No new setting, no new crate, nothing under `verify/` or
`goldens/`.

**Built.** `euc_renderer::forward_light` holds the contract: six `forward.*` graph names,
`ForwardViewLight` (432 bytes) and `ForwardLocalLight` (64 bytes), `forward_light_layout_entries`
(bindings 2..=9), `ForwardLightReads` (reads declared in setup, each resolved to the published
resource or to the fallback from `GpuScene::forward_bindings`) and the CPU twin (`twin::local`,
`froxel`, `cascade_index`, `probe_sh`, `direct`, `irradiance_from`, `radiance_from`).
`FORWARD_LIGHT_WGSL` v2 adds `fwd_direct`, `fwd_ambient_*` and `fwd_pixel_of`; `translucent_shade`
takes the fragment's position and pixel, `translucent.forward_lit` counts lit views, and
`translucency::twin::shade_with` is its twin. Lighting fills the contract per view in `build_view`
(the view light from the cluster grid, cascades and splits, the PCF filter and the probe grid; the
cascade array has at least two layers), renames its four shared outputs to the contract's names,
packs `GpuLight` as `ForwardLocalLight` (`From`, with compile-time checks), shares
`ProbeVolume::gpu_coefficients` with its own upload, and adds `LightingHandle::forward_view_light`.
Materials' `mat_forward` passes the position and pixel. Two test choices differ from the design:
the renderer fixture creates `forward.froxel_lights` as a graph buffer filled by its copy pass
rather than importing it, since the graph never culls the final write to an imported buffer; and
the golden's shadow control (and test 13) run sun-only, since beside the design's local lights
the 20-lux sun is a few percent of the light and the slat's shadow cannot show as a 5% ratio. The
golden's equality runs on the design's scene unchanged: every compared pixel is within the tight
bound.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-b.md` B4 (sample, passed its conformance read against the v2 design); record `reviews/done-sweep/LGT-14.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### LGT-16 Froxel lighting volume

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | LGT-14 | todo |

**Scope.** Per view, lighting writes a low-resolution froxel irradiance volume (ambient plus a
dominant direction), published as `forward.lighting_volume` at group 2 binding 10. Lit particles
and fog read it in O(1), for weather-scale counts of lit particles, where VFX-07's per-vertex
`fwd_direct` stops scaling. Size M/L in the design; recorded as L until a person sizes it.

**Spec.** `reviews/vfx07-lit-particles-flipbooks.md`, Follow-up WPs.

### LGT-17 Reflection captures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-07 | todo |

**Scope.** Parallax-corrected cube-map captures, baked through `bake_probes`' cube renders and
prefiltered into a GGX mip chain by roughness, placed as box volumes with blend margins. The
resolve's specular ambient and SSR's miss fallback read the capture that covers the point, else the
L2 SH probes, else the sky. Whether LGT-14's forward probe binding also takes captures is decided in
this WP. LGT-04's design proposed this WP (then named LGT-14) and it was never filed. Off the
P3b → P4 gate. Filed by the LGT-04 done ruling (`reviews/done-sweep/conformance-ruling-3.md` C10).

**Tests.** `ssr_falls_back_to_the_capture_offscreen` (LGT-04 test 3's scene with a capture: `R_off`
matches the capture's prefiltered radiance, and is sharper than the L2 SH run by a stated measure);
`capture_prefilter_matches_the_ggx_integral` (CPU against the GPU mip); a bake determinism test.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("What to build" 12).

### LGT-18 Disc lights near their own plane

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | LGT-05 | done |

**Goal.** A disc light gives a finite result and no more than its true form factor (within a stated
bound) at points near its plane, on the GPU and the CPU twin. The design's guard ("when
`|n_l·(p − c)| < 1e-5` the disc gives 0") is in neither twin: WGSL `disc_integral` returns 0 only
when `abs(l) < 1e-12` (`euc_lighting/src/shaders.rs`:600), and `ltc.rs`:188 does the same. A
one-sided disc reaches the integral from in-plane points whose rounding comes out positive, the
horizon test passes for quantised normals, and a two-sided disc skips the one-sided test. In float32
the cubic's two small roots cancel against `shift`: in the plane the result reaches 8.1e-3 where the
true form factor is at most 7e-7. The design's 1e-5 guard alone will not cure that band. Off the
P3b → P4 gate. Filed by the LGT-05 done ruling (`reviews/done-sweep/conformance-ruling-4.md` N2, which has the numbers).
- Add the design's guard to `area_integral`'s disc branch and `ltc::integral`.
- Measure the f32 error band against an f64 twin.
- If the band reaches past 1e-5 m, propose a guard scaled to `|c − p|` in the PR, for a person or
  the delegate to approve: it changes a binding number.

**Tests.** `disc_in_its_plane_gives_zero` (a rotated disc, points within 1e-5 m of its plane, exactly
0 one- and two-sided); `disc_near_its_plane_tracks_f64` (offsets 1e-6 to 1e-2 m, finite and within
measured × 1.3 of the f64 result); on the GPU, test 6's scene asserts every floor pixel is finite.
N2's golden rule applies if a measured FLIP moves.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (area lights).

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Built (review).** Both twins have the design's guard: a disc gives 0 at points closer than `DISC_PLANE_GUARD_M` (1e-5 m) to its plane, in `ltc::integral` and WGSL `area_integral`. Measured against a new f64 twin of the disc path (`ltc.rs` tests, N2's sweep of 20,000 points per offset with the diffuse lobe and table lobes), the error band came from the cubic solver, not from where the guard sits: the trigonometric form gives the two small roots as differences against `shift`, and they cancel. Before, the largest |f32 − f64| was 8.6e-3 to 4.8e-2 at every offset from 0 to 1e-2 m. `cubic_roots` (both twins) now keeps the trigonometric root of largest magnitude and takes the other two from Vieta's formulas (their product −c0/R and sum (c1 − product)/R, solved stably). After that, the largest error is 1.3e-6 to 9.3e-6 at offsets from 3e-5 to 1e-3 m, 6.4e-5 at 1e-2 m and 5.9e-4 at 3e-3 m (one point near the horizon clip, about 0.1% of its value), with no non-finite results. So no guard scaled to `|c − p|` is proposed, and the binding 1e-5 m stays. Tests: `disc_in_its_plane_gives_zero` (a rotated disc, points within 1e-5 m of its plane, exactly 0 one- and two-sided through `area_radiance`), `disc_near_its_plane_tracks_f64` (offsets 1e-6 to 1e-2 m, finite and within the measured band × 1.3; the ignored `measure_disc_near_plane_band` prints it), and on the GPU test 6 (`area_lights_shade_as_the_cpu_twin_predicts`) asserts every floor pixel is finite. FLIP under N2's rule, lavapipe, before and after: rect_rough, rect_glossy, rect_metal and two_sided_vertical unchanged (full 0.0161, 0.0158, 0.0245, 0.0136; ROI 0.0226, 0.0243, 0.0402, 0.0220); disc_glossy full 0.0154 → 0.0157 (bound 0.021 holds, ×1.3 still rounds to it), ROI 0.0382 unchanged; the sign unchanged. No bound or tolerance moved.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B5, with the Done when line added; record `reviews/done-sweep/LGT-18.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

## Module rules for implementers

1. Every GPU lighting path has a CPU oracle or the path-traced reference to test against.
2. Lights are in physical units (lumens, lux, nits) everywhere.
3. Software-driver timings are not budgets.
