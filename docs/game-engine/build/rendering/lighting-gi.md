# Lighting and GI build spec (`euc_lighting`)

| | |
|---|---|
| Module spec | [rendering/lighting-gi.md](../../modules/rendering/lighting-gi.md) |
| Crates | `euc_lighting` (L3); `euc_lighting_bake` (L3, tool side: the probe bake as a cook step, LGT-07) |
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
  `bench_city_day`, which records only on a real GPU with timestamps (LGT-02, done).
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
- A lighting volume for forward passes: per view, L1 of the light at the centre of each cell of
  the subdivided light grid and the sun's visibility, published as `forward.lighting_volume`
  and read in O(1) by `fwd_volume_irradiance` (LGT-16, review).
- Shadow maps switch casters to their impostors by geometry's rule and band, measured from the
  view's camera, and draw them with geometry's impostor pipeline (LGT-19, done).
- `euc_lighting_bake`: `BakeScene`, a deterministic CPU path tracer and `ProbeBakeStep`
  (`euc.lighting.probe_bake`), which bakes L2 SH probe volumes in `ProbeVolume`'s format through
  the derived-data cache; goldens against the reference (LGT-07, review).
- `euc_lighting_bake`'s lightmaps: lightmap UV layout (`euc.lighting.lightmap_uvs`) and the
  atlas bake (`euc.lighting.lightmap_bake`): irradiance BC6H, directional term and shadow mask
  BC7, through the derived-data cache; goldens against the reference (LGT-20, review).
- Lightmaps at run time: atlases uploaded and receivers placed through `LightingHandle`, a
  lightmap pass into `lighting.lightmap`, lightmap indirect light under `r.gi.method = baked`
  and the shadow mask under `r.shadow.method = baked` (live), baked casters out of masked lights'
  maps, generated UVs written into meshes by `euc.lighting.lightmap_mesh`; GPU goldens against
  the CPU bake (LGT-21, review).
- Static shadows under `r.shadow.method = baked` for every receiver: probe volumes carry the
  mask's lights' visibility (`MPRB` v2), read by the resolve where no lightmap is, by forward
  surfaces (`fwd_probe_sun`) and by the lighting volume for the lights whose maps leave baked
  casters out; receivers drawn at every LOD that holds their layout (LGT-23, review).
- Reflection captures: baked by the CPU tracer and GGX-prefiltered as the cook step
  `euc.lighting.capture_bake` (`MRCP`), placed through `LightingHandle`, kept resident in a
  cube-array slot pool, blended per view and parallax-corrected in the resolve, SSR's fallback
  and the forward contract (LGT-17, review); stored and kept resident as BC6H by default,
  encoded by the texture cook's encoder, an eighth of the GPU memory (LGT-25, review); read at
  a roughness corrected for the distance to the box wall (LGT-28, review); rendered at run time
  as capture views a few faces a frame and GGX-prefiltered on the GPU into the same slots
  (LGT-24, review); baked with light terms and relit on the GPU when the sun and the sky change,
  with bench rows for capture faces, the prefilter, the encode and the relight (LGT-31, done).
- Baked time keys blended at run time: a keyed probe volume and keyed lightmap atlases read as
  the two keys nearest the sun by LGT-31's rule, probes through `lighting.probe_blend` and
  lightmaps in the lightmap pass, with only the pair on the GPU (LGT-36, done).
- Baked lighting streamed from cooked cells: `baked_lighting` and `baked_lighting_key` payloads
  written by the bake, each active cell's probes a page of one paged probe buffer found by
  position and blended across borders, its atlas and receivers placed, only the sun's pair of
  keys read (LGT-37, done).
- Mesh distance fields (`MSDF`, `euc.lighting.mesh_sdf`; LGT-08, done) and surface cards
  (`MCRD`, `euc.lighting.surface_cards`, with a coverage validator; LGT-29, done) as cook steps.
- Both cooked beside every static mesh of a cook through the asset pipeline's new
  `MeshProcessor` hook (`MeshGiProcessor`, `r.gi.mesh_*`, importer setting `gi_mesh`), with a
  size budget row over an engine-made corpus (4.9% against the 2% target; LGT-30, done).
- Every BC6H mode decoded, and two-region modes in the cook's encoder for baked captures,
  lightmaps and HDR textures (LGT-33, review); the GPU capture encoder writes them too, bit for
  bit the cook's on lavapipe, behind `r.gi.capture_bc6h_two_region` (LGT-34, done).
- SDF GI's surface cache: cards placed in an atlas within a budget, captured, lit each frame
  within an update budget by the sun and local lights shadowed through the mesh fields and one
  bounce read from the cards, a CPU twin and goldens at Medium and High; run under
  `r.gi.method = sdf` (or `hwrt`) for registered instances, read by nothing yet (LGT-09, review).
- SDF GI's radiance cache and global distance-field clipmap: four levels of a lower-bound distance
  clipmap composed from the mesh fields on the CPU, incremental within a budget, that every GI ray
  traces (the surface cache's walk replaced), and four levels of 8×8 octahedral probes around the
  camera, traced within a budget, kept across camera moves and origin shifts, read by the surface
  cache's escaped bounce rays; a CPU twin, 56.5 MiB at most (LGT-39, review).
- SDF GI's screen probes: probes placed on the depth buffer a tile of `r.gi.probe_spacing` pixels
  and adaptively at depth and normal edges, `r.gi.rays_per_probe` rays allotted by importance and
  doubled at disocclusions, traced through a closest-depth pyramid, then the clipmap's near field,
  then the radiance cache; filtered, projected to L1 SH and gathered at full resolution with
  plane weights, a bent normal and a clamped history into `lighting.screen_probes.diffuse`, read by
  nothing yet; a CPU twin, 148 MB at 1440p (LGT-40, done).
- SDF GI's gates: goldens at Medium and High against a checked-in path-traced reference, the
  response to a door opened and a lamp switched on, a sealed room beside a sunlit one with thin
  walls; and the leaks and lag they found fixed (the screen trace's hand-off, card selection on
  thin walls, visibility-weighted radiance cache reads, validity and the sky fallback, the
  specular without captures, the cache's schedule) (LGT-42, done); SDF GI brought to the
  spec's Medium golden (FLIP 0.095), the door's 4-frame response and the white furnace (within
  1.7%), with a 300-frame stability gate: probes' SH fitted to their exact irradiance, cards
  capturing the BRDF's reflectance, no double occlusion in the gather, the room's own specular,
  trusted cache reads, a tighter card ray origin and a bounce blend that follows large changes
  (LGT-44, done); SDF GI's High golden, light-switch response and temporal row measured to
  their causes, with
  two designs tried and not shipped (each broke a gate): the creases' bent normal and the
  probes' clamped history (LGT-45, done).; the screen probes' history held by a per-tile change test,
  back texels mirrored so thin walls do not leak, and the history rounded to halves without
  bias (LGT-46, done); the gather at the pixel's normal and the reference traced at 65,536
  samples (LGT-47, done).
- **Missing:** VSM and RT shadows, SDF GI's High golden at the spec's 0.05, the lamp's
  4-frame response and the temporal row pixel by pixel (LGT-51), HWRT GI, ReSTIR,
  the path-traced reference, captures from
  cooked cells (LGT-27) and traced reflections, IES and tube lights, night-city
  aggregation, half-res GTAO, runtime probe relighting, most of the agent surface,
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
| M1 | S | DIAG-05 | done |

**Goal.** A benchmark scene and `euc-verify` budget rows that record lighting pass times on a real GPU
when one is present (skipped on the software driver), so budgets stop being unmeasured.

**Tests.** The bench runs headless and writes its rows; skips cleanly without hardware.

**Done when.** `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** Software-driver timings never fail a budget.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 14, with `reviews/done-sweep/retro-b34-prs.md` §7 and Q6: the benches skip cleanly on a software rasteriser (`extra-b34.log` L960 to L996); carry: the real-GPU sample to VER-20 (P2); record `reviews/done-sweep/LGT-02.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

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

### LGT-07 Bake crate and the probe bake processor

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | APIPE-09 | done |

**Goal.** Baked lighting is cooked, not rendered at run time: a new tool-side crate,
`euc_lighting_bake`, bakes L2 SH probe volumes by path tracing a static scene on the CPU, as a
cook step through APIPE-09's step harness, so a volume is baked once per input and then read
from the derived-data cache, local or shared, by every machine. The bytes are the format the
runtime already loads (`ProbeVolume`), the bake is the same bytes on every machine and worker
count, and its lighting matches the path-traced reference (LGT-03). The outline's lightmaps and
`r.shadow.method = baked` are split off as LGT-20 and LGT-21, and bake scenes made from cooked
cell content as LGT-22 (see "Split" below).

**Read first.** Module spec: What to build item 15, "Baked fallback", "Light probes" under
"Phase 2 path", "Data formats" (baked GI), Task slicing step 6, invariant 1, Known traps (fudge
factors). Asset-pipeline spec: "Cook graph and cache keys", "Determinism rules"; APIPE-09's
Decisions (`CookStep`, `CookCtx`, `StepRunner`, `Determinism::Strict`). `euc_ddc/src/step.rs`.
`euc_env_render_cook` (ENV-21) as the pattern for a module's cook crate. `euc_lighting`:
`src/probes.rs` (`ShL2`, `ProbeVolume`, `to_bytes`, `from_bytes`, `project_cube`,
`bake_probes`), `src/reference.rs` (`RefScene`, `Bvh`, `trace_cpu`, `RefCamera`, the estimator)
and LGT-03's Built paragraph. The Built paragraphs of LGT-04, LGT-05 (emitter parts are left out
of probe bakes), LGT-19 and WPART-31 (shadow casters from other features, which a bake scene
will have to hold too).

**Change.** New `engine/crates/rendering/euc_lighting_bake/` (`side = "tool"`, `ships = false`,
`unsafe_code = "forbid"`, the determinism clippy denies; dependencies `euc_ddc`, `euc_lighting`,
`euc_math`, `thiserror`; dev-dependency `euc_lighting` with `reference`): `src/lib.rs` (settings,
the bake, the step, the cooker), `src/scene.rs` (the scene and its encoding), `src/trace.rs` (the
BVH and the estimator), `tests/goldens.rs`, `tests/cook.rs`. `engine/Cargo.toml` (member and
`[workspace.dependencies]`), `engine/layers.ron` (a layer-3 row and the peer edge
`("euc_lighting_bake", "euc_lighting")`; a protected file). `euc_lighting` is not changed. Docs:
the module spec's Implementation status, this build spec, `progress.md`.

**API.**

```rust
pub const PROBE_BAKE_STEP: &str = "euc.lighting.probe_bake";
pub const PROBE_BAKE_STEP_VERSION: u32 = 1;
pub const MAX_RAYS_PER_PROBE: u32 = 1 << 20;
pub const MAX_TRIANGLES: u32 = 1 << 24;   // also MAX_MATERIALS 1 << 16, MAX_POINT_LIGHTS 1 << 10

pub struct BakeMaterial { pub albedo: [f32; 3], pub emission: [f32; 3], pub one_sided: bool }
pub struct BakeSun { pub direction: [f32; 3], pub illuminance: [f32; 3] }   // lux
pub struct BakePoint { pub position: [f32; 3], pub intensity: [f32; 3] }    // candela
pub struct BakeScene {
    pub origin: WorldPos,                       // positions are f32 metres relative to it
    pub triangles: Vec<[[f32; 3]; 3]>, pub triangle_material: Vec<u32>,
    pub materials: Vec<BakeMaterial>,
    pub sky_upper: [f32; 3], pub sky_lower: [f32; 3],   // nits, SkyLight's two hemispheres
    pub sun: Option<BakeSun>, pub points: Vec<BakePoint>,
}
impl BakeScene {
    pub fn new(origin: WorldPos) -> Self;  pub fn with_sky(self, radiance: [f32; 3]) -> Self;
    pub fn material(&mut self, m: BakeMaterial) -> u32;
    pub fn triangle(..); pub fn quad(..); pub fn cuboid(..);   // cuboids wound to face out
    pub fn check(&self) -> Result<(), BakeError>;
    pub fn encode(&self) -> Vec<u8>;                              // "MBKS" v1
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError>;       // never panics
}
pub struct ProbeBakeSettings { pub origin: WorldPos, pub spacing_m: f32, pub dims: [u32; 3],
    pub rays_per_probe: u32, pub max_bounces: u32, pub buried_fraction: f32, pub seed: u32 }
impl ProbeBakeSettings { pub fn new(..) -> Self; pub fn with_rays(self, n: u32) -> Self;
    pub fn count(&self) -> u64; pub fn check(&self) -> Result<(), BakeError>;
    pub fn encode(&self) -> Vec<u8>; pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> }  // "MBKP" v1
pub fn bake_probe_volume(scene: &BakeScene, settings: &ProbeBakeSettings)
    -> Result<ProbeVolume, BakeError>;
pub struct ProbeBakeStep;                       // CookStep: inputs "scene", "probes"
pub struct ProbeBaker<'a> { pub runner: &'a StepRunner }
impl ProbeBaker<'_> {
    pub fn bake(&self, scene: &BakeScene, settings: &ProbeBakeSettings)
        -> Result<ProbeBakeCook, BakeError>;
    pub fn key(&self, scene: &BakeScene, settings: &ProbeBakeSettings) -> CacheKey;
}
pub struct ProbeBakeCook { pub volume: ProbeVolume, pub bytes: Vec<u8>, pub key: CacheKey,
    pub cache_hit: bool, pub verified: Option<bool> }
pub enum BakeError { BadScene(String), BadSettings(String), Step(StepError), Decode(LightingError) }
```

**Steps.**
1. The scene. Triangles with Lambertian materials (albedo, emitted radiance in nits from both
   sides), the sky's two hemispheres split at the horizon as `SkyLight` has them, a sun and point
   lights as delta lights, in the lighting module's units. Positions are `f32` relative to the
   scene's `WorldPos` origin, so a cell far out keeps its precision. `check` refuses non-finite
   values, out-of-range albedo, negative radiance, a material index that is not there and
   oversized lists; the encoding is little-endian and versioned, and `decode` refuses truncated,
   damaged or trailing bytes without panicking and without allocating for a damaged count.
2. The tracer. A median-split BVH (ties in index order) and one estimator: from a point along a
   direction, emission where the path hits it, the sun and the point lights by shadow rays at
   every bounce, one emissive triangle (picked by area times luminance) sampled by a shadow ray
   at every bounce and weighted against the bounce that would hit it by the power heuristic,
   cosine-weighted bounces, Russian roulette from the fourth bounce. Both sides of every surface
   are lit, as in the reference.
3. Determinism. Only `f32` add, subtract, multiply, divide, square root, min and max, and integer
   hashing (the reference's PCG): directions are drawn by rejection from a square or cube and
   normalised, never through `sin` and `cos`, whose results differ between C libraries. Each
   probe has its own random numbers from (probe index, ray, seed). So the step is `Strict`.
4. A probe. `rays_per_probe` directions uniform on the sphere, each a full path, projected onto
   L2 SH with weight 4π / N. A probe holds all the light arriving at it but the direct sun and
   point lights, which the resolve adds itself; that is what the reference's camera rays see.
   A probe is invalid when more than `buried_fraction` of its first hits are the back of a
   one-sided surface or nearer than a tenth of the spacing.
5. The step. `ProbeBakeStep` decodes `scene` and `probes`, bakes the probes through
   `CookCtx::par_map` (joined in order) and returns `ProbeVolume::to_bytes`; a volume whose
   probes are all buried bakes with a warning. `ProbeBaker` runs it on a cook's `StepRunner`.
   `bake_probe_volume` is the same bake on the calling thread, bit for bit.
6. `euc_lighting::bake_probes` (cube maps rendered through the live renderer) stays where it is,
   as the in-editor preview: it shades with everything the renderer has, but its bytes depend on
   the GPU, so it cannot be a strict cook step.

**Tests.** `tests/goldens.rs`, each bake against the reference's cube map at the probe (six 90°
faces of 8² texels at 192 paths a texel through `trace_cpu`, projected by `project_cube`), the
worst irradiance difference over ten normals and three channels, relative to the brightest:
`cornell_box_probe_matches_the_reference` (emissive triangles; within 5%),
`sunlit_yard_probe_matches_the_reference` (sun, sky, bounce off walls; 3%),
`lamp_lit_room_probe_matches_the_reference` (point lights in a closed room; 4%). Analytic:
`closed_furnace_converges_to_emission_over_one_minus_albedo` (mean within 0.5%, irradiance
within 2%: emitter sampling and its weights conserve energy), `an_empty_scene_holds_its_two_tone_sky`
(against `hemisphere_irradiance`), `probes_inside_solids_or_against_walls_are_invalid`.
`tests/cook.rs`: `the_cooked_volume_is_the_bake_on_any_worker_count` (four workers double-cooked,
three workers in another cache, one worker a hit; the bytes equal `bake_probe_volume`'s, load
with `ProbeVolume::from_bytes`, and every input changes the key), `the_bake_bytes_are_pinned`,
`scenes_and_settings_round_trip_and_damage_never_panics`,
`bad_scenes_and_settings_are_refused_with_a_reason`. Unit tests: random directions and cosine
samples, the BVH against brute force.

**Settings.** None. Bake quality is the step's input (`ProbeBakeSettings`), part of the cache key;
`light.bake`'s quality presets come with LGT-22.

**Done when.** `cargo test -p euc_lighting_bake`, `cargo run -p xtask -- check-deps`,
`check-server` and `cargo run -p xtask -- ci` pass.

**Review.** No `sin`, `cos`, `exp`, `log` or `powf` in the tracer; no map with a default hasher;
the step reads nothing but its inputs. The goldens' tolerances are not tuned by fudge factors:
the furnace holds the mean to 0.5%. `euc_lighting` does not depend on its baker, and no game or
server crate links `euc_lighting_bake`.

**Split.** The outline's scope is three pieces; this WP is the first.
- LGT-20: lightmap UVs, the per-cell atlas and the texel bake (the same tracer, a new step).
- LGT-21: lightmaps at run time and `r.shadow.method = baked` for low-end hardware.
- LGT-22: bake scenes from cooked cell content, probe placement per cell and time of day, and the
  `light.bake` tool, so a game's world is baked by the cook.

**Built (review).** As above. Provisional on: nothing (APIPE-09 is `done`). Choices made here (the
owner delegated design decisions; no Open section is marked Decided):
- **The cooked bake is a CPU path tracer, not the GPU cube-map bake moved.** The outline said to
  move the baker. `bake_probes` renders through the live renderer, so its bytes depend on the GPU
  and driver, and a cook step whose bytes differ between machines cannot be shared through the
  cache or pass the double-cook. The bake that ships is therefore a CPU tracer, and `bake_probes`
  stays in `euc_lighting` as the editor's preview (moving it would have meant publishing the
  feature's `begin_bake` and `end_bake` for no gain). The spec's "GPU path-traced bake" can come
  back later as a `PerHost` step or a preview; the CPU bake is the reference it must match.
- **Strict determinism by construction.** No transcendental functions in the tracer: directions by
  rejection from a square or cube (Malley's method for cosine samples), so every operation is
  correctly rounded and the bytes are the same on every machine, not just every run. The f16
  packing in `ProbeVolume::to_bytes` calls `log2`, but its result is unchanged by a log2 that is one
  unit off near a power of two (it renormalises the mantissa), so it does not break this.
  `the_bake_bytes_are_pinned` holds the bytes of a small bake, so a change to the tracer is seen
  and must bump `PROBE_BAKE_STEP_VERSION`; it passed in both debug and release builds here.
- **Its own tracer, not the reference's.** The reference is behind a feature that keeps it off
  shipping paths, and its estimator uses `sin` and `cos`. The bake's tracer is written separately
  (it borrows the reference's BVH shape and PCG hash), which also makes the goldens a comparison
  of two implementations rather than one with itself. The bake samples emissive triangles by
  shadow rays with MIS, which the reference does not, so they agree only where both converge.
- **Lambertian only, and no spot or area lights in a bake scene.** Probes hold low-frequency
  diffuse light; a glossy surface's view-dependent radiance does not belong in them. Spot and
  area lights are added when LGT-22 builds scenes from levels that have them.
- **Validity by back faces and nearness.** A one-sided material marks the outside of a solid, so a
  probe inside it sees back faces; the nearness rule is the preview bake's (a tenth of the
  spacing), so the two bakes agree on what counts as buried.
- **No settings.** Quality is the step's input and part of its key; presets for `light.bake` come
  with LGT-22.

Still open:
- Lightmaps, the `baked` shadow method and bake scenes from cooked content: LGT-20, LGT-21 and
  LGT-22 (P4, outline).
- No benchmark of the bake's time yet; with 4,096 rays a probe it is CPU-bound and scales with
  workers. A budget row belongs with LGT-22, when real cells are baked.
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch27-ruling-B.md A1. `engine/layers.ron` gains the row `euc_lighting_bake: 3` and the peer edge
  `("euc_lighting_bake", "euc_lighting")` (protected file).
- Person check (delegated, Decision Maker, 2026-11-28): accepted (the Decision Maker's answer on part B): the bake's bytes are pinned exactly here, so the tolerances bound only the comparison against the analytic reference; if another platform's bytes differ, re-check them against that run. The golden tolerances (5%, 3%, 4% of the brightest irradiance) against the reference.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23. Run `the_bake_bytes_are_pinned` on another platform (Windows or macOS, another CPU) to confirm
  the bake's bytes are the same there.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #676 retro-reviewed and clear (`reviews/done-sweep/retro-LGT-07.md`) and its `engine/layers.ron` rows approved (A1); the golden tolerances accepted; carry: the pinned bake bytes on another platform to VER-23; record `reviews/done-sweep/LGT-07.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### LGT-08 Surface cards and mesh SDFs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | LGT-07 | done |

**Goal.** The software-traced GI of LGT-09 needs two things cooked per mesh: a signed distance
field to trace against, and surface cards to cache lighting on. This WP builds the first and
the part the second rests on: a mesh distance field format the runtime reads (`MeshSdf`, `MSDF`
v1, in `euc_lighting` beside `ProbeVolume`) and the cook step that makes it from a cooked mesh,
`euc.lighting.mesh_sdf`, in `euc_lighting_bake`. The field is the format the spec names, sparse
8³ `R8_SNORM` bricks under a brick index, and it is `Strict`: the same bytes on every machine and
worker count. Surface card placement and attaching both steps to every mesh cook are split off
as LGT-29 and LGT-30 (see "Split" below), ordered by value: the SDF is what LGT-09's Medium tier
traces first, and its global clipmap is built from these fields.

**Read first.** Module spec: "Global illumination" (SDF trace, surface cache), "Data formats and
schemas" (surface cards, mesh distance fields), Task slicing step 8, Risks (card coverage on odd
topology), invariant 1. Asset-pipeline spec: "Cook graph and cache keys", "Determinism rules";
APIPE-09's Decisions (`CookStep`, `CookCtx::par_map`, `StepRunner`, `Determinism::Strict`). The
Built paragraphs of LGT-07 (the tracer's determinism rules), LGT-20 and LGT-21 (a step whose input
is a cooked `MSH2` mesh: `euc.lighting.lightmap_mesh`), LGT-23 and LGT-17, LGT-25, LGT-28 (formats
in `euc_lighting`, bakes in `euc_lighting_bake`). `euc_lighting_bake/src/trace.rs` (the BVH,
`Rng`), `src/mesh.rs`; `euc_asset_pipeline::decode_cooked_mesh`; `euc_lighting/src/captures.rs`
(`to_bytes`, `from_bytes`).

**Change.** `euc_lighting`: new `src/mesh_sdf.rs` (the format and its CPU sampler), exported from
`lib.rs`, and `LightingError::BadMeshSdf`. `euc_lighting_bake`: new `src/sdf.rs` (settings, the
generator, the step, the cooker); `src/trace.rs` gains a closest-point query on the BVH and an
exact point–triangle distance (the ray query is unchanged); `tests/mesh_sdf.rs`. No new crate,
no new dependency, no shader, PSO or material hash change, no storage buffer anywhere. Docs: the
module spec's Implementation status, this build spec, `progress.md`.

**API.**

```rust
// euc_lighting::mesh_sdf
pub const MESH_SDF_BRICK: u32 = 8;            // samples a brick side
pub const MESH_SDF_BRICK_CELLS: u32 = 7;      // cells a brick side: neighbours share a face
pub const MESH_SDF_EMPTY: u32 = 1 << 31;      // index entry: no brick
pub const MESH_SDF_INSIDE: u32 = 1 << 30;     // with EMPTY: the brick's region is inside
pub const MAX_MESH_SDF_BRICKS: u32 = 1 << 18; // per axis product of the brick grid
pub struct MeshSdf {
    pub mesh_min: [f32; 3], pub mesh_max: [f32; 3],   // the mesh's own bounds, mesh space
    pub lattice_min: [f32; 3],                         // sample (0, 0, 0), mesh space
    pub voxel: f32,                                    // sample spacing, mesh units
    pub band_voxels: f32,                              // snorm ±1 is ±band_voxels * voxel
    pub two_sided: bool,                               // unsigned field
    pub bricks: [u32; 3],                              // brick grid
    pub index: Vec<u32>,                               // per brick, x fastest
    pub data: Vec<i8>,                                 // 512 per stored brick, x fastest
}
impl MeshSdf {
    pub fn brick_count(&self) -> u32;  pub fn samples(&self) -> [u32; 3];
    pub fn sample(&self, p: [f32; 3]) -> f32;          // the CPU twin of a GPU read
    pub fn to_bytes(&self) -> Vec<u8>;                 // "MSDF" v1
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LightingError>;   // never panics
}

// euc_lighting_bake
pub const MESH_SDF_STEP: &str = "euc.lighting.mesh_sdf";
pub const MESH_SDF_STEP_VERSION: u32 = 1;
pub struct MeshSdfSettings { pub voxels_per_m: f32, pub min_resolution: u32,
    pub max_resolution: u32, pub band_voxels: f32, pub two_sided: bool,
    pub inside_fraction: f32 }
impl MeshSdfSettings { pub fn check(&self) -> Result<(), BakeError>;
    pub fn encode(&self) -> Vec<u8>; pub fn decode(b: &[u8]) -> Result<Self, BakeError> } // "MSDS" v1
pub fn bake_mesh_sdf(positions: &[[f32; 3]], indices: &[u32], settings: &MeshSdfSettings)
    -> Result<MeshSdf, BakeError>;
pub struct MeshSdfStep;                        // CookStep: inputs "mesh" (MSH2), "sdf"
pub struct MeshSdfBaker<'a> { pub runner: &'a StepRunner }
impl MeshSdfBaker<'_> {
    pub fn bake(&self, mesh: &[u8], settings: &MeshSdfSettings) -> Result<MeshSdfCook, BakeError>;
    pub fn key(&self, mesh: &[u8], settings: &MeshSdfSettings) -> CacheKey;
}
pub struct MeshSdfCook { pub sdf: MeshSdf, pub bytes: Vec<u8>, pub key: CacheKey,
    pub cache_hit: bool, pub verified: Option<bool> }
```

**Steps.**
1. The lattice. The mesh's bounds, widened on every side by `band_voxels + 1` voxels so the band
   around every surface fits. The voxel is the longest side over a resolution of
   `ceil(side * voxels_per_m)` clamped to `[min_resolution, max_resolution]`, so a field's cost
   grows with the mesh's size and is capped. Samples sit on lattice points; a brick is 8³
   samples spanning 7 cells, so neighbouring bricks repeat their shared face and a trilinear read
   never needs two bricks (one fetch on the GPU, one atlas slot a brick).
2. Distances. The unsigned distance of a sample is the exact distance to the nearest triangle
   (Ericson's closest point, through a closest-point walk of the bake's BVH). The sign is a vote:
   the step's fixed set of 32 directions (the tracer's `Rng`, drawn once) is cast from the
   sample, and the sample is inside when more than `inside_fraction` of them first hit a back face.
   A vote, not the pseudo-normal of the nearest feature, so meshes with holes and stray faces
   still get a usable sign (the spec's risk: generated meshes with odd topology). `two_sided`
   meshes (foliage cards, cloth) store an unsigned field and cast no rays.
3. Sparsity. A brick is tested first by its centre: if the centre's distance less the brick's
   half diagonal is at least the band, no point in it is within the band and it is empty. Otherwise
   its 512 samples are evaluated, and it is kept when any is within the band. An empty brick's
   index entry holds its side (inside or outside) and a conservative lower bound of the distance
   anywhere in it, in whole voxels, so a tracer can step over it. Samples are quantised to
   `round(clamp(d / (band * voxel), -1, 1) * 127)`.
4. Determinism. As LGT-07: `f32` add, subtract, multiply, divide, square root, min, max and round
   only; bricks made through `CookCtx::par_map` and joined in order; `bake_mesh_sdf` is the same
   bake on the calling thread, bit for bit.
5. The step. `MeshSdfStep` decodes `mesh` (a cooked `MSH2`; positions and indices only, so normals,
   UVs and meshlets do not change the key's result) and `sdf`, and returns `MeshSdf::to_bytes`. A
   mesh with no triangles or no area is refused with a reason. `MeshSdfBaker` runs it on a cook's
   `StepRunner`.

**Tests.** `tests/mesh_sdf.rs`: `a_sphere_field_matches_the_mesh_distance` (an icosphere,
every sample in the band within the quantisation step plus the facet error, signs right
everywhere), `a_box_field_matches_the_analytic_distance` (interior, faces, edges and corners;
`sample` between lattice points within half a voxel), `an_open_mesh_still_gets_a_sign` (a box
with one face missing: inside samples away from the hole are negative),
`a_two_sided_field_is_unsigned`, `the_cooked_field_is_the_bake_on_any_worker_count` (four workers
double-cooked, three in another cache, one a hit; equal to `bake_mesh_sdf`; every input changes
the key; normals and UVs do not change the bytes), `the_field_bytes_are_pinned`,
`fields_and_settings_round_trip_and_damage_never_panics`, `bad_meshes_and_settings_are_refused`,
`fields_stay_within_the_size_budget` (the size of a field against its cooked mesh's, reported,
and the brick count against the surface-area bound). Unit tests: point–triangle distance against
brute force over a dense set of points, the closest-point walk against brute force, the empty
brick bound against brute force.

**Settings.** None. The field's quality is the step's input (`MeshSdfSettings`), part of its key,
as LGT-07's bake quality is. Per-project defaults for the mesh cook come with LGT-30.

**Done when.** `cargo test -p euc_lighting_bake`, `cargo test -p euc_lighting --lib`,
`cargo run -p xtask -- check-deps`, `check-server` and `cargo run -p xtask -- ci` pass.

**Review.** No `sin`, `cos`, `exp`, `log` or `powf` in the generator; no map with a default
hasher; the step reads nothing but its inputs. `from_bytes` refuses truncated, damaged and
trailing bytes, an index entry naming a brick that is not there, and a grid over the cap, without
allocating for a damaged count. The sign vote is not tuned per test.

**Split.** The outline's scope is three pieces; this WP is the first.
- LGT-29: surface card placement as a cook step: up to six axis-aligned cards per mesh LOD
  (`{card_count u8, cards: [{obb, axis, resolution_log2}]}` beside `ClusterMesh`), the coverage
  validator (fewer than 80% of the surface seen by a card falls back to SDF hit lighting), goldens.
- LGT-30: the mesh SDF and card steps run for every static mesh in the asset cook, with the mesh
  importer's settings and a budget row for their size over a real corpus; far-field mips if
  LGT-09's tracer needs them.

**Built (review).** The mesh distance field part, as above: `euc_lighting::mesh_sdf` (`MeshSdf`,
`MSDF` v1, `sample` as the CPU twin, `LightingError::BadMeshSdf`) and `euc_lighting_bake`'s
`euc.lighting.mesh_sdf` step (`MeshSdfSettings` as `MSDS` v1, `bake_mesh_sdf`, `MeshSdfStep`,
`MeshSdfBaker`), with a closest-point walk and Ericson's point–triangle distance added to the
bake's BVH (its ray query is unchanged, so no other bake's bytes change). No shader, PSO,
material hash, binding or storage buffer changes; no new crate or dependency. Provisional on:
LGT-07 (review). Choices made here (the owner delegated design decisions; no Open section is
marked Decided):
- **The SDF first, cards second.** LGT-09's Medium tier traces the distance field before it
  reads any card, and the global clipmap is composed from these fields; cards need the cluster
  LODs' cook and a coverage validator, a piece of their own (LGT-29).
- **The format lives with the runtime.** As `ProbeVolume`, `Lightmap` and `ReflectionCapture`
  do, so a game reads fields without the bake crate.
- **Bricks of 8³ samples spanning 7 cells.** Neighbours repeat their shared face, so a
  trilinear read is one brick (one atlas slot and one fetch on the GPU) at the cost of
  (8/7)³ ≈ 1.49 times the samples. The spec's 8³ `R8_SNORM` bricks are kept; the band is
  `band_voxels` (default 4) voxels, so a snorm step is 1/32 of a voxel.
- **Empty bricks carry a bound.** An empty brick's entry holds its side and a conservative
  lower bound of the distance anywhere in it, in whole voxels (from its centre's exact distance
  less its half diagonal, or the band less half a cell diagonal when its samples rule it out),
  so a tracer steps over it without a far-field mip. Mips stay with LGT-30 if LGT-09 needs them.
- **Sign by a vote of 32 fixed rays, back faces against `inside_fraction` (0.25).** The
  pseudo-normal of the nearest feature needs a watertight, consistently wound mesh; the vote
  gives the open box its inside (tested) and degrades gracefully on stray faces, the spec's risk
  for generated meshes. The directions come from the tracer's PCG and rejection sampling with a
  fixed seed that is part of the step's version, not an input. `two_sided` meshes get an
  unsigned field and cast no rays.
- **Resolution from size, clamped.** `ceil(longest side × voxels_per_m)` (8 a metre) in
  `[min_resolution, max_resolution]` (8 to 64; at most 256), so small props stay cheap and large
  ones are capped. The field is in the mesh's own space; instance scale is the tracer's.
- **Inputs are the cooked mesh's positions and triangles only.** Normals, UVs and meshlets do not
  change the bytes (tested), though they change the key, since the step's input is the `MSH2`.
- **Determinism as LGT-07:** only correctly rounded `f32` operations, `round` and `floor`, bricks
  through `CookCtx::par_map` joined in order. `the_field_bytes_are_pinned` passed in debug and
  release builds here.
- **No settings.** Field quality is the step's input and part of its key; per-project defaults
  come with LGT-30, where the mesh cook runs the step.

Measured here (4 vCPU container, release, one thread): a signed field at 64 cells for a
1,280-triangle unit sphere takes 5.4 s (364k samples, 32 rays each) and is 369 KB, 711 of 1,331
bricks stored. A field is a shell of bricks around the surface: its size grows with the surface
area in voxels, not with the triangle count. So the spec's "≤ 2% of mesh cooked size on average"
holds only for dense meshes (millions of triangles at a 64-cell cap); a low-poly prop's field is
larger than the prop. `fields_stay_within_the_size_budget` checks the shell bound, not the 2%.

Still open:
- Surface card placement (LGT-29) and the steps run for every static mesh in the asset cook,
  with a size budget row over a real corpus (LGT-30), both P4 outline. LGT-09 now also depends
  on LGT-29.
- The spec's 2% size target against real content: LGT-30 measures it; if it fails, the default
  density or brick format changes there (an R8 field cannot be smaller than its shell).
- Generation time: about 15 µs a sample on one thread, dominated by the sign vote; a cook farm
  spreads bricks over workers. If LGT-30's corpus finds it too slow, the vote can be shared by a
  flood fill from voted seeds (the bytes would change, with the step's version).
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check:
- (Delegated, Decision Maker, 2026-11-28: carried to VER-23, reviews/done-sweep/batch30-ruling.md P1.) Run `the_field_bytes_are_pinned` on another platform (Windows or macOS, another CPU) to confirm
  the field's bytes are the same there.
- The size budget: whether the spec's 2% stands as an average over content or should be restated
  per surface area (an Open-section question for a person, not decided here).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 14; the Tests line's sphere test name corrected; carry: `the_field_bytes_are_pinned` on ARM and Windows to VER-23 (P1); record `reviews/done-sweep/LGT-08.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### LGT-09 SDF real-time GI

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | LGT-08, LGT-29, LGT-03 | done |

**Goal.** The Medium tier's real-time GI (module spec, "Global illumination") is three pieces:
a surface cache of lit cards, a radiance cache of world-space probes, and screen probes that
gather from both. This WP builds the first, which the other two read: the **surface cache**.
Every registered mesh instance's cards (LGT-29's `MeshCards`) get a rectangle of a card atlas
sized from a memory budget; each card's material attributes (albedo, emissive, normal, depth
in the card's box) are captured once and uploaded when it becomes resident; and each frame,
within an update budget in texels, the most needed cards are relit on the GPU: direct light from
the sun and the local point and spot lights, each shadowed by a ray through the scene's mesh
distance fields (LGT-08's `MeshSdf`), plus one bounce of indirect light from rays traced through
the same fields that read the radiance of the cards they hit (the previous frame's, so bounces
accumulate over frames) or the sky where they miss. The result is a radiance atlas and the
buffers that describe it, published in the render graph with WGSL to trace and read them: the
API the radiance cache (LGT-39) and hit lighting (LGT-10) build on. A CPU twin runs the same
update for tests. The resolve, the screen-space GI and every existing pass are unchanged; the
cache runs only when GI instances are registered and `r.gi.method` is `sdf` (or `hwrt`, which
falls back to software tracing until LGT-10).

The outline's XL is split (see "Split" below): the radiance cache (LGT-39), screen probes
(LGT-40), the integration with the baked fallback and tier selection (LGT-41) and the response
and leaking gates (LGT-42) are new P4 outline WPs.

**Read first.** Module spec: "Global illumination" (items 2 to 5), "Threading and memory"
(the 256 MB atlas), "Performance budgets" ("Surface cache + radiance cache update"), "Data
formats and schemas" (surface cards, mesh distance fields, `r.gi.surface_cache_budget`), Task
slicing step 9, invariant 1 (camera-relative). LGT-08's and LGT-29's API and Built paragraphs
(`MeshSdf::sample` is the GPU read's twin; `MeshCards`, `CardAxis::uv_axes`). LGT-21, LGT-36,
LGT-37 and LGT-27's Built paragraphs (the baked fallback this GI blends with in LGT-41). The
renderer spec's render graph (imported resources, per-view scopes, `InsertionPoint`,
`PassKind::Compute`). `euc_lighting/src/probe_keys.rs` (a once-a-frame compute pass added from
`LightingFeature::build`), `src/gpu.rs`, `src/lights.rs` (`GpuLight::pack`), `src/settings.rs`.

**Change.** `euc_lighting`: new `src/surface_cache.rs` (the scene, the capture, the atlas, the
residency and the schedule, the CPU twin) and `src/surface_cache_gpu.rs` (buffers, uploads, the
two compute passes and their WGSL), exported from `lib.rs`; `LightingHandle` gains the scene's
methods; `LightingFeature::build` adds the cache's passes once a frame, before the first view's
passes; `settings.rs` reads four new keys and `r.gi.surface_cache_budget`. New tests in
`tests/surface_cache.rs` and goldens in `tests/goldens/`. **No change to any existing shader,
pipeline, binding or material hash**: the cache's two pipelines are new and run only when it is
on. No new crate, dependency or layer edge. Docs: the module spec's Implementation status,
this build spec, `lighting-gi.settings.ron`, `progress.md`.

**API.**

```rust
// euc_lighting::surface_cache
pub const SURFACE_CACHE_TILE: u32 = 8;               // texels a side of an update tile
pub const SURFACE_CACHE_BYTES_PER_TEXEL: u64 = 60;   // every atlas a texel holds
pub const SURFACE_CACHE_TRACE_M: f32 = 200.0;        // longest shadow and bounce ray
pub const MAX_GI_INSTANCES: usize = 4096;
pub const BOUNCE_DIRECTIONS: usize = 64;             // the fixed cosine-weighted set
pub struct CardTexel { pub albedo: [f32; 3], pub emissive: [f32; 3], pub normal: [f32; 3],
    pub depth: f32, pub valid: bool }                // mesh space; depth 0 at the card's face
pub struct CardCapture { pub size: [u32; 2], pub texels: Vec<CardTexel> }
pub fn capture_cards(positions: &[[f32; 3]], indices: &[u32], albedo: &[[f32; 3]],
    emissive: &[[f32; 3]], cards: &MeshCards) -> Result<Vec<CardCapture>, LightingError>;
pub struct GiMeshDesc { pub cards: MeshCards, pub sdf: MeshSdf, pub captures: Vec<CardCapture> }
pub struct GiMeshId(pub u32);
pub struct GiInstance { pub mesh: GiMeshId, pub position: WorldPos, pub rotation: Quat,
    pub scale: f32 }
pub struct CardAtlas;                                // a 2D binary buddy over power-of-two rects
impl CardAtlas { pub fn new(size: [u32; 2]) -> Self; pub fn size(&self) -> [u32; 2];
    pub fn alloc(&mut self, size: [u32; 2]) -> Option<[u32; 2]>;
    pub fn free(&mut self, at: [u32; 2], size: [u32; 2]); pub fn free_texels(&self) -> u64 }
pub fn atlas_size_for_budget(budget_mb: u32) -> [u32; 2];
pub struct SurfaceCacheSettings { pub budget_mb: u32, pub update_texels: u32,
    pub lod_bias: u32, pub bounce_rays: u32, pub lod_distance_m: f32 }
impl SurfaceCacheSettings { pub fn from_lighting(s: &LightingSettings) -> Self }
pub struct CacheLighting { pub sun: Option<SunState>, pub sky: ([f32; 3], [f32; 3]),
    pub lights: Vec<LightDesc> }
pub struct ResidentCard { pub instance: u64, pub axis: CardAxis, pub at: [u32; 2],
    pub size: [u32; 2], pub level: u32, pub lit: bool }
pub struct FramePlan { pub frame: u64, pub origin: WorldPos, pub uploads: Vec<usize>,
    pub updates: Vec<usize>, pub tiles: Vec<[u32; 4]>, pub texels: u64 }
pub struct SurfaceCacheStats { pub meshes: u32, pub instances: u32, pub resident_cards: u32,
    pub dropped_cards: u32, pub atlas_texels: u64, pub used_texels: u64,
    pub updated_texels: u64, pub uploads: u64, pub frames: u64 }
pub struct SurfaceCache;
impl SurfaceCache {
    pub fn new(settings: SurfaceCacheSettings) -> Self;
    pub fn add_mesh(&mut self, desc: GiMeshDesc) -> Result<GiMeshId, LightingError>;
    pub fn remove_mesh(&mut self, id: GiMeshId);     // and its instances
    pub fn set_instance(&mut self, key: u64, instance: GiInstance) -> Result<(), LightingError>;
    pub fn remove_instance(&mut self, key: u64);
    pub fn set_settings(&mut self, settings: SurfaceCacheSettings);
    pub fn plan(&mut self, camera: WorldPos) -> FramePlan;   // residency, then the schedule
    pub fn cards(&self) -> &[ResidentCard];          // the layout, in a fixed order
    pub fn stats(&self) -> SurfaceCacheStats;
}
pub struct CpuSurfaceCache;                          // the twin of the GPU atlas
impl CpuSurfaceCache { pub fn new(cache: &SurfaceCache) -> Self;
    pub fn apply(&mut self, cache: &SurfaceCache, plan: &FramePlan, lighting: &CacheLighting);
    pub fn radiance(&self) -> &[[f32; 4]]; pub fn irradiance(&self) -> (&[[f32; 4]], &[[f32; 4]]) }

// euc_lighting (graph names and WGSL the radiance cache reads)
pub const SURFACE_CACHE_LIGHT_PASS: &str = "lighting.surface_cache_light";
pub const SURFACE_CACHE_COMBINE_PASS: &str = "lighting.surface_cache_combine";
pub const SURFACE_CACHE_RADIANCE: &str = "lighting.surface_cache.radiance"; // Rgba16Float atlas
pub const SURFACE_CACHE_SCENE: &str = "lighting.surface_cache.scene";       // instances, cards
pub const SURFACE_CACHE_SDF: &str = "lighting.surface_cache.sdf";           // fields, bricks
pub const SURFACE_CACHE_TRACE_WGSL: &str;            // sdf_trace(), card_radiance()

// LightingHandle
pub fn add_gi_mesh(&self, desc: GiMeshDesc) -> Result<GiMeshId, LightingError>;
pub fn remove_gi_mesh(&self, id: GiMeshId);
pub fn set_gi_instance(&self, key: u64, instance: GiInstance) -> Result<(), LightingError>;
pub fn remove_gi_instance(&self, key: u64);
pub fn surface_cache_stats(&self) -> SurfaceCacheStats;
pub fn read_surface_cache(&self, device: &Device) -> Result<Vec<[f32; 4]>, LightingError>;
```

**Steps.**
1. Capture. `capture_cards` looks along each card's axis from its outer face, one ray a texel
   centre at the card's cooked resolution: the first triangle hit gives the texel's albedo and
   emissive (per triangle), its geometric normal in mesh space and its depth into the box
   (0 at the face, 1 at the far side); a texel that hits nothing or a back face is not valid.
   Triangles are binned by their projected bounds into the card's texel grid, so each ray tests
   only those over it. A game supplies per-triangle albedo and emissive (a material capture
   through the material graph on the GPU is LGT-41's or later; the spec captures cards at cook
   time, and this function is what a cook step would call).
2. The atlas. Its size is the largest power-of-two rectangle (square, or twice as wide) whose
   texels fit `r.gi.surface_cache_budget` at 60 bytes a texel: albedo `Rgba8Unorm`, normal and
   depth `Rgba16Float`, emissive `Rgba16Float`, radiance `Rgba16Float`, and direct and indirect
   irradiance as `vec4<f32>` each in a storage buffer (256 MB: 2048²). A 2D binary buddy hands
   out power-of-two rectangles: a free node splits across its longer side until it is the size
   asked for, the lowest free address of that size is taken first, and buddies merge when both
   are free, so the layout depends only on the order of allocations.
3. Residency. Each frame, before scheduling, each instance's level is
   `lod_bias + floor(log2(distance / lod_distance_m))` (0 when nearer), clamped so no card side
   drops under 4 texels, with a hysteresis of 25% of the distance so a camera on a boundary
   does not flip it. Instances whose level changed, or that left, free their rectangles; then
   the instances without rectangles allocate, nearest first (ties by key), each card at its
   cooked resolution halved `level` times; when the atlas is full a card tries coarser levels,
   then evicts the farthest resident instance that is farther than it and tries again, else it is
   dropped (counted in `dropped_cards`). A newly resident card's capture is box-filtered down to
   its level (normals renormalised, depth and colour averaged over valid texels, valid where at
   least half are) and uploaded.
4. Scheduling. A card's priority is `(age + 1) × 1024 / (16 + distance in metres)`, where age is
   the frames since it was last lit, and a never-lit card goes first. Cards are taken in
   priority order (ties by instance key and axis) until the next would pass
   `r.gi.surface_cache_update_texels`; at least one card is lit each frame. Each card is cut
   into 8×8 tiles, the dispatch list.
5. Light. `lighting.surface_cache_light` runs a thread a texel of each tile: the texel's world
   position (camera-relative to the plan's origin) and normal from its card's box, its depth
   and its instance's transform; direct irradiance from the sun (`N·L × lux`) and each point and
   spot light in range (the resolve's window and cone), each times a shadow ray through the
   distance fields; and indirect irradiance as π times the mean radiance of `bounce_rays` rays
   from the fixed set of 64 cosine-weighted directions about the normal (rotated by the texel
   and the frame), each traced through the fields to its first hit, whose radiance is the
   previous frame's at the hit card's texel (the instance's lit card facing the hit normal best,
   whose captured depth there is within two voxels of the hit), else none; a miss reads the
   sky's hemisphere radiance. Indirect light is a running mean: the first update writes it, later
   ones move halfway to the new estimate. `lighting.surface_cache_combine` writes radiance
   `albedo × (direct + indirect) / π + emissive` into the radiance atlas.
6. The trace. For each instance whose field's lattice box the ray crosses (in the instance's
   mesh space, distances scaled), sphere-trace from the box entry: at most 64 steps a field, a
   step the sampled distance or a quarter voxel, a hit under a quarter voxel; empty bricks step
   by their bound; the nearest hit over every instance wins. The normal at a hit is the field's
   central difference. Rays start two voxels off the surface along its normal. Instances are
   walked in a list (no acceleration structure yet: the global distance-field clipmap is
   LGT-39's), so the cost is linear in instances and `MAX_GI_INSTANCES` caps it.
7. Twin. `CpuSurfaceCache::apply` runs steps 5 and 6 on the CPU over the same plan with the
   same arithmetic (no `sin`, `cos` or `pow` in either: the directions are a table, the
   rotation an integer offset), reads the fields with `MeshSdf::sample` (the GPU decodes the same
   bricks from a storage buffer and interpolates in `f32`), and stores the atlases quantised as
   the GPU does (albedo to 8 bits, the rest to halves).
8. Feature. `LightingHandle` holds the `SurfaceCache`; `LightingFeature::build` plans and adds
   the two passes once a frame, in the first view built that frame, when the cache is on
   (`r.gi.method` is `sdf` or `hwrt`, and an instance is registered), and imports the radiance
   atlas and the scene buffers into every view's scope under the names above. Nothing reads them
   yet: the resolve's GI is unchanged until LGT-41.

**Tests.** `tests/surface_cache.rs`, GPU tests skipping without a GPU:
`the_atlas_allocates_splits_and_merges` (power-of-two rectangles, lowest address first,
buddies merging back to one free rectangle, a full atlas refusing, unit test in the module),
`atlas_sizes_follow_the_budget`, `a_box_captures_full_cards` (six full cards of a box with the
faces' normals, depth 0 on the faces, albedo per triangle), `residency_is_nearest_first_within_the_budget`
(a scene over the atlas: the nearest instances resident at level 0, the far ones coarser or
dropped, every rectangle inside the atlas and disjoint), `levels_follow_distance_with_hysteresis`,
`the_layout_is_deterministic_for_a_scene` (two caches fed the same scene in a different
registration order give the same layout, and a pinned hash of it),
`updates_stay_within_the_budget_and_every_card_is_lit` (texels a frame at most the budget or one
card; every card lit within `ceil(total / budget) + 1` frames), and on the twin:
`a_lone_floor_gets_lambert_sun` (an open floor under the sun alone: radiance
`albedo × lux × cosθ / π` within 1%), `a_box_shadows_the_floor_under_it`, `the_sky_lights_an_open_floor`
(sky only: converges to `albedo × L` within 3%), `a_lit_wall_bounces_onto_the_floor` (indirect
light on a floor next to a sunlit wall, none without the wall), `point_and_spot_lights_light_cards`
(analytic falloff and cone), `the_gpu_matches_the_twin` (eight frames of a test scene on the GPU
against the twin within a tolerance, the justification beside it), `medium_and_high_goldens`
(the radiance atlas of a generic test scene, a room of boxes under the sun and the sky, after
the same frames at the Medium and High presets, against `tests/goldens/surface_cache_{medium,high}.png`
by FLIP on a software driver, bless with `EUC_LIGHTING_BLESS=1`), `the_feature_runs_the_cache_only_when_on`
(with `r.gi.method = sdf` and instances, both passes run and the stats count updates; with
`screen`, or with no instances, neither pass is in the graph; the lit image is the same either
way), `measure_surface_cache_update` (GPU milliseconds of the two passes at the Medium and High
budgets, printed, under the bench guard).

**Settings.** `r.gi.surface_cache_budget` becomes live, with tiers (Medium 128 MB, High 256 MB).
New, live: `r.gi.surface_cache_update_texels` (texels relit a frame; Medium 131,072, High
524,288, the spec's 512k), `r.gi.surface_cache_lod_bias` (card resolution halved this many
times; Medium 1, High 0), `r.gi.surface_cache_bounce_rays` (Medium 4, High 8) and
`r.gi.surface_cache_lod_distance_m` (16 m, no tiers).

**Done when.** `cargo test -p euc_lighting --test surface_cache`, `cargo test -p euc_lighting
--lib`, `cargo run -p xtask -- check-settings`, `check-plan`, `check-deps`, `check-server` and
`cargo run -p xtask -- ci` pass.

**Review.** No existing shader, pipeline or binding changed (the resolve's source is
byte-identical). The twin and the shader use the same arithmetic: no transcendental functions,
the bounce directions a table. The layout depends only on the scene and the camera: maps are
`BTreeMap`, ties broken by keys. Nothing is allocated per frame on the GPU beyond the plan's
upload. The cache reads no setting it does not declare.

**Split.** The outline's XL is cut into five P4 WPs; this one is the first:
- LGT-39: the radiance cache: four clipmap levels of 8×8 octahedral probes around the camera,
  updated round-robin and when the surface cache changes, traced through a global distance-field
  clipmap composed from the mesh fields (replacing this WP's instance list), reading the
  surface cache's radiance at hits; misses beyond it read the sky.
- LGT-40: screen probes: adaptive placement, 64 importance-sampled rays a probe, the HZB trace
  then the distance-field trace, spatial filtering to L1 SH, the full-resolution gather with
  bent normals and temporal reprojection.
- LGT-41: integration: the resolve's diffuse indirect from the screen probes under
  `r.gi.method = sdf`, blending with baked probes and lightmaps where cards and fields are
  missing (LGT-21, LGT-36, LGT-37) and with captures for specular (LGT-27), the tier selection
  (`hwrt` falling back to `sdf`), the card capture through the material graph, the
  `surface_cache` debug view, and the budgets on a person's GPU.
- LGT-42: the gates: goldens of the whole GI at Medium and High against the path-traced
  reference, `test_gi_response` (a light switched on reaches 90% in four frames) and the leaking
  test (no light through a closed wall into a dark room).

**Built.** The surface cache, as above: `euc_lighting::surface_cache` (the capture
`capture_cards`, the allocator `CardAtlas`, `SurfaceCache` with residency and the schedule as
a `FramePlan` a frame, the twin `CpuSurfaceCache`) and `SurfaceCacheGpu` with the passes
`lighting.surface_cache_light` and `lighting.surface_cache_combine`, the radiance atlas and the
scene and field buffers published as `lighting.surface_cache.radiance`, `.scene` and `.sdf`,
and `SURFACE_CACHE_TRACE_WGSL` (`sdf_trace`, `card_radiance`) for the radiance cache to read
them. `LightingHandle` gains `add_gi_mesh`, `set_gi_instance` and their removals,
`surface_cache_stats`, `surface_cache_cards` and `read_surface_cache`. **No existing shader,
pipeline, binding or material hash changes:** the resolve and every other pass are untouched;
the two new compute pipelines are made and run only when GI instances are registered and
`r.gi.method` is `sdf` or `hwrt`; with no instances (every game today) the frame's graph is the
one before (tested). No new crate, dependency or layer edge. Provisional on: none (LGT-03,
LGT-08 and LGT-29 are done). Choices made here (the owner delegated design decisions; no Open
section is marked Decided):
- **The surface cache first, as its own sub-PR.** It is what both the radiance cache and the
  screen probes read at their hits, and the one piece testable alone against analytic answers.
  The outline's other two sub-PRs, the integration and the gates are LGT-39 to LGT-42.
- **Opt-in by method and content.** The cache runs under `r.gi.method = sdf`, and under `hwrt`
  because hardware tracing falls back to software tracing until LGT-10 (the settings file's
  own help says so), and only for registered instances. The resolve keeps reading screen-space
  GI until LGT-41 puts the screen probes in it, so turning the cache on changes no pixel yet.
- **Cards captured on the CPU, per triangle.** The spec captures cards at cook time;
  `capture_cards` is the function a cook step would run: an orthographic ray a texel along the
  card's axis, the first triangle's albedo, emissive, geometric normal and depth in the box.
  Per-triangle colours rather than the material graph keep this WP out of the materials crate;
  capturing through the material graph on the GPU is listed under LGT-41.
- **Atlas: squares from a quadtree buddy, rectangles as slots of a square.** Cards have a
  power-of-two size a side (LGT-29), often thin (a kerb is 64×4). A plain 2D buddy cannot give
  both orientations of every thin shape, so a `w × h` card is a slot of a `max(w, h)` square
  shared with cards of the same shape, and a square whose slots empty goes back to the
  quadtree. Lowest address first and ordered maps: the layout depends only on the scene and the
  camera (two registration orders give the same layout; its hash is pinned).
- **Atlas size from the budget, 60 bytes a texel.** Albedo `Rgba8Unorm`, normal and depth,
  emissive and radiance `Rgba16Float`, and direct and indirect irradiance as `f32` in a storage
  buffer (full precision keeps the twin exact and the running mean stable). 256 MB (High) is
  2048², 128 MB (Medium) 2048×1024. The atlas stops at 2048², so the irradiance buffer stays in
  one storage binding of WebGPU's default 128 MiB; Ultra's tier is 256 MB until it is split.
- **Residency by distance, nearest first, with hysteresis.** A level a doubling of the distance
  past `r.gi.surface_cache_lod_distance_m` plus the bias, cards never under 4 texels a side,
  25% hysteresis held against the level an instance was placed for (so a full atlas does not
  move it every frame); when full, coarser levels, then the farthest instance evicted, then
  dropped and counted. Screen coverage would be the better measure and needs the views' cull;
  distance is its proxy here.
- **Schedule by age over distance, whole cards.** Never-lit cards first, then
  `(age + 1) × 1024 / (16 + d)`; whole cards until the texel budget, at least one a frame, each
  cut into 8×8 tiles. Every card is lit within `ceil(total / budget) + 1` frames (tested).
- **Direct light shadowed through the fields; one bounce from the cards.** Sun and point and
  spot lights (the resolve's window and cone), each with a shadow ray; the bounce traces
  `r.gi.surface_cache_bounce_rays` cosine-weighted rays and reads the last frame's radiance of
  the card that sees the hit, so light bounces again every frame it is relit (the spec's
  "infinite bounces over frames"); misses read the hemisphere sky, so sky light and its
  occlusion come through the bounce. Indirect light is a running mean (a new estimate moves it
  halfway), written outright on a card's first update. Area lights, emissive-mesh lights and the
  SH sky are not read yet (Still open).
- **The trace walks instances.** Each instance's field is sphere-traced in its own space where
  the ray crosses its lattice box (64 steps, a quarter-voxel hit), nearest hit kept. Linear in
  instances: the global distance-field clipmap the spec names is LGT-39's, and this trace moves
  onto it there. Capped at 4,096 instances.
- **A twin with the GPU's arithmetic.** No transcendental function in either: the bounce rays
  are a stratified set of up to 16 directions (Hammersley) turned about the normal by one of 64
  tabled rotations chosen by texel and frame, so a texel's rays stay stratified and neighbours
  differ (a first version picked 8 of a 64-direction table at a stride, which put all of a
  texel's rays in one azimuth sector: vertical faces saw only sky above or only below; the
  rotated set fixed it). The shader reads `MSDF` bricks from a storage buffer word for word as
  `MeshSdf::sample` does. On lavapipe the GPU matched the twin on all 5,728 lit texels of the
  test room within 1% (worst 0.19%).
- **Goldens of the radiance atlas** at the Medium and High presets, the generic room (floor, two
  walls, a block and a glowing rotated slab under the sun, the sky and a lamp), checked by FLIP
  on a software driver against POST-03's 0.01 ceiling. Lavapipe is not noisy here (the GPU and
  the twin agree to 0.2%), so the bound is the engine's standard one, not a widened one; it
  leaves room for another LLVM's rounding. Measured FLIP against the blessed images: 0.0.

Measured here (lavapipe, llvmpipe LLVM 20.1, GPU timestamps, `measure_surface_cache_update`):
the test room at the Medium preset (bias 1, 4 rays): 2,560 texels a frame, light pass 1.9 to
2.9 ms, combine 0.14 to 0.18 ms; at High (8 rays): 5,728 texels, light 11.8 to 14.1 ms, combine
0.21 to 0.23 ms; about 1 µs a texel at Medium and 2.2 µs at High on a software rasteriser. The
spec's "surface cache + radiance cache update ≤ 1.0 ms" is for the reference GPU and says
nothing a software rasteriser can confirm.

Still open:
- The radiance cache with the global distance-field clipmap (LGT-39), screen probes (LGT-40),
  SDF GI in the resolve with the baked fallback, tier selection and the material-graph capture
  (LGT-41), and the response and leaking gates (LGT-42), all P4 outline.
- Area lights, emissive-mesh lights and the SH sky in the card lighting; the cache's atlas under
  `MemTag::Lighting` in the renderer's memory report; residency by screen coverage once the
  screen probes cull.
- Atlases past 2048² (budgets over about 240 MB): the irradiance buffer split across
  bindings, or held as halves.
- The field buffer is rebuilt whole when a mesh is added or removed; incremental upload with
  streaming (world partition's cells) comes with LGT-39's clipmap.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server did not connect, so the board was not updated.
- Carried to VER-20 (batch44-ruling-b.md B9).
- Decided (delegated, Decision Maker, 2026-12-08), batch44-ruling-b.md B9: approved as the surface cache's lavapipe references. Carried to VER-23 (batch44-ruling-b.md B9): the real-GPU run.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-b.md` B9; record `reviews/done-sweep/LGT-09.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; `tests/surface_cache.rs` at L6073 to L6093; GPU time to VER-20, real-GPU goldens to VER-23). Every dependency is `done`.

### LGT-39 Radiance cache

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | LGT-09 | done |

**Goal.** The second piece of the Medium tier's real-time GI (module spec, "Global
illumination" item 4) and the tracing structure every SDF GI ray uses. A **global distance-field
clipmap**, four levels around the camera composed deterministically from the mesh fields and kept
up to date incrementally, replaces the surface cache's per-instance walk: rays skip empty space on
its lower bound and, near a surface, read the exact fields of the instances its cell lists, so a
hit still names its instance and LGT-09's card lookup lights it. A **radiance cache** of four
clipmap levels of probes around the camera, 8×8 octahedral radiance each, traces its rays through
the clipmap: hits read the surface cache's radiance atlas, misses the sky. Probes are updated
within a budget (about an eighth a frame), new ones and those near changes first, and survive
camera moves and `OriginShift` by sitting on an absolute lattice stored toroidally. The surface
cache's bounce rays that leave the clipmap read the radiance cache instead of the sky. A CPU twin
runs both for tests. GPU memory within the spec's 64 MB.

**Scope (from the outline).** The radiance cache of "Global illumination" item 4: four clipmap
levels of probes around the camera, each 8×8 octahedral radiance, updated round-robin (about an
eighth a frame) and where the surface cache's cards changed, translated by whole probes on
`OriginShift`. Rays are traced through a global distance-field clipmap composed from the mesh
fields (replacing the surface cache's per-instance walk, which then traces through it too) and lit
at hits from the surface cache's radiance atlas (LGT-09's `SURFACE_CACHE_TRACE_WGSL`); misses read
the sky. The surface cache's bounce reads the radiance cache where its own rays end beyond the
clipmap. CPU twin and determinism as LGT-09; the spec's 64 MB.

**Read first.** Module spec: "Global illumination" (items 2 to 4, and "Large-world handling"),
"Threading and memory" (radiance cache 64 MB), "Performance budgets" ("Surface cache + radiance
cache update"), invariants 1, 3 and 6. LGT-09's API and Built paragraph (the trace, the twin's
arithmetic rule, `SURFACE_CACHE_TRACE_WGSL`, the frame uniform), LGT-08's (`MeshSdf::sample`) and
LGT-29's. World partition's origin policy (`euc_world/src/origin.rs`: origins snap to whole
metres) and the renderer's rebase (`Renderer::set_origin`). `euc_lighting/src/surface_cache.rs`,
`surface_cache_gpu.rs`, `feature.rs` (`surface_cache_passes`), `settings.rs`.

**Change.** `euc_lighting`: new `src/sdf_clipmap.rs` (the clipmap: settings, composition, the
incremental update, the lists, and the trace both caches' twins use), `src/radiance_cache.rs` (the
probe windows, the schedule, RGB9E5 and octahedral helpers, the twin `CpuRadianceCache`) and
`src/radiance_cache_gpu.rs` (the probe buffer and the pass), exported from `lib.rs`.
`surface_cache.rs`: the trace goes through the clipmap; `SurfaceCacheSettings` gains `clipmap`;
`SurfaceCache` owns the clipmap and notes instance changes; `FramePlan` gains `changed` and
`clip_dirty`; `CpuSurfaceCache::apply_with` reads the radiance cache for escaped bounce rays;
`trace_ray` and `clipmap_bound` for tools. `surface_cache_gpu.rs`: the WGSL trace through the
clipmap (`sdf_trace` keeps its name and meaning, plus `SC_ESCAPED`), `rc_sample`, three new
bindings of the light pass (clipmap voxels, lists, probes), the frame uniform's clipmap and probe
parameters, the scene buffer's instance record grown from 5 to 7 `vec4`s (its mesh bounds).
`feature.rs`: plans the radiance cache with the surface cache, adds
`lighting.radiance_cache_update` after the combine, imports the probes and the clipmap.
`settings.rs`: six new live keys. **The surface cache's two pipelines (LGT-09's, run only under
`r.gi.method = sdf` with registered instances) change: new bindings and a new trace. No other
shader, pipeline, binding or material hash changes; no PSO re-cook.** No new crate, dependency or
layer edge. Docs: the module spec's Implementation status, this build spec,
`lighting-gi.settings.ron`, `progress.md`.

**API.**

```rust
// euc_lighting::sdf_clipmap
pub const CLIPMAP_LEVELS: usize = 4;
pub const CLIPMAP_CELL: u32 = 8;                      // voxels a side of a cell
pub const CLIPMAP_STEPS_PER_VOXEL: f32 = 32.0;        // a stored bound's quantisation
pub const CLIPMAP_FAR_VOXELS: f32;                    // 255/32: farthest bound stored
pub const CLIPMAP_REFINE_VOXELS: f32 = 1.0;           // read exact fields under this
pub const CLIPMAP_LIST_MARGIN_VOXELS: f32 = 2.0;
pub const CLIPMAP_MAX_CELL_INSTANCES: usize = 255;
pub const CLIPMAP_TRACE_STEPS: u32 = 256;
pub const CLIPMAP_MAX_RESOLUTION: u32 = 128;
pub type WorldBounds = ([f64; 3], [f64; 3]);
pub struct ClipmapSettings { pub resolution: u32, pub voxel_m: f32, pub update_cells: u32 }
impl ClipmapSettings { pub fn clamped(self) -> Self; pub fn cells(self) -> u32;
    pub fn voxel(self, level: usize) -> f64; pub fn voxel_bytes(self) -> u64;
    pub fn max_list_bytes(self) -> u64 }
pub struct ClipmapStats { pub composed_cells: u32, pub composed_total: u64,
    pub pending_cells: u32, pub listed: u32, pub overflow: u32, pub bytes: u64 }
pub struct ClipLevel { pub min: [f32; 3], pub voxel: f32, pub wrap: [u32; 3] }
pub struct SdfClipmap;
impl SdfClipmap { pub fn new(settings: ClipmapSettings) -> Self;
    pub fn settings(&self) -> ClipmapSettings; pub fn set_update_cells(&mut self, cells: u32);
    pub fn voxels(&self) -> &[u8]; pub fn lists(&self) -> &[u32]; pub fn lists_generation(&self) -> u64;
    pub fn stats(&self) -> ClipmapStats; pub fn take_dirty(&mut self) -> Vec<u32>;
    pub fn mark_all_dirty(&mut self); pub fn invalidate(&mut self, bounds: WorldBounds);
    pub fn levels(&self, origin: WorldPos) -> [ClipLevel; CLIPMAP_LEVELS] }

// euc_lighting::radiance_cache
pub const RADIANCE_CACHE_LEVELS: usize = 4;
pub const PROBE_SIDE: u32 = 8; pub const PROBE_TEXELS: usize = 64;
pub const MAX_PROBES_PER_SIDE: u32 = 32;
pub const RADIANCE_CACHE_BUDGET_BYTES: u64 = 64 << 20;
pub const PROBE_VALID: u32 = 1; pub const PROBE_INSIDE: u32 = 2;
pub struct RadianceCacheSettings { pub probes: u32, pub spacing_m: f32, pub update_probes: u32 }
impl RadianceCacheSettings { pub fn from_lighting(s: &LightingSettings) -> Self;
    pub fn clamped(self) -> Self; pub fn total(self) -> u32; pub fn spacing(self, level: usize) -> f64;
    pub fn bytes(self) -> u64 }
pub struct ProbeLevel { pub min: [f32; 3], pub spacing: f32, pub wrap: [u32; 3] }
pub struct RadiancePlan { pub frame: u64, pub origin: WorldPos,
    pub levels: [ProbeLevel; RADIANCE_CACHE_LEVELS],
    pub probes: Vec<[u32; 2]>,                        // [x | y << 8 | z << 16 | level << 24, slot]
    pub invalidated: Vec<u32>, pub priority: u32 }
pub struct RadianceCacheStats { pub probes: u32, pub updated: u32, pub priority: u32,
    pub stale: u32, pub frames: u64, pub bytes: u64 }
pub struct RadianceCache;
impl RadianceCache { pub fn new(settings: RadianceCacheSettings) -> Self;
    pub fn settings(&self) -> RadianceCacheSettings;
    pub fn set_settings(&mut self, settings: RadianceCacheSettings);
    pub fn stats(&self) -> RadianceCacheStats;
    pub fn invalidate(&mut self, bounds: WorldBounds);          // the spec's `invalidate`
    pub fn window_min(&self, level: usize) -> Option<[i64; 3]>;
    pub fn slot(&self, level: usize, g: [i64; 3]) -> u32;
    pub fn levels(&self, origin: WorldPos) -> [ProbeLevel; RADIANCE_CACHE_LEVELS];
    pub fn plan(&mut self, surface: &FramePlan) -> RadiancePlan }
pub fn pack_rgb9e5(c: [f32; 3]) -> u32; pub fn unpack_rgb9e5(v: u32) -> [f32; 3];
pub fn octahedral_dir(i: u32, j: u32) -> [f32; 3]; pub fn octahedral_texel(d: [f32; 3]) -> u32;
pub struct CpuRadianceCache;
impl CpuRadianceCache { pub fn new(cache: &RadianceCache) -> Self; pub fn words(&self) -> &[u32];
    pub fn state(&self, slot: u32) -> u32; pub fn texel(&self, slot: u32, texel: u32) -> [f32; 3];
    pub fn begin_frame(&mut self, plan: &RadiancePlan);
    pub fn sample(&self, p: [f32; 3], d: [f32; 3]) -> Option<[f32; 3]>;
    pub fn apply(&mut self, cache: &SurfaceCache, surface_plan: &FramePlan, plan: &RadiancePlan,
        surface: &CpuSurfaceCache, lighting: &CacheLighting) }

// euc_lighting::surface_cache (additions)
pub struct SurfaceCacheSettings { /* LGT-09's, and */ pub clipmap: ClipmapSettings }
pub struct FramePlan { /* LGT-09's, and */ pub changed: Vec<WorldBounds>, pub clip_dirty: Vec<u32> }
pub enum RayHit { Hit { t: f32, instance: u64 }, Miss, Escaped { t: f32 } }
impl SurfaceCache { pub fn clipmap(&self) -> &SdfClipmap;
    pub fn trace_ray(&self, origin: WorldPos, o: [f32; 3], d: [f32; 3], tmax: f32) -> RayHit;
    pub fn clipmap_bound(&self, origin: WorldPos, p: [f32; 3]) -> Option<f32> }
impl CpuSurfaceCache { pub fn apply_with(&mut self, cache: &SurfaceCache, plan: &FramePlan,
    lighting: &CacheLighting, radiance: Option<&CpuRadianceCache>) }

// euc_lighting (graph names, the GPU side)
pub const RADIANCE_CACHE_UPDATE_PASS: &str = "lighting.radiance_cache_update";
pub const RADIANCE_CACHE_PROBES: &str = "lighting.radiance_cache.probes";
pub const GI_SDF_CLIPMAP: &str = "lighting.gi.sdf_clipmap";
pub const GI_SDF_CLIPMAP_LISTS: &str = "lighting.gi.sdf_clipmap_lists";
pub struct RadianceCacheGpu;
impl RadianceCacheGpu { pub fn new(device: &Device, shaders: &ShaderLibrary, cache: &RadianceCache)
        -> Result<Self, LightingError>;
    pub fn fits(&self, cache: &RadianceCache) -> bool; pub fn probes_buffer(&self) -> Buffer;
    pub fn begin_frame(&mut self, device: &Device, plan: &RadiancePlan) -> Result<(), LightingError>;
    pub fn update(&mut self, device: &Device, surface: &mut SurfaceCacheGpu, cache: &SurfaceCache,
        surface_plan: &FramePlan, lighting: &CacheLighting, plan: &RadiancePlan,
        timer: Option<&GpuTimer>) -> Result<(), LightingError>;
    pub fn read(&self, device: &Device) -> Result<Vec<u32>, LightingError>;
    pub fn destroy(self, device: &Device) }
impl SurfaceCacheGpu { pub fn clipmap_buffers(&self) -> Option<(Buffer, Buffer)> }

// LightingHandle
pub fn radiance_cache_stats(&self) -> RadianceCacheStats;
pub fn sdf_clipmap_stats(&self) -> ClipmapStats;
pub fn read_radiance_cache(&self, device: &Device) -> Result<Vec<u32>, LightingError>;
pub fn invalidate_gi(&self, bounds: WorldBounds);
```

**Steps.**
1. The clipmap. Four levels, level `l`'s voxel `r.gi.sdf_clipmap_voxel_m × 2^l` (a power of two
   metres), `r.gi.sdf_clipmap_resolution` voxels a side, cut into cells of 8³. Each level's window
   is placed in whole cells around the camera; cells are stored by their absolute world cell
   modulo the cells a side (toroidally), cell-major, 512 bytes a cell. A voxel stores a lower
   bound of the distance from any point in it to any instance's surface: the lowest field
   distance at its centre over the instances in reach, less half its diagonal and a 64th of a
   voxel, rounded down to 32nds of a voxel, at most 255/32 voxels. An instance's reach is its mesh
   bounds grown by a voxel of its field (every hit lies inside them, and beyond them the field is
   no nearer than they are), plus the far distance.
2. Incremental updates. A cell is dirty when it comes into its window or an instance's old or new
   bounds reach it. A dirty cell with no instance in reach is far everywhere at once; the others
   read 0 at once (always safe: rays there read the exact fields) and are composed within
   `r.gi.sdf_clipmap_update_cells` a frame, finest level first and then nearest the window's
   centre. Cells that leave a window leave the queue. The GPU uploads the cells written, in runs
   of consecutive slots.
3. The lists. Each window cell lists, in packed instance order, the instances whose bounds come
   within two voxels of it (at most 255; more are counted as overflow), as a table of
   `offset | count << 24` and the lists after it. They are rebuilt when a window moves or an
   instance changes.
4. The trace. From `t = 0`: find the finest level holding the point (none: escaped); read its
   bound `c`; at or over one voxel, step the largest bound of every level holding the point; under
   it, read the listed instances' exact fields (skipping one whose bounds are no nearer than the
   best distance so far): a hit where one is under a quarter of its voxel, else step the nearest
   (at most the two-voxel list margin, at least that instance's quarter voxel). At most 256 steps;
   past `tmax` a miss. Shadow rays treat an escape as unshadowed.
5. Probes. Level `l`'s spacing is `r.gi.radiance_cache_spacing_m × 2^l` (a power of two metres),
   `r.gi.radiance_cache_probes` a side; probe `g` sits at `(g + ½) × spacing` on the world
   lattice, the window placed in whole probes around the camera, stored by `g` modulo the probes
   a side. A probe's 64 rays leave its centre through its octahedral texels' centres (y up);
   a hit reads the surface cache's radiance (this frame's), a miss or an escape the hemisphere sky.
   A probe inside an instance's field (a negative distance) is marked inside and holds nothing.
   Radiance is stored RGB9E5, packed with integer operations; a state word a probe says traced
   (1) or inside (2).
6. The schedule. Each frame, after the surface cache's plan: probes whose window moved past them
   are invalidated (their state cleared before the frame's passes); then up to
   `r.gi.radiance_cache_update_probes` are traced: probes without data, finest level and nearest
   the window's centre first; then probes near the plan's changes (instances placed, moved,
   removed or newly resident, and `invalidate` regions), within a spacing; then the rest
   round-robin.
7. Reading the cache. `rc_sample(p, d)`: the finest level whose window holds the eight probes
   around `p` (else the coarsest, clamped), trilinear over the traced probes outside geometry, the
   texel holding `d`. The surface cache's bounce rays that escape the clipmap read it at their exit
   point, else the sky.
8. Feature. The radiance cache runs with the surface cache (`r.gi.method` `sdf` or `hwrt`,
   instances registered), planned from the same camera; `lighting.radiance_cache_update` runs
   after `lighting.surface_cache_combine`, and the probes and the clipmap are imported into every
   view's scope under the names above.

**Tests.** `tests/radiance_cache.rs`, GPU tests skipping without a GPU:
`the_clipmap_bounds_the_surfaces_from_below` (no stored bound above the boxes' true distance by
more than a quarter field voxel), `the_clipmap_is_deterministic_and_incremental` (two
registration orders give the same bytes, a pinned hash; a camera walk with moving, removed and
added instances ends as a clipmap made at the end in one go; a budget of 50 cells ends the same
after `ceil(cells / 50)` frames), `clipmap_traces_match_the_instance_walk` (3,000 rays against
LGT-09's walk: the same hit instance within 0.1 m, or both none, for 99%),
`probes_see_the_floor_and_the_sky` (the twin: sky above as RGB9E5 stores it, the sunlit floor
below within 3%, a probe inside the floor marked so, the cache's sample reading the floor),
`origin_shifts_keep_probe_radiance` (the scene and camera 64 km, 4 km and 128 km away: every
window moved by whole probes and every probe's radiance and the surface cache's atlas the same,
bit for bit), `memory_stays_within_64_mb` (every tier and the settings' maxima, lists at their
largest), `a_thin_wall_does_not_leak` (two closed rooms sharing a 10 cm wall, under one field
voxel, a lamp in one: the dark room's probes and floor hold no light), `the_schedule_covers_every_probe_and_changes_come_first`,
`the_gpu_matches_the_twin` (four frames of a moving camera: probe states exactly, texels within
1% for 99%, the surface cache's atlas too), `the_feature_runs_the_radiance_cache_with_the_surface_cache`,
and the benches `measure_radiance_cache_update`, `measure_sdf_clipmap_compose`,
`measure_trace_with_many_instances` (printed, under the bench guard). Unit tests: RGB9E5, the
octahedral map, the settings' clamps. LGT-09's `tests/surface_cache.rs` passes unchanged (its
settings helper takes the new field's default).

**Settings.** New, live, tiered Medium/High: `r.gi.sdf_clipmap_resolution` (64/128 voxels),
`r.gi.sdf_clipmap_voxel_m` (0.5/0.25 m), `r.gi.sdf_clipmap_update_cells` (32/64 cells a frame),
`r.gi.radiance_cache_probes` (16/32 a side), `r.gi.radiance_cache_spacing_m` (2/1 m) and
`r.gi.radiance_cache_update_probes` (2,048/16,384 a frame, an eighth). Both tiers reach 256 m a
side at their coarsest level.

**Done when.** `cargo test -p euc_lighting --test radiance_cache`, `--test surface_cache` and
`--lib`, `cargo run -p xtask -- check-settings`, `check-plan`, `check-deps`, `check-server` and
`cargo run -p xtask -- ci` pass.

**Review.** The twin and the WGSL do the same arithmetic in the same order (the trace, RGB9E5 with
integer operations, the octahedral map, `rc_sample`); maps are `BTreeMap`/`BTreeSet` and ties
broken by keys, so the clipmap, the lists and the schedule depend only on the scene, the camera
and the order of changes. Every stored bound is a lower bound on the distance to a surface, and a
cell waiting for composition reads 0, so no ray steps through a surface. No setting is read that
the settings file does not declare live. The probes' memory and the clipmap's at their largest
stay under 64 MB.

**Built.** As above: `euc_lighting::sdf_clipmap` (`SdfClipmap`, composed on the CPU,
incremental by cells, a budget a frame, cell lists), `euc_lighting::radiance_cache`
(`RadianceCache`, `RadiancePlan`, `CpuRadianceCache`, RGB9E5 and the octahedral map) and
`RadianceCacheGpu` with the pass `lighting.radiance_cache_update` and the buffers
`lighting.radiance_cache.probes`, `lighting.gi.sdf_clipmap` and `lighting.gi.sdf_clipmap_lists`;
the surface cache traces through the clipmap and its escaped bounce rays read the probes;
`LightingHandle` gains `radiance_cache_stats`, `sdf_clipmap_stats`, `read_radiance_cache` and
`invalidate_gi`. **Shaders and pipelines: only the surface cache's two (LGT-09, new in #868, run
only under `r.gi.method = sdf` with registered instances) change, with three new bindings of the
light pass, the frame uniform's new tail, the instance record's bounds and the new trace. No other
shader, pipeline, binding or material hash changes; no PSO re-cook; with no GI instances (every
game today) the frame's graph is the one before.** No new crate, dependency or layer edge.
Provisional on: LGT-09 (done; this builds on its code as merged on `main`). Choices made here
(the owner delegated design decisions; no Open section is marked Decided):
- **Composed on the CPU, deterministic, incremental.** The clipmap is a product of the scene, not
  of a frame's lighting, so it is composed where the twin can hold the same bytes: a minimum over
  instances (order-free), quantised down. Cells are keyed by absolute world cells and stored
  toroidally, so camera moves compose only the new slab and an origin shift composes nothing.
  Composition runs on the render thread inside the feature's build; moving it to kernel jobs
  needs a layer edge (Still open).
- **A cell waiting its turn reads 0, so the budget never costs correctness.** A dirty cell is
  zeroed at once and composed within `r.gi.sdf_clipmap_update_cells`; until then rays in it read
  the exact listed fields (slower, never wrong). Cells with nothing in reach are far at once and
  cost nothing. With 200 boxes and the camera at 300 km/h, the whole plan (residency, the lists
  and composition) took 1.3 to 2.2 ms a frame at Medium (32 cells) and 1.8 to 2.8 ms at High (64
  cells) in a release build on this container's CPU, about 20 µs a cell near geometry; nothing
  when nothing moves.
- **Exact fields near surfaces, through lists.** The trace refines against the instances its cell
  lists (their mesh bounds within two voxels) instead of tracing the clipmap's own surface, so a
  hit names its instance and the card lookup of LGT-09 is unchanged, thin walls stay as thick as
  their fields, and the hits agree with the walk (all 3,000 test rays; hit distances within
  0.044 m). A listed instance whose box is no nearer than the best distance so far is skipped,
  which changes no result.
- **Bounds by the mesh, not the lattice.** Fields' lattices are padded by five voxels a side;
  listing and composing by the mesh's bounds grown by one field voxel cut field reads a ray from
  27.7 to 9.6 (Medium) and from 21.8 to 6.0 (High), under the walk's 9.9. Fields far from their
  surface hold only loose brick bounds, so the clipmap is a lower bound on the distance to the
  surfaces (tested against the boxes' true distance: never above it), not on every field value.
- **The cost.** On lavapipe the surface cache's light pass on LGT-09's five-instance room is about
  3× the walk's on the same machine (Medium 7 to 11 ms against 1.6 to 2.2 ms; High 23 to 30 ms
  against 8 to 11 ms): a clipmap step costs more than a field step, and a five-box room is the
  walk's best case. On a 401-instance street the clipmap is already faster (Medium, 8,192 texels:
  32 to 45 ms against 57 to 82 ms), and the walk grew linearly to its 4,096-instance cap. The
  WGSL reads the levels with constant indices and no integer modulo, which halved its time on
  lavapipe; real-GPU numbers are a Person check.
- **LGT-09's goldens are kept, not re-blessed.** The new trace moves them slightly (FLIP mean
  0.0023 at Medium and 0.0020 at High, from 0.0; p99 0.029 and 0.017), within POST-03's 0.01; the
  GPU still matches the twin on all 5,728 lit texels (worst 0.17%).
- **Probes on an absolute lattice.** Spacings and voxels are powers of two metres and origins
  snap to whole metres (world partition), so an `OriginShift` is a whole number of probes and
  cells at every level: nothing is translated or lost. GI positions are relative to the camera
  each frame (as LGT-09's), so the shift reaches no float either; tested bit for bit over 64 to
  128 km. Each level's window moves by whole probes as the camera does, keeping every probe it
  still holds.
- **RGB9E5 by integer operations.** 4 bytes a texel puts the spec's 4 × 32³ × 64 texels at 32 MiB,
  leaving room for the clipmap within 64 MB, and packing by bits (the exponent from the float's
  bits, powers of two built from bits) makes the twin store the GPU's bits from the same input.
- **Texel-centre rays, overwritten.** A probe's update traces one ray a texel through its centre
  and replaces the texel: deterministic, and a change reaches a probe in one update. Jittered
  rays with a running mean (smoother, slower to respond) are Still open, for LGT-42's response
  gate to weigh.
- **Schedule: new, then changed, then round-robin.** New probes have no data and are read at
  once, so they go first, finest and nearest first; probes within a spacing of a change next;
  the rest in a cursor's order. Every probe is traced within `ceil(total / budget) + 1` frames
  (tested).
- **The bounce handoff where rays leave the clipmap.** A surface cache bounce ray that escapes
  reads the probes at its exit point, else the sky (the spec's "misses beyond 200 m sample the
  radiance cache"). The probes' own rays escape to the sky there, so today this mostly reads the
  sky through the probes' texels; it becomes the far field when far content is injected into the
  cache (night-city point clouds, LGT-11). With no radiance cache (the surface cache run alone,
  as in LGT-09's tests) the sky is read as before.
- **Memory.** High: probes 32.5 MiB, clipmap voxels 8 MiB, lists at most 16 MiB (255 a cell):
  56.5 MiB at worst, which is also the settings' maximum; Medium 7.1 MiB. The cards beyond the
  clipmap's reach (128 m from the camera at both tiers) are lit without occlusion; nothing reads
  them (rays inside the clipmap escape before reaching them).

Measured here (lavapipe, llvmpipe LLVM 20.1, GPU timestamps): `lighting.radiance_cache_update`
13 to 28 ms for 1,024 probes (65,536 rays) at Medium and 24 to 29 ms at High; the light pass as
above; the dark room's probes 0.0 nits against 338 in the lit room; the GPU against the twin:
26 of 130,496 probe texels apart by more than 1%, all states equal.

Still open:
- Screen probes gathering from both caches (LGT-40); the resolve, the baked fallback, the
  `radiance_probes` debug view and the budgets on a person's GPU (LGT-41); the response and
  leaking gates over the whole GI (LGT-42).
- Composition on kernel jobs (off the render thread; `euc_lighting` does not depend on
  `euc_kernel`, a protected layer edge), or on the GPU for very large scenes.
- Jittered probe rays with a running mean; probe interpolation weighted by visibility (readers
  between probes on either side of a thin wall) for LGT-40's gather.
- The probe buffer and the clipmap under `MemTag::Lighting` in the renderer's memory report (as
  LGT-09's atlas).
- The mesh field buffer is still rebuilt whole when a mesh is added or removed (LGT-09).
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check:
- Carried to VER-20 (batch48-ruling-b.md B1). The light pass and `lighting.radiance_cache_update` on the reference GPU at the Medium and High
  budgets (`measure_radiance_cache_update`, `measure_trace_with_many_instances`), against the
  spec's 1.0 ms for both caches.
- Carried to VER-20 (batch48-ruling-b.md B1). The clipmap's CPU cost on a game's content (`measure_sdf_clipmap_compose`) against the render
  thread's 0.3 ms, and whether `r.gi.sdf_clipmap_update_cells`' tiers suit it.
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B1. LGT-09's goldens moved within tolerance (FLIP mean 0.0023 / 0.0020) and were deliberately not
  re-blessed.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-b.md` B1; record `reviews/done-sweep/LGT-39.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; retro-read in B1; `tests/radiance_cache.rs` at L5950; GPU time and clipmap CPU cost carried to VER-20; LGT-09 done in #952). Every dependency is `done`.

### LGT-40 Screen probes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | LGT-39 | done |

**Goal.** The third piece of the Medium tier's real-time GI (module spec, "Global illumination"
items 1, 2 and 5): **screen probes**. Each frame, probes are placed on the view's depth buffer,
one a tile of `r.gi.probe_spacing` pixels plus adaptive ones where those cannot serve their
pixels (depth and normal edges); each traces `r.gi.rays_per_probe` rays, allotted over its 8×8
octahedral texels by importance (the BRDF's cosine and the light the radiance cache last saw that
way) and doubled where the probe's pixel was disoccluded; a ray is traced through a closest-depth
HZB in screen space first, then through LGT-39's global distance-field clipmap over a short near
field, and then read from LGT-39's radiance cache at its end (or traced on to 200 m and the sky
where the cache has nothing). Probes are spatially filtered with their neighbours, projected to
L1 SH, and a full-resolution gather reads the four nearest probes (and the pixel's adaptive one)
with plane weights, evaluates them at a screen-space bent normal and blends with a reprojected
history. The result, `lighting.screen_probes.diffuse` (irradiance and a validity weight), is
published in the graph for LGT-41 to put in the resolve. A CPU twin runs the same steps for
tests. The resolve and every existing pass are unchanged.

**Read first.** Module spec: "Global illumination" (items 1, 2 and 5), "Threading and memory"
(screen probes and history 160 MB), "Performance budgets" ("Screen probes + integrate"),
invariants 1, 3 and 4, "Known traps" (ghosting under motion). LGT-39's Built paragraph
(`rc_sample`, the probes' RGB9E5 and octahedral map, "probe interpolation weighted by
visibility" under Still open) and LGT-09's (the trace, `card_radiance`, the frame uniform).
`euc_lighting/src/radiance_cache.rs`, `radiance_cache_gpu.rs`, `surface_cache.rs` (`trace`,
`hit_radiance`), `surface_cache_gpu.rs` (`SURFACE_CACHE_TRACE_WGSL`), `feature.rs`
(`surface_cache_passes`, `build_view`'s SSGI), `shaders.rs` (`SSGI_WGSL`: `view_pos`, the
G-buffer's octahedral normals and motion), `settings.rs`.

**Change.** `euc_lighting`: new `src/screen_probes.rs` (settings, layout, view, placement, ray
allotment, the HZB and screen trace, the filter, SH, the gather and history: the twin
`CpuScreenProbes`) and `src/screen_probes_gpu.rs` (`ScreenProbesGpu`: the buffers, history
textures and the five passes), exported from `lib.rs`. `feature.rs`: plans the screen probes in
the view the caches were planned from (perspective, not a capture) when the caches ran this
frame, adds the five passes after `lighting.prepare`, imports the output; `LightingHandle` gains
`screen_probe_layout` and `read_screen_probes`. `settings.rs`: `r.gi.probe_spacing` and
`r.gi.rays_per_probe` become live. **New pipelines only, run only under `r.gi.method` `sdf` or
`hwrt` with registered GI instances: no existing shader, pipeline, binding or material hash
changes; no PSO re-cook.** No new crate, dependency or layer edge. Docs: the module spec's
Implementation status, this build spec, `lighting-gi.settings.ron`, `progress.md`.

**API.**

```rust
// euc_lighting::screen_probes
pub const SCREEN_PROBE_TEXELS: usize = 64;              // 8×8 octahedral, as the radiance cache
pub const MAX_SCREEN_PROBE_RAYS: u32 = 256;
pub const SCREEN_HZB_LEVELS: usize = 6;                 // level 0 is the linear depth itself
pub const SCREEN_TRACE_STEPS: u32 = 64;
pub const SCREEN_PROBE_NEAR_FIELD_SPACINGS: f32 = 2.0;  // rays read the radiance cache past this
pub const SCREEN_PROBE_MAX_HISTORY: f32 = 8.0;
pub const SP_VALID: u32 = 1; pub const SP_ADAPTIVE: u32 = 2; pub const SP_DISOCCLUDED: u32 = 4;
pub struct ScreenProbeSettings { pub spacing_px: u32, pub rays: u32 }
impl ScreenProbeSettings { pub fn from_lighting(s: &LightingSettings) -> Self;
    pub fn clamped(self) -> Self }
pub struct ScreenProbeLayout { pub width: u32, pub height: u32, pub spacing: u32,
    pub tiles: [u32; 2] }
impl ScreenProbeLayout { pub fn new(settings: ScreenProbeSettings, width: u32, height: u32) -> Self;
    pub fn uniform(&self) -> u32; pub fn total(&self) -> u32; pub fn bytes(&self) -> u64 }
pub struct ScreenView { pub width: u32, pub height: u32, pub proj: [f32; 4],
    pub rotation: [[f32; 3]; 3], pub frame: u64 }
impl ScreenView { pub fn new(view: &View, frame: u64) -> Option<Self> }   // perspective views
pub struct ScreenInputs<'a> { pub depth: &'a [f32], pub normal: &'a [[f32; 2]],
    pub motion: &'a [[f32; 2]], pub hdr_history: Option<&'a [[f32; 3]]> }
pub struct ScreenProbe { pub pos: [f32; 3], pub depth: f32, pub normal: [f32; 3],
    pub pixel: [u32; 2], pub flags: u32, pub rays: u32 }
pub struct ScreenProbeStats { pub uniform: u32, pub adaptive: u32, pub disoccluded: u32,
    pub rays: u64, pub bytes: u64 }
pub struct CpuScreenProbes;
impl CpuScreenProbes { pub fn new(settings: ScreenProbeSettings, width: u32, height: u32) -> Self;
    pub fn layout(&self) -> ScreenProbeLayout; pub fn reset_history(&mut self);
    pub fn update(&mut self, view: &ScreenView, inputs: &ScreenInputs<'_>, cache: &SurfaceCache,
        surface_plan: &FramePlan, surface: &CpuSurfaceCache, radiance: Option<&CpuRadianceCache>,
        lighting: &CacheLighting);
    pub fn probes(&self) -> &[ScreenProbe]; pub fn radiance(&self) -> &[u32];
    pub fn sh(&self) -> &[[[f32; 4]; 3]]; pub fn diffuse(&self) -> &[[f32; 4]];
    pub fn stats(&self) -> ScreenProbeStats }
pub fn sh_irradiance(sh: &[[f32; 4]; 3], n: [f32; 3]) -> [f32; 3];
pub fn project_sh(radiance: &[[f32; 3]; SCREEN_PROBE_TEXELS]) -> [[f32; 4]; 3];
pub fn oct_encode_normal(n: [f32; 3]) -> [f32; 2]; pub fn oct_decode_normal(e: [f32; 2]) -> [f32; 3];

// euc_lighting (graph names, the GPU side)
pub const SCREEN_PROBE_HZB_PASS: &str = "lighting.screen_probes.hzb";
pub const SCREEN_PROBE_PLACE_PASS: &str = "lighting.screen_probes.place";
pub const SCREEN_PROBE_TRACE_PASS: &str = "lighting.screen_probes.trace";
pub const SCREEN_PROBE_FILTER_PASS: &str = "lighting.screen_probes.filter";
pub const SCREEN_PROBE_GATHER_PASS: &str = "lighting.screen_probes.gather";
pub const SCREEN_PROBE_DIFFUSE: &str = "lighting.screen_probes.diffuse";  // Rgba16Float
pub const SCREEN_PROBE_SH: &str = "lighting.screen_probes.sh";
pub const SCREEN_PROBE_PASSES: [&str; 5];               // the five, in order
pub struct ScreenProbesGpu;
impl ScreenProbesGpu { pub fn new(device: &Device, shaders: &ShaderLibrary,
        settings: ScreenProbeSettings, width: u32, height: u32) -> Result<Self, LightingError>;
    pub fn fits(&self, settings: ScreenProbeSettings, width: u32, height: u32) -> bool;
    pub fn reset_history(&mut self);
    pub fn update(&mut self, device: &Device, view: &ScreenView, inputs: &ScreenTextures,
        surface: &SurfaceCacheGpu, radiance: &RadianceCacheGpu, timer: Option<&GpuTimer>)
        -> Result<(), LightingError>;
    pub fn layout(&self) -> ScreenProbeLayout; pub fn sh_buffer(&self) -> Buffer;
    pub fn read_probes(&self, device: &Device) -> Result<Vec<ScreenProbe>, LightingError>;
    pub fn read_radiance(&self, device: &Device) -> Result<Vec<u32>, LightingError>;
    pub fn read_sh(&self, device: &Device) -> Result<Vec<[[f32; 4]; 3]>, LightingError>;
    pub fn read_diffuse(&self, device: &Device) -> Result<Vec<[f32; 4]>, LightingError>;
    pub fn diffuse_texture(&self) -> Texture; pub fn destroy(self, device: &Device) }
pub struct ScreenTextures { pub depth: Texture, pub normal: Texture, pub motion: Texture,
    pub hdr_history: Option<Texture> }

// LightingHandle
pub fn screen_probe_layout(&self) -> Option<ScreenProbeLayout>;
pub fn read_screen_probes(&self, device: &Device) -> Result<Vec<[f32; 4]>, LightingError>;
```

**Steps.**
1. Placement. Tiles of `S = r.gi.probe_spacing` pixels (even, 8 to 64). Tile `(i, j)`'s uniform
   probe takes the first pixel holding geometry of four candidates: a jittered offset in the
   tile (an integer hash of the frame and the tile) and the same offset moved half a tile in x,
   y and both. Its position is camera-relative (the caches' origin), its normal the G-buffer's.
   Each of the four sub-tiles of `S/2` gets an adaptive probe at its centre pixel when the
   uniform probes the gather would read there serve it with a weight under 1/4 (bilinear ×
   plane × normal weight). Probes sit in fixed slots: uniform first, then four adaptive slots a
   tile, so the layout is deterministic without atomics. A probe whose pixel's history is
   invalid (its reprojection leaves the screen or lands on another depth) is disoccluded and
   traces twice the rays (at most 256).
2. Ray allotment. Texel `t`'s weight is `(max(cos, 0) + 0.05) × (luminance + 1 nit)` of the
   radiance cache's light from that direction at the probe (the sky without it), zero for
   texels wholly below the probe's horizon (`cos < -0.25`). Texels are ranked by weight (ties by
   index); the `min(rays, live)` best get a ray each, and the rest of the rays are shared among
   them in proportion to weight. A texel's rays are jittered in it (a hash of the frame, the
   probe and the texel, then an R2 sequence) and averaged; a texel without rays takes the
   radiance cache's value (or the sky's).
3. The trace. From the probe (offset along its normal): the screen trace marches a closest
   linear-depth pyramid (level 0 the linear depth, five levels above it, sky as far), stepping up
   a level while the ray is in front of a cell and down where it may meet it; at level 0 a ray
   within the thickness behind a depth is a hit and reads last frame's lit HDR at the hit's
   reprojected pixel. Leaving the screen, passing behind a surface or running out of steps ends
   it inconclusively at that distance. The world trace goes on from there (less 0.1 m) through
   the clipmap to the near field (two of the radiance cache's finest spacings): a hit reads the
   surface cache's card; a ray that leaves the clipmap reads the radiance cache at its exit
   point; one that reaches the near field's end reads the radiance cache there, or, where it
   holds nothing, is traced on to 200 m and then reads the sky.
4. Filter and SH. Each probe's texels are averaged with the same texels of its eight uniform
   neighbours (an adaptive probe: the four uniform ones of its gather), weighted by plane and
   normal agreement, then projected to L1 SH with each octahedral texel's solid angle.
5. The gather. Each pixel reads the four nearest uniform probes (bilinear over tile centres) and
   its sub-tile's adaptive probe, each weighted by plane and normal agreement, evaluates each at
   the pixel's bent normal (four screen directions, four steps within 0.5 m: the normal tilted
   from the horizons, and their cosine-weighted visibility, which scales the result), and blends
   with its history reprojected by the G-buffer's motion (depth within 10%): the history is
   clamped to the range of this frame's probes there and blended by `1 / n`, `n` up to 8 frames.
   Output: irradiance and validity (the probes' summed weight, at most 1). The history resets on
   a new size or settings.
6. Feature. The passes run in the view the caches were planned from, after `lighting.prepare`,
   reading `lighting.linear_depth`, the G-buffer's normal and motion and last frame's lit HDR
   where the graph has it.

**Tests.** `tests/screen_probes.rs`, GPU tests skipping without a GPU. A synthetic G-buffer is
ray-cast on the CPU against the same axis-aligned boxes the caches hold:
`placement_adds_probes_at_depth_edges` (a flat floor gets uniform probes only; a box on it gets
adaptive ones along its silhouette and none on its flat top's middle),
`rays_follow_the_budget_and_disocclusions_get_more` (every probe's rays within its budget,
twice where there is no history, only where the view moved uncovers the floor; the allotment's
unit test: more on the heavier texels, none below the horizon),
`the_screen_trace_reads_last_frames_light` (probes before a wall whose last frame was green see
green toward it with the screen trace and not without),
`a_floor_under_the_sky_gathers_the_sky` (an open floor under a uniform sky and no sun: the gather
within 3% of `π L_sky` away from edges, validity 1), `the_history_converges_and_follows_changes`
(a static view converges; a light switched off reaches 90% of its change within 4 frames: the
clamp), `sh_projection_is_exact_for_a_constant_and_a_hemisphere`, `the_gpu_matches_the_twin` (three
frames of a moving camera on `props`-like boxes: placement flags exactly, probe texels and SH
within 1% for 99%, the gather within 2% for 99% of pixels), `memory_fits_160_mb_at_1440p`,
`the_feature_runs_screen_probes_with_the_caches` (the five passes under `sdf` with instances, none
under `screen`), and the bench `measure_screen_probes` (printed, under the bench guard).

**Settings.** `r.gi.probe_spacing` (16 px; Low 32) and `r.gi.rays_per_probe` (64) become live.

**Done when.** `cargo test -p euc_lighting --test screen_probes`, `--test radiance_cache`,
`--test surface_cache` and `--lib`, `cargo run -p xtask -- check-settings`, `check-plan`,
`check-deps`, `check-server` and `cargo run -p xtask -- ci` pass.

**Review.** The twin and the WGSL do the same arithmetic in the same order (placement, the hash,
the allotment, the screen trace, the filter, SH, the gather). Placement is deterministic and
uses no atomics. Nothing in an existing pass or pipeline changes; with no GI instances the
frame's graph is the one before. No setting is read that the file does not declare live.
Memory at 1440p within the spec's 160 MB.

**Built.** As above: `euc_lighting::screen_probes` (settings, layout, `ScreenView`,
`CpuScreenProbes`, SH helpers) and `ScreenProbesGpu` with the passes
`lighting.screen_probes.hzb`, `.place`, `.trace`, `.filter` and `.gather`, the output
`lighting.screen_probes.diffuse` (irradiance, validity) imported into the caches' view and the SH
buffer `lighting.screen_probes.sh`; `LightingHandle` gains `screen_probe_layout` and
`read_screen_probes`; `r.gi.probe_spacing` and `r.gi.rays_per_probe` are live. **Shaders and
pipelines: five new compute pipelines, run only under `r.gi.method` `sdf` or `hwrt` with
registered GI instances. No existing shader, pipeline, binding or material hash changes; no PSO
re-cook; with no GI instances (every game today) the frame's graph is the one before.** No new
crate, dependency or layer edge.
Provisional on: LGT-39 and LGT-09 (done; this builds on their code as merged on `main`), and
carries forward their Person checks on the reference GPU.
Choices made here (the owner delegated design decisions; no Open section is marked Decided):
- **Fixed probe slots, no atomics.** Uniform probes first, then four adaptive slots a tile (one a
  sub-tile, most empty): placement is a pure function of the depth buffer, the frame and the
  history, so the twin and the GPU place the same probes (all slots equal on lavapipe) and nothing
  depends on thread order. The cost is empty workgroups in the trace and filter (they exit at
  once) and the slots' memory, counted in the 148 MB at 1440p; compacting them with an indirect
  dispatch is Still open.
- **Adaptive probes where the uniform ones cannot serve.** A sub-tile gets one when the gather's
  four uniform probes weigh under 1/4 at its centre by bilinear × plane × normal agreement, so
  probes go to depth edges and creases (tested: every adaptive probe is within a tile of another
  surface; none on a flat floor).
- **Importance from the radiance cache, not the last frame's screen probes.** The weight a texel
  is the cosine (plus 0.05) times the luminance the radiance cache holds there (plus a nit): a
  world-stable guide that needs no reprojection, which fails exactly at the disocclusions where
  guiding matters. Every live texel gets a ray before any gets two; texels wholly below the
  horizon and any the budget cannot reach read the radiance cache instead of black, so the gather
  can bend normals over a full sphere. Rays are jittered in their texel (hashed by frame, probe
  and texel, then R2), so the history integrates each texel. A reprojected screen-probe guide is
  Still open.
- **Disocclusions trace twice the rays** (to 256): a probe whose pixel's history fails (off
  screen or another depth) is flagged at placement, and its pixels' history restarts.
- **The screen trace runs the whole ray, the world trace a near field.** A closest linear-depth
  pyramid (level 0 the depth itself; levels 1 to 5 each reduce their block directly in one pass,
  so no barriers between levels) is marched up while the ray is in front and down where it may
  meet the depth; a hit within the thickness reads last frame's lit HDR at its reprojected pixel,
  which holds every light, not only the caches'. Leaving the screen or passing behind a surface
  ends it; the world trace goes on from there less 0.1 m through the clipmap for two of the
  radiance cache's finest spacings, then reads the radiance cache at the ray's end, or traces on
  to 200 m and the sky where the cache has nothing.
- **Visibility-weighted radiance cache reads are not added here.** LGT-39 asked whether the
  gather needs them. The screen probes read the cache only at a ray's end after it travelled
  open space (or for untraced texels at the probe, offset off its surface), never to interpolate
  pixels between probes, so a probe across a wall must lie within one spacing behind a point a
  ray has shown to be open. Weighting each of eight corners by a trace would cost eight traces a
  read. LGT-42's leak gate measures what is left; it is Still open there.
- **Filter and SH.** Each texel is averaged with the same texel of the eight uniform neighbours
  (an adaptive probe: its four), weighted by plane and normal agreement, then projected to L1 SH
  with each octahedral texel's solid angle `(1/4)² / |n|³` normalised to 4π (exact for a constant;
  a hemisphere within 8% at its pole on the 8 × 8 map). Lumen's angle-error test against parallax
  is Still open.
- **The gather.** Four uniform probes bilinear over tile centres and the pixel's sub-tile's
  adaptive probe, each weighted by plane and normal agreement; the SH at a bent normal from four
  screen directions within 0.5 m, scaled by their cosine-weighted visibility (`1 - sin²h`). The
  output therefore already holds near-field occlusion: LGT-41 should not multiply GTAO onto it
  again. Validity is the probes' summed weight (at most 1): LGT-41's hook for blending to the
  baked probes.
- **History: up to 8 frames, clamped to this frame's probes.** The history is reprojected by the
  G-buffer's motion (depth within 10%), clamped to the range of this frame's probe irradiances at
  the pixel, and blended by `1/n`; a static view converges and a sun switched off reaches 96.5% of
  its change within 4 frames (the spec's response row: 90% in 4). It resets with a new size or
  settings; the renderer has no camera-cut signal yet (Still open).
- **The twin.** The same steps and arithmetic in the same order (an integer hash, RGB9E5 by bits,
  the f16 the storage writes keep); on lavapipe, three frames of a moving camera: every slot's
  placement, flags and rays equal, 2 of 3,584 probe texels apart by more than 1%, 1 of 56 probes'
  SH, 0 of 3,013 gathered pixels apart by more than 2%.

Measured here (lavapipe, llvmpipe LLVM 20.1, GPU timestamps, 320 × 180 at 16 px and 64 rays, the
room scene): `hzb` 0.8 ms, `place` 0.2 ms, `trace` 13.7 to 15.2 ms, `filter` 1.5 to 1.6 ms,
`gather` 2.9 to 4.6 ms. Memory: 148.2 MB at 2560 × 1440 and 16 px, 83.5 MB at 1080p.

Still open:
- The resolve reading `lighting.screen_probes.diffuse`, the baked fallback by validity, the
  `radiance_probes` debug view (LGT-41); goldens, the response and leak gates (LGT-42).
- Adaptive slot compaction (indirect dispatch); a reprojected screen-probe guide; the filter's
  angle-error test; jittered probe pixels' temporal filtering of the probes themselves.
- A camera-cut signal from the renderer to reset the history; screen probes in more than the one
  view the caches follow (split screen); orthographic views.
- The buffers under `MemTag::Lighting` in the renderer's memory report (as LGT-09's and LGT-39's).
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check:
- Carried to VER-20 (batch49-ruling-b.md B1). The five passes on the reference GPU at 1440p (`measure_screen_probes`, scaled) against the
  spec's "Screen probes + integrate" 1.5 ms (hard limit 2.2 ms).
- Approved (delegated renderer, Decision Maker, 2026-12-08), batch49-ruling-b.md B1. Whether the gather's bent-normal visibility replaces GTAO on SDF GI's indirect light in the
  resolve (LGT-41), as chosen here.
- Already carried by their own rulings (VER-20, and VER-23's LGT-09 line). LGT-39's and LGT-09's Person checks, carried forward.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-b.md` B1: MARK WITH CARRY (VER-20); record `reviews/done-sweep/LGT-40.md`, built in #874 (`22e7c81b`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). The five passes on the reference GPU are carried to VER-20. Every dependency is `done`.

### LGT-41 SDF GI in the resolve, the baked fallback and tier selection

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-40 | done |

**Goal.** Make SDF GI the Medium (and, until LGT-10, High and Ultra) tier's diffuse indirect
light. Under `r.gi.method` `sdf` or `hwrt`, the view the GI caches follow reads LGT-40's
`lighting.screen_probes.diffuse` in the resolve in place of SSGI; where the screen probes do not
serve a pixel (their validity weight below 1, or beyond the reach of the clipmap and the
radiance cache) the irradiance blends to the baked fallback (the probe volume or paged probes,
a lightmap where one is drawn, the sky); specular keeps the captures and SSR. Any other view (a
second split-screen view, an orthographic or capture view), and every frame with no GI
instances registered, runs as `screen` does today, so a game without GI meshes renders as
before. The screen probes' history resets on a camera cut (the renderer's `reset_history`, a
resize or a frame the GI view skipped), the GI's GPU memory is reported, the `r.gi.debug_view`
values `surface_cache` and `radiance_probes` show what the caches hold, and the competitive
rules hold the GI at the Medium preset's cost. The scope's card capture through the material
graph on the GPU is split out as LGT-43 (see "Split" below).

**Read first.** Module spec: "Global illumination" (items 1 to 5), "Baked fallback", "Threading
and memory", "Performance budgets" (competitive, "Screen probes + integrate", "GI lag"),
invariants 1, 4 and 5, "Risks" (competitive fairness). LGT-40's Built paragraph (validity, the
bent-normal visibility the gather already applies, "Still open"), LGT-39's and LGT-09's.
`euc_lighting/src/feature.rs` (`build_view`: the resolve's flags, `gi_screen`, the GTAO, SSGI
and resolve passes; `surface_cache_passes`, `screen_probe_passes`), `shaders.rs`
(`RESOLVE_WGSL`, `AMBIENT_WGSL`'s `ambient_irradiance`), `screen_probes_gpu.rs`,
`surface_cache_gpu.rs` (`SURFACE_CACHE_TRACE_WGSL`: `sdf_trace`, `card_radiance`, `rc_sample`),
`settings.rs`, `lighting-gi.settings.ron`.

**Change.** `euc_lighting`: `settings.rs`: `GiMethod::Sdf`, parsed from `sdf` and `hwrt` and the
default of Medium, High and Ultra; `screen_probe_gtao` (`r.gi.screen_probe_gtao`). New
`src/sdf_gi.rs`: the resolve's blend as a CPU twin (`sdf_gi_weight`, `sdf_gi_diffuse`), the
GI's reach, `GiMemory`. `screen_probes_gpu.rs`: a sixth, optional pass
`lighting.screen_probes.debug` writing the two debug views over the gather's output.
`feature.rs`: `build_view` decides per view whether it is the SDF GI view; that view skips SSGI,
binds `lighting.screen_probes.diffuse` as the resolve's GI texture with two new flags, and keeps
last frame's lit HDR for the probes; a cut resets the probes' history; `LightingDebug` gains
`SurfaceCache` and `RadianceProbes` and `r.gi.debug_view` is applied; `LightingHandle` gains
`gi_memory`; the feature's counters gain `gi.sdf_views` and `gi.memory_bytes`. `shaders.rs`:
`RESOLVE_WGSL` only (the blend and two debug codes; its new constants live in it, not in
`COMMON_WGSL`, which forward materials include). **The resolve's shader changes, but it is
lighting's own pipeline, built at run time from lighting's sources and the shading-model table:
no material's source, hash or PSO changes; no PSO re-cook.** No new crate, dependency or layer
edge. Docs: the module spec's Implementation status, this build spec, `lighting-gi.settings.ron`,
`progress.md`.

**API.**

```rust
// euc_lighting::settings
pub enum GiMethod { Baked, Screen, Sdf }                 // `sdf` and `hwrt` parse as Sdf
pub struct LightingSettings { /* … */ pub screen_probe_gtao: bool }
pub const SCREEN_PROBE_GTAO: &str = "r.gi.screen_probe_gtao";
pub const GI_DEBUG_VIEW: &str = "r.gi.debug_view";

// euc_lighting::sdf_gi
pub const SDF_GI_FADE: f32 = 0.2;                        // the last fifth of the reach fades out
pub fn sdf_gi_reach_m(s: &LightingSettings) -> f32;      // min(clipmap, radiance cache) half side
pub fn sdf_gi_weight(validity: f32, distance_m: f32, reach_m: f32) -> f32;
pub struct SdfGiPixel { pub probes: [f32; 4], pub fallback: [f32; 3], pub distance_m: f32,
    pub material_ao: f32, pub gtao: f32 }
pub fn sdf_gi_diffuse(px: &SdfGiPixel, reach_m: f32, gtao_on_probes: bool) -> [f32; 3];
pub struct GiMemory { pub surface_cache: u64, pub radiance_cache: u64, pub screen_probes: u64 }
impl GiMemory { pub fn total(&self) -> u64 }

// euc_lighting (graph names)
pub const SCREEN_PROBE_DEBUG_PASS: &str = "lighting.screen_probes.debug";

// LightingDebug gains SurfaceCache (code 8) and RadianceProbes (code 9).
// LightingHandle
pub fn gi_memory(&self) -> GiMemory;
```

**Steps.**
1. Tier selection. `GiMethod::Sdf` from `sdf` and `hwrt` (LGT-10 adds the hardware path) and
   Medium, High and Ultra's preset; `surface_cache` stays the switch that runs the caches. A
   view is the SDF GI view when the method is `Sdf`, the caches run and hold instances, the
   caches were planned from this view this frame and it is perspective. Every other view and
   frame runs as `Screen`; a capture face keeps `Baked`.
2. The resolve. In the SDF GI view SSGI is not run and `lighting.screen_probes.diffuse` is the
   resolve's GI texture (rgb irradiance, a validity). The weight is `validity` times a fade over
   the last `SDF_GI_FADE` of the reach (the smaller of the clipmap's and the radiance cache's
   coarsest half side) by the pixel's distance from the camera. The fallback is the lightmap's
   irradiance on a lightmapped pixel where the lightmap pass ran, else `ambient_irradiance`
   (probes, paged probes, the sky). Diffuse indirect light is
   `(fallback × (1 − w) × ao + probes × w × ao_p) × albedo × (1 − metallic) / π`, where `ao` is
   the material's occlusion times GTAO and `ao_p` the material's occlusion alone, or times GTAO
   with `r.gi.screen_probe_gtao` (LGT-40's gather already holds bent-normal visibility).
   Specular indirect light, its occlusion and the captures are unchanged.
3. History and camera cuts. The SDF GI view keeps last frame's lit HDR as a graph history (the
   screen probes' screen trace reads it); when that history is not valid (the renderer's
   `reset_history`, a resize, the first frame) or the GI view skipped a frame, the probes'
   history is reset before the frame is prepared. No black frame: the first frame after a cut
   is that frame's probes.
4. Debug views. With `r.gi.debug_view` `surface_cache` or `radiance_probes` in the SDF GI view,
   a pass after the gather overwrites the gather's output: `surface_cache` the cached radiance
   of the card under each pixel (a short trace from just off the surface back into it), magenta
   where none is resident; `radiance_probes` the radiance cache's light at the pixel in its
   normal's direction, magenta outside it. The resolve shows it unlit (codes 8 and 9). In any
   other view both show magenta. `off` and `light_complexity` map to the existing views; the
   values not built yet show nothing.
5. Memory. `gi_memory` sums the GPU bytes of the surface cache's atlas and buffers, the
   radiance cache and the screen probes; the counters report it each frame. Accounting under a
   `MemTag::Lighting` needs a new fixed tag in `euc_memory` (a core crate) and is left open.
6. Competitive rules. Beside the existing `r.gi.method = sdf`: `r.gi.probe_spacing` at least 16,
   `r.gi.rays_per_probe` at most 64, `r.gi.surface_cache_update_texels` at most 131,072,
   `r.gi.radiance_cache_update_probes` at most 2,048, and `r.gi.screen_probe_gtao` off: the
   Medium preset.

**Tests.** In `tests/sdf_gi.rs` (GPU tests skip without a GPU) and `sdf_gi.rs`'s unit tests:
`the_weight_fades_with_validity_and_reach` and `the_blend_keeps_energy` (unit: the twin's blend
is the fallback at weight 0, the probes at weight 1, linear between, and never brighter than
the brighter input), `sdf_and_hwrt_select_sdf_gi` (settings: tiers, parsing, the competitive
rules hold at Medium), `the_resolve_reads_the_screen_probes` (the renderer and the feature, a
floor under a uniform sky with GI instances: under `sdf` no `lighting.ssgi` pass, the
`DiffuseIndirect` debug view equals the CPU twin's blend of the probes' read-back output with
the sky's irradiance within 2% for 99% of floor pixels, on lavapipe), `no_gi_instances_runs_as_screen`
(no instances: SSGI runs and the image is the `screen` image), `other_views_fall_back` (an
orthographic second view runs SSGI), `a_camera_cut_resets_the_probe_history`
(after `Renderer::reset_history` the gathered history count restarts at 1),
`the_debug_views_show_the_caches` (`surface_cache` lit where the floor's card is resident;
`radiance_probes` the cache's light; neither magenta on the floor), `gi_memory_is_reported`.

**Settings.** `r.gi.method`: `sdf` and `hwrt` now select SDF GI in the resolve.
`r.gi.screen_probe_gtao` (new, off, live). `r.gi.debug_view` becomes live (`off`,
`light_complexity`, `surface_cache`, `radiance_probes`). Competitive rules as in step 6.

**Done when.** `cargo test -p euc_lighting --test sdf_gi`, `--test screen_probes`,
`--test radiance_cache`, `--test surface_cache`, `--test screen_space`, `--test gpu` and `--lib`,
`cargo run -p xtask -- check-settings`, `check-plan`, `check-deps`, `check-server` and
`cargo run -p xtask -- ci` pass.

**Review.** The resolve's blend and the twin do the same arithmetic; with no GI instances the
frame's graph and image are the ones before; only the SDF GI view changes; GTAO is not applied
twice by default; no material hash changes; no setting is read that the file does not declare
live.

**Split.** Capturing cards through each material's graph on the GPU (in place of the cook's
per-triangle colours) needs the material system's graph compiled to a card-capture variant, a
new material shader variant, so it changes material hashes and re-cooks PSOs; it is its own WP,
LGT-43, so this one changes none.

**Built.** As above: `GiMethod::Sdf` (from `sdf` and `hwrt`, the Medium, High and Ultra
preset), `euc_lighting::sdf_gi` (the blend's twin, the reach, `GiMemory`), the resolve reading
`lighting.screen_probes.diffuse` in the SDF GI view, the camera-cut reset, the debug pass
`lighting.screen_probes.debug` with `LightingDebug::SurfaceCache` and `RadianceProbes`,
`r.gi.debug_view` and `r.gi.screen_probe_gtao` live, `LightingHandle::gi_memory`,
`screen_probe_history_resets` and `sdf_gi_views`, the counters `gi.sdf_views` and
`gi.memory_bytes`, and five competitive rules. **Shaders and pipelines: `RESOLVE_WGSL` changes
(lighting's own resolve pipeline, rebuilt at run time; its new flags and constants live in it, not
in `COMMON_WGSL`), and one new compute pipeline. No material's source, hash or PSO changes; no
PSO re-cook. With no GI instances (every game today) the graph and the image are the ones before,
bit for bit (`no_gi_instances_runs_as_screen`).** No new crate, dependency or layer edge.
Provisional on: LGT-40, LGT-39 and LGT-09 (done; this builds on their code as merged on
`main`), and carries forward their Person checks on the reference GPU.
Choices made here (the owner delegated design decisions; no Open section is marked Decided):
- **`Sdf` is its own method; other views run as `screen`.** The screen probes run in the one view
  the caches follow (LGT-40). A second split-screen view, an orthographic view or a frame with no
  GI instances keeps SSGI rather than dropping to baked light alone: closest to the image a game
  had before, and what every scene without GI meshes still gets. A capture face keeps `baked`.
- **The fallback is per pixel, by validity and reach, not by whether the surface has cards.**
  The scope asked that surfaces without cards or fields blend to the baked GI. Screen probes are
  placed on the G-buffer and light every receiver, a dynamic mesh or a validator-flagged mesh
  included, so such a surface has valid probes; what it lacks is presence in the field as an
  occluder and a bouncer, which a receiver-side blend cannot fix (LGT-42's leak gate measures
  it). So the weight is where the probes cannot answer: their validity (no probe serves the pixel,
  or only weakly at an edge) times a fade over the last fifth of the reach, past which rays find
  neither field nor cache. The fallback is the lightmap where the lightmap pass drew one (so
  baked static geometry keeps its baked bounce at a distance), else `ambient_irradiance`.
- **GTAO is not applied to the probes by default** (LGT-40's Person check): the gather's
  bent-normal visibility already darkens creases; GTAO still darkens the fallback's share and
  specular. `r.gi.screen_probe_gtao` turns it on for a person to compare.
- **The camera cut is the graph's history.** The renderer already drops every view history on
  `Renderer::reset_history` (its camera-cut call) and on a resize; that is only known when a pass
  records, so the probes' first pass clears the uniform's history and last-frame HDR bits then. A
  frame the probes skipped (the GI view orthographic or absent) also resets them. No new renderer
  API. The first frame after a cut is that frame's probes (tested lit, not black).
- **Debug views in the probes' pipeline, shown by the resolve.** A sixth compute pass over the
  gather's output, using the trace's own WGSL, writes what the surface cache (a two-voxel trace
  back into the surface, its resident card's radiance) or the radiance cache (`rc_sample` along
  the normal) holds; the resolve shows `gi_tex` for codes 8 and 9, so no binding changes.
  Magenta marks nothing cached and any view without SDF GI.
- **Memory from the RHI's descriptors.** `gi_memory` sums each buffer's and texture's bytes as
  created (every mip, layer and sample), measured when the caches are planned and when the probes
  are made, and reported as counters; the screen probes match LGT-40's layout estimate to within
  its uniform and a 1 × 1 texture.
- **Competitive: Medium's cost.** Beside the existing `r.gi.method = sdf`: probe spacing at least
  16, rays at most 64, the surface cache's update at most 131,072 texels, the radiance cache's at
  most 2,048 probes, `r.gi.screen_probe_gtao` off.
- **Card capture through the material graph is LGT-43** (see "Split").

Measured here (lavapipe, llvmpipe LLVM 20.1): the resolve against the twin, 1,152 floor pixels at
64 × 48, 0 apart by more than 2%; `gi_memory` at that size and the High budget: surface cache
251.9 MB (the 256 MB budget's atlas), radiance cache 0.5 MB, screen probes 0.19 MB.

Still open:
- Goldens at Medium and High against the path-traced reference, `test_gi_response` and the leak
  test (LGT-42).
- Card capture through the material graph on the GPU (LGT-43).
- Rays that leave the field and the radiance cache read the sky; reading the baked probes there
  instead (cells not yet streamed, interiors past the reach) belongs in the screen probes' trace.
- Screen probes in more than one view (split screen), orthographic views; adaptive slot
  compaction (LGT-40's list).
- SDF GI's buffers under a `MemTag::Lighting` in the renderer's memory report: `euc_memory` has
  no such tag, and adding a fixed tag to a core crate is a person's call; `gi.memory_bytes` reports
  it meanwhile.
- `r.gi.debug_view` values `shadow_pages`, `hit_types` and `denoiser_history` show nothing yet.
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check:
- Carried to VER-20 (batch50-ruling.md B1). The budgets on the reference GPU at 1440p: "Screen probes + integrate" (1.5 ms, hard 2.2 ms) and
  "Total lighting GPU, competitive tier" (2.0 ms, hard 2.5 ms) with SDF GI on.
- Approved (delegated renderer, Decision Maker, 2026-12-08), batch50-ruling.md B1; the corner comparison goes with the VER-20 line. Whether GTAO stays off SDF GI's diffuse light by default (`r.gi.screen_probe_gtao`), comparing
  corners both ways.
- Approved (delegated renderer, Decision Maker, 2026-12-08), batch50-ruling.md B1. The fade over the last fifth of the reach (`SDF_GI_FADE`) and SSGI, not baked light, in views
  without screen probes.
- Already carried by their own rulings (VER-20, and VER-23's LGT-09 line). LGT-40's, LGT-39's and LGT-09's Person checks, carried forward.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch50-ruling.md` B1: MARK WITH CARRY (VER-20); record `reviews/done-sweep/LGT-41.md`, built in #879 (`2c2d4ce2`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `tests/sdf_gi.rs` from L6041). Every dependency is `done`. The 1440p GPU budgets are carried to VER-20.

### LGT-42 SDF GI gates: goldens, response and leaking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-41 | done |

**Goal.** The step-9 gate over the integrated SDF GI (module spec, "Task slicing" step 9):
goldens of the lit image at Medium and High against the path-traced reference (LGT-03),
`test_gi_response` for the budget row "GI lag after light switch / door open" (90% of the
converged indirect light within 4 frames, hard limit 8), and the leaking test of "Testing and
acceptance criteria" (luminance in a sealed room with the sun at noon at most 0.5% of the
exterior's), thin walls at the field's resolution included. Where a gate fails, the GI is fixed,
not the threshold; a fix too big for this WP is filed as its own.

**Read first.** Module spec: "Global illumination", "Performance budgets" ("GI lag"), "Testing
and acceptance criteria" (Golden, Response, Leaking), "Known traps" (screen-space data as the only
source), "Risks" (light leaking in dense interiors). LGT-39's, LGT-40's and LGT-41's Built
paragraphs (LGT-40 left visibility-weighted radiance cache reads to this gate's leak test).
`tests/common/mod.rs` (the boxes that build both the renderer's scene and the reference's),
`tests/screen_space.rs` (POST-03's bound rule), `tests/sdf_gi.rs`, `tests/screen_probes.rs`.

**Change.** `euc_lighting` tests: new `tests/sdf_gi_gates.rs` and `tests/common/gi.rs` (a block
as a GI mesh, its field and cards made as the cook's defaults make them); goldens
`tests/goldens/sdf_gi_reference.png` (with `.hash`), `sdf_gi_medium.png`, `sdf_gi_high.png`.
Fixes in `euc_lighting` the gates found (below): `screen_probes.rs` and `screen_probes_gpu.rs`
(the screen trace, the gather's validity and fallback), `surface_cache.rs` and
`surface_cache_gpu.rs` (card selection at a hit, `rc_sample`'s visibility), `radiance_cache.rs`
and `radiance_cache_gpu.rs` (hit distances a texel, the schedule), `sdf_gi.rs` and `shaders.rs`
(`RESOLVE_WGSL` only: the weight's sky case, the specular without captures). **Lighting's own
pipelines only: no material's source, hash or PSO changes; no PSO re-cook.** No new crate,
dependency, layer edge or setting. Docs: this build spec, the module spec's Implementation
status, `progress.md`.

**API.**

```rust
// euc_lighting::sdf_gi (changed)
pub fn sdf_gi_weight(validity: f32, distance_m: f32, reach_m: f32, baked: bool) -> f32;
pub struct SdfGiPixel { /* … */ pub baked: bool }
pub fn sdf_gi_specular(probes: [f32; 4], ambient: [f32; 3], w: f32) -> [f32; 3];

// euc_lighting::radiance_cache (new)
pub const PROBE_DEPTH_WORDS: usize = 8;        // 4-bit hit distances, eight texels a word
pub const PROBE_DEPTH_SCALE: f32 = 8.0;        // codes a spacing
pub const PROBE_DEPTH_OPEN: u32 = 15;          // no hit within 15/8 spacings
pub const PROBE_VISIBILITY_RAMP: f32 = 0.5;    // spacings past the hit over which a read fades
pub fn probe_depth_code(t: f32, spacing: f32) -> u32;
impl CpuRadianceCache { pub fn depth_code(&self, slot: u32, texel: u32) -> u32 }
```

**Steps.**
1. Scenes from the shared rig's boxes, each held by the GI caches with the cook's default field
   (8 samples a metre along the longest side, at most 64) and cards (16 texels a metre): a 6 m
   room on an open ground with a window the sun (30° up, 50,000 lux) shines through and a uniform
   3,000-nit sky, nearly all its inside light indirect; the same room with the window closed by a
   door block; two rooms sharing a wall, one roofless in the noon sun (80° up), one sealed.
2. The reference. The window room traced once by the GPU tracer at 4,096 samples a pixel (about
   two minutes on lavapipe) and checked in as an 8-bit image at the goldens' exposure, beside an
   FNV hash of the scene, the camera, the samples and the seed; a no-GPU test fails when the scene
   changes without it; `EUC_LIGHTING_BLESS_REFERENCE=1` traces it again.
3. Goldens. Medium and High presets at 256² for 32 frames, the last 8 averaged and box-filtered
   to 128² (the shared rig's rule); FLIP against the reference within POST-03's bound (measured
   times 1.3), at most half of screen-space GI's FLIP, the mean light within 20% of the
   reference's; and against the engine's own last image within FLIP 0.01 on the software driver.
4. Response. The closed window room converged (24 frames), then a door opened (the door block
   despawned and its GI instance removed) or a lamp switched on inside; the mean of the screen
   probes' gather each frame; frames until it first reaches 90% of the way to its converged value
   (the mean of frames 25 to 32 after); at Medium and High, at most 8 (the hard limit).
5. Leaking. The sealed room's camera faces the shared wall and the floor beside it; walls 40 cm,
   12.5 cm (one voxel of a cooked 6 m wall's field) and 10 cm (the spec's minimum for generated
   walls); the lit image's mean at most 0.5% of the exterior's luminance (the sunlit floor,
   `albedo / π × (E_sun sin θ + π L_sky)`), no 8 × 8 block over 1.3%; Medium and High.
6. Fix what fails (the gates found five leaks and a lag; see the Built paragraph).

**Tests.** `tests/sdf_gi_gates.rs`: `the_reference_is_the_scene_s`,
`medium_and_high_match_the_path_traced_reference`, `test_gi_response`,
`the_sealed_room_stays_dark`. The fixes keep `tests/sdf_gi.rs`, `screen_probes.rs`
(the GPU against the twin), `radiance_cache.rs` (the schedule test now also checks the central
probes each frame), `surface_cache.rs` and `sdf_gi.rs`'s unit tests (`the_weight_fades_with_validity_and_reach`
with the sky case, new `the_specular_is_only_ever_darkened`) passing.

**Settings.** None new or changed; the presets are what the gates run.

**Done when.** `cargo test -p euc_lighting --test sdf_gi_gates`, `--test sdf_gi`,
`--test screen_probes`, `--test radiance_cache`, `--test surface_cache`, `--test screen_space`,
`--test gpu` and `--lib`, `cargo run -p xtask -- check-plan` and `cargo run -p xtask -- ci` pass.

**Review.** The reference's scene matches the renderer's (one list of boxes builds both); the
bounds follow POST-03's rule with the measured values beside them; every fix keeps the twin and
the WGSL doing the same arithmetic (the GPU-against-twin tests pass); no material hash changes;
the radiance cache stays within its 64 MB budget.

**Built.** As above. **Shaders and pipelines: lighting's own only (`RESOLVE_WGSL`, the
screen probes' trace and gather, the surface cache's trace include, the radiance cache's update).
No material's source, hash or PSO changes; no PSO re-cook.** No new crate, dependency, layer edge
or setting.
Provisional on: LGT-41, LGT-40, LGT-39 and LGT-09 (done; this builds on and fixes their code as
merged on `main`), and carries forward their Person checks.
Measured on lavapipe (llvmpipe, LLVM 20.1):
- Goldens: FLIP against the reference Medium 0.1637, High 0.1504 (screen-space GI 0.7506); mean
  light 16.5% and 15.7% under the reference's. Before this WP's fixes: Medium 0.34, High 0.40,
  the room 1.5 to 1.7 times too bright.
- Response (frames to 90%): Medium door 4, lamp 8; High door 7, lamp 7 (High was 11 and 10).
- Leaking (the sealed room's mean, share of the exterior's 9,391 nits): Medium 0.061%, 0.076%,
  0.079% and High 0%, 0.014%, 0.016% for walls of 40, 12.5 and 10 cm; the brightest 8 × 8 block
  0.98%. Before the fixes the same sealed room under the sun alone held 205 nits on its ceiling.
- White furnace (a closed room emitting 100 nits at albedo 0.5, 201 nits expected): Medium 196.9,
  High 195.3 (2.1% and 2.9% under).
Choices made here (the owner delegated design decisions; no Open section is marked Decided):
- **The screen trace hands the world trace only what it has proven free.** It returned the
  distance at the step that found the ray behind a surface, already past the surface, and the
  world trace went on 10 cm back from there, inside or through a 20 cm wall, to read the sunlit
  outside. And the depth pyramid's march skipped a cell when the near end of the ray's segment
  was in front of the cell's closest depth, so a ray that crossed a surface inside the cell was
  never caught. Now a cell is skipped only when the whole segment is in front, and the hand-off is
  the last distance so proven. This was the largest leak, and it also finds hits the march missed.
- **A hit never reads a card that faces along the ray.** On a wall thinner than two field voxels
  the hit can land where the field's normal points either way, and the far side's card passed the
  two-voxel depth test: rays from inside read the sunlit outer face.
- **Radiance cache reads weighted by visibility** (LGT-40's open question, measured: without it
  High's sealed room kept 20 nits, 0.46% of the exterior, and its golden was 0.20). Each probe
  texel keeps its ray's hit distance in four bits (eighths of a spacing; 15 is open past 15/8
  spacings, beyond any read's √3), +11% of the cache's bytes (High 38.3 of 64 MiB with the
  clipmap at most); a read weights each of the eight probes by whether the point lies within that
  distance, fading over half a spacing past it. A quarter of a spacing darkened Medium's view
  beside a wall near the camera (one ray a texel is coarse there); half keeps the sealed rooms
  dark (above).
- **The radiance cache's round robin spends half on the central half of the finest level**, the
  probes the screen probes read in a room, so they are traced every frame at the presets' budgets
  instead of once in eight; this took High's response from 11 and 10 frames to 7 and 7. Probes new
  to their window and near changes still come first.
- **Validity measured against placement's own threshold.** A pixel is served once its probes
  weigh a quarter (below that placement adds an adaptive probe), so validity is
  `min(weight / 0.25, 1)`, not the raw weight; half the pixels of the room had validity under 1
  at creases and blended toward the fallback.
- **The sky is no fallback indoors.** With baked light behind the pixel (a lightmap or probes) the
  blend is by validity as LGT-41 built it; with only the sky, the probes are taken whole wherever
  any serves the pixel (`sdf_gi_weight`'s `baked`); and where none passes the plane test, the
  gather falls back to the nearby probes by distance alone at a token validity (1/64), so a crease
  pixel is never the sky's. The fade at the reach is unchanged.
- **The specular without captures is darkened by the GI.** It read the sky (or the probe volume)
  in a sealed room; it is now scaled per channel by the screen probes' irradiance over that
  source's at the normal, never brightened (`sdf_gi_specular`), so outdoors it keeps the sky's
  reflection and indoors it takes the room's share. With captures the captures answer, unchanged.
- **The reference is checked in, not traced each run**: 4,096 samples (two minutes on lavapipe)
  keep its noise under the differences measured; the hash test keeps it honest.
- **Gates at the hard limits and measured bounds.** The response gate asserts the hard limit (8);
  the golden bounds follow POST-03's rule (measured times 1.3), as LGT-04's did when its goldens
  sat over the High ceiling.
Still open:
- The goldens are over the module spec's ceilings (FLIP 0.10 Medium, 0.05 High): the walls and
  ceiling away from the sunlit patch are 20% to 35% darker than the reference and the floor below
  the window about half (block ratios in the PR); the mean light is 16% under. The furnace holds
  within 3%, so the loss is scene-specific (the light through the window and its bounces).
  Filed as LGT-44.
- Response: the target of 4 frames holds only for Medium's door. Two lags remain by design: in a
  room most screen-probe rays hit surfaces on screen and read last frame's image (one frame), and
  the surface cache adds one bounce a frame (with albedo 0.5, 90% of the bounces needs about four
  frames after the first). A history restart on a large change did not help (tried). LGT-44.
- The gather is noisy: the view's mean indirect light swings about ±10% frame to frame after
  converging (probe jitter, one sample a texel); the spec's temporal row (≤ 1% variance, 300
  frames) is not measured here. LGT-44.
- The white furnace is 2.1% (Medium) and 2.9% (High) under its expected radiance, against the
  spec's 2% energy row, which is not a test yet. LGT-44.
- The `eucalyptus` MCP server did not connect, so the board was not updated.
- Person checks (delegated, Decision Maker, 2026-12-08, qa-lead): met; the bounds and the response gate approved as interim, with the spec's values held by LGT-44; SSGI's 0.75 accepted; the carried checks settled at those WPs' markings (batch51-ruling B2).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch51-ruling.md` B2: MARK; record `reviews/done-sweep/LGT-42.md`, built in #885 (`a092d3e4`), merged tree = #885's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### LGT-43 Card capture through the material graph on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-41 | done |

**Goal.** The surface cache's cards (LGT-09) hold each texel's albedo, emissive, normal and depth,
captured on the CPU from per-triangle colours a game passes (`capture_cards`). A textured,
masked or parameter-driven material bounces one flat colour, or whatever colour its caller
averaged. This WP captures cards through each material's own graph on the GPU: a card-capture
shader variant of the material system (an orthographic raster of the mesh into a card's
rectangle, the graph's outputs written as the card's attributes), drawn by lighting when a
card becomes resident and again when its material instance's parameters change, so a red and
green wall bounces red in front of its red half and green in front of its green half. The
per-triangle capture stays as the CPU twin for flat-parameter materials and as the fallback
while a material's capture pipeline compiles.

**Read first.** Lighting module spec: "Global illumination" item 3, "Data formats and schemas"
(surface cards), Integration points (materials: "a hit-lighting permutation (albedo, normal,
emissive)"). Materials module spec: "Shader modules and permutations", "PSO pipeline", the
Implementation status paragraphs on the resolve variant (MAT-03, `ShaderVariant::Resolve`),
masked shadows (`MaskedShadowDraw`, the pattern this WP follows) and the `vt_residency`
variant (REND-45, a variant compiled only on demand). LGT-09's Built paragraph (capture,
`downsample_capture`, the atlas formats), LGT-44's (`card_albedo`) and LGT-42's
(`tests/sdf_gi_gates.rs`). `euc_materials`: `compile.rs` (`compile`, `fragment_entry`),
`shader.rs` (`resolve_pipeline`, `vertex_layout`), `runtime.rs` (`ResolvePart`, `add_resolve`,
`update_instance`), `pso.rs` (`PsoCook::set_resolve`). `euc_renderer`: `scene.rs`
(`MaskedShadowDraw`, `GpuScene::set_masked_shadow_draws`), `mesh.rs` (`MeshPool`,
`MeshHandle`). `euc_lighting`: `surface_cache.rs`, `surface_cache_gpu.rs`, `feature.rs`
(`surface_cache_passes`).

**Change.** `euc_renderer`: new `card_capture.rs` (the contract both sides share: the uniform,
its WGSL, the target formats, the group 0 layout) and `CardCaptureDraw` with
`GpuScene::{set_card_capture_draws, card_capture_draws, request_card_captures,
card_capture_requests}`. `euc_materials`: `ShaderVariant::CardCapture` (Surface and Masked),
`MATERIAL_CARD_WGSL` and the entries `vs_material_card` and `fs_material_card`,
`card_capture_pipeline`, the runtime's capture parts compiled for the materials lighting
requests, `PsoCook::set_card_capture`. `euc_lighting`: `GiMeshDesc::gpu` (the renderer mesh and
the material of each index range), `surface_cache.rs` (`capture_cards_flat`, the twin for
flat-parameter materials, and `CardMaterial`), `surface_cache_gpu.rs` (the capture: a raster a
card into scratch targets, then `lighting.surface_cache_capture` box-filters it into the atlas
and applies `card_albedo`), `feature.rs` (requests and draws captures), `settings.rs`
(`r.gi.surface_cache_captures`). **No existing material module's text or hash changes, and no
existing pipeline changes: the variant is a separate module compiled only for materials whose
meshes the surface cache holds with a GPU source. Its pipelines are new PSO records: a PSO
cook with card capture on (`PsoCook::set_card_capture`) cooks them, so a project that turns
SDF GI on must re-cook its PSOs.** No new crate, dependency or layer edge (`euc_materials`
already dev-depends on `euc_lighting`). Docs: both module specs' Implementation status, this
build spec, the materials build spec's note, `lighting-gi.settings.ron`, `progress.md`.

**API.**

```rust
// euc_renderer::card_capture (new)
pub const CARD_CAPTURE_FORMATS: [Format; 4];  // base+valid, normal+depth, emissive, rough/metal/occl/front
pub const CARD_CAPTURE_DEPTH: Format;         // Depth32Float, nearest wins (Less)
pub const CARD_CAPTURE_UNIFORM_BYTES: u64;
pub const CARD_CAPTURE_WGSL: &str;            // struct CardCapture, @group(0) u_card
pub struct CardCaptureUniform { pub mesh_to_clip: [[f32; 4]; 4], pub axis: [f32; 3],
    pub extent: f32, pub two_sided: bool }
impl CardCaptureUniform { pub fn for_card(lo: [f32; 3], hi: [f32; 3], axis: CardAxis-like
    (component, positive), mesh_min: [f32; 3], mesh_max: [f32; 3]) -> Self;
    pub fn to_bytes(&self) -> [u8; CARD_CAPTURE_UNIFORM_BYTES as usize] }
pub fn card_capture_layout_desc() -> BindGroupLayoutDesc;   // group 0
// euc_renderer (scene.rs)
pub struct CardCaptureDraw { pub material: MaterialId, pub bind_group: BindGroup,
    pub pipeline: PipelineHandle, pub two_sided: bool, pub revision: u64 }
impl GpuScene { pub fn request_card_captures(&mut self, materials: BTreeSet<MaterialId>);
    pub fn card_capture_requests(&self) -> &BTreeSet<MaterialId>;
    pub fn set_card_capture_draws(&mut self, draws: Vec<CardCaptureDraw>);
    pub fn card_capture_draws(&self) -> &[CardCaptureDraw] }

// euc_materials
pub enum ShaderVariant { Raster, Resolve, CardCapture }
pub const VS_CARD: &str = "vs_material_card"; pub const FS_CARD: &str = "fs_material_card";
pub fn card_capture_pipeline(label: &str, compiled: &CompiledGraph) -> PsoRecord;
impl MaterialRuntime { pub fn card_capture_status(&self, instance: &str) -> Option<InstanceStatus>;
    pub fn card_capture_wgsl(&self, material: &str, switches: &BTreeMap<String, bool>) -> Option<String> }
impl PsoCook { pub fn set_card_capture(&mut self, on: bool) }

// euc_lighting::surface_cache
pub struct GiMeshGpu { pub mesh: MeshHandle, pub parts: Vec<(Range<u32>, MaterialId)> }
pub struct GiMeshDesc { pub cards: MeshCards, pub sdf: MeshSdf, pub captures: Vec<CardCapture>,
    pub gpu: Option<GiMeshGpu> }
pub struct CardMaterial { pub base_color: [f32; 3], pub roughness: f32, pub metallic: f32,
    pub emissive: [f32; 3] }
pub fn capture_cards_flat(positions: &[[f32; 3]], indices: &[u32],
    parts: &[(Range<u32>, CardMaterial)], cards: &MeshCards) -> Result<Vec<CardCapture>, LightingError>;
pub const CARD_CAPTURE_SUPERSAMPLE_LOG2: u32 = 2;
// LightingHandle
pub fn read_surface_cache_attributes(&self, device: &Device) -> Result<CardAttributes, LightingError>;
pub fn surface_cache_capture_stats(&self) -> CardCaptureStats;   // gpu captures, cpu uploads, pending
```

**Steps.**
1. The variant. `ShaderVariant::CardCapture` compiles a Surface or Masked graph (others are an
   error, as Resolve's) to its own module: the view prelude made private (as the UI domain's: no
   group 0 view), `CARD_CAPTURE_WGSL` at group 0, `MATERIAL_CARD_WGSL`, the generated
   `evaluate_material` (the same graph walk; implicit derivatives, as the raster variant), and
   two entries. `vs_material_card` takes the renderer's static vertex layout and maps a mesh-space
   position through the card's `mesh_to_clip`: x and y the card's uv axes over its box, z the
   distance in from the card's face over the mesh's extent along its axis. `fs_material_card`
   builds the surface in mesh space (the view direction the card's look direction, time 0),
   evaluates the graph, discards a Masked graph's cut-out texels, and writes four targets: the
   base colour times the vertex colour with alpha 1, the shading normal (normal maps included)
   in mesh space with the depth in the box (0 at the face, 1 at the far side), the emissive,
   and roughness, metallic, occlusion and whether the texel sees a front face (always for a
   two-sided instance, whose back faces' normals are flipped). Instance overrides (tint,
   emission) are per instance and cards are per mesh, so they are not captured.
2. The runtime. `GpuScene::card_capture_requests` names the renderer materials (instances)
   lighting needs captured. For each, the runtime compiles its module's capture part on demand
   (`add_card_capture`, as `add_resolve`; kept on the module and swept with it, a failure kept),
   requests its pipeline (`materials.<m>.card`, cull none, `CARD_CAPTURE_FORMATS`, depth `Less`),
   and once it is ready publishes a `CardCaptureDraw` with the instance's group 3 and a revision
   that moves whenever the instance's parameter block or bindings are written. Materials
   lighting does not request compile nothing.
3. Lighting asks and draws. A `GiMeshDesc` with `gpu` names a renderer mesh (`MeshHandle`) and
   the material of each of its index ranges. Each frame the feature requests the materials of
   resident cards with a GPU source. A resident card is captured on the GPU when every part's
   draw is published and its signature (rectangle, level, the parts' revisions) differs from
   what its rectangle holds: when it became resident, when it moved level, and when a part's
   parameters changed. Until then its CPU capture is uploaded as before (the fallback). At most
   `r.gi.surface_cache_captures` cards a frame, nearest first; the rest wait a frame.
4. The capture. A card is rasterised at its resident size times `2^s` (`s = min(level, 2)`, so
   the scratch stays at most 1024 a side) into scratch targets, every part drawn with its
   material's pipeline and group 3; then `lighting.surface_cache_capture` (compute) box-filters
   each `2^s × 2^s` block as `downsample_capture` does (valid where at least half the block is),
   applies `card_albedo` to the base colour, roughness and metallic, and writes the atlas's
   albedo, normal and depth, and emissive at the card's rectangle. Both are one graph pass
   before the light pass, so the card is lit with its new attributes the same frame.
5. The twin. `capture_cards_flat` is `capture_cards` with per-part flat materials, through
   `card_albedo`: what the GPU captures for a material whose outputs are constants on a mesh
   with face normals, at levels up to 2. `read_surface_cache_attributes` reads the atlas back for
   tests.
6. The cook. `PsoCook::set_card_capture(true)` adds one `materials.<m>.card` record a Surface
   and Masked permutation to the manifest; off (the default) the manifest is unchanged.

**Tests.** `euc_materials`: unit tests `card_capture_compiles_for_surface_and_masked_only`,
`the_card_variant_leaves_every_raster_and_resolve_module_unchanged` (the standard modules'
hashes against `main`'s, pinned), `card_capture_records_enter_the_manifest_only_when_on`;
`tests/card_capture.rs` on lavapipe: `the_gpu_capture_matches_the_cook_on_untextured_meshes`
(a box and an L of flat standard materials at levels 0 to 2: every texel's validity equal, albedo
within one 8-bit step, normal within 1e-3, depth within a half-float step, against
`capture_cards_flat` quantised as the atlas stores it), `a_textured_wall_bounces_its_own_colours`
(the textured gate scene below), `changing_a_parameter_recaptures_the_card`,
`a_masked_material_captures_its_holes`, `only_requested_materials_compile_a_capture`.
The textured gate scene: a sunlit floor beside a wall whose material samples a texture that
is red on its left half and green on its right; after the caches converge, the floor's cards in
front of each half against the twin of the same wall split into a red and a green box (within
5%), and against the per-triangle capture of the wall's mean colour (the red-to-green ratio of
the floor's bounce at least 3 times closer to the twin's). `euc_lighting`: `tests/surface_cache.rs`
`capture_cards_flat_matches_capture_cards`, and LGT-44's gates (`tests/sdf_gi_gates.rs`) pass
unchanged.

**Settings.** New, live: `r.gi.surface_cache_captures` (cards captured through the material
graph a frame; Low and Medium 16, High and Ultra 64).

**Done when.** `cargo test -p euc_materials`, `cargo test -p euc_lighting --test surface_cache
--test sdf_gi_gates --lib`, `cargo test -p euc_renderer --lib`, `cargo run -p xtask --
check-settings`, `check-plan`, `check-deps`, `check-server` and `cargo run -p xtask -- ci` pass.

**Review.** No existing module's WGSL or hash changes (pinned); the capture variant compiles only
on request, so a game without GI cards makes no new module or pipeline. The capture's resolve
and `downsample_capture` agree (the twin test). A card whose material is compiling or failed
keeps its CPU capture. No per-frame GPU allocation beyond the scratch grown to the largest card.

**Spec.** "Global illumination" item 3; LGT-09's Built paragraph ("Still open"); split from
LGT-41.

**Built.** As above. **A new material shader variant, `ShaderVariant::CardCapture`:
its modules and pipelines (`materials.<m>.card`) are new, so a project that turns SDF GI on with
GI meshes that name their materials, and cooks PSOs with `PsoCook::set_card_capture(true)`, must
re-cook its PSO payload to prewarm them.** No existing material module's text or hash changes
(the pinned `STANDARD_OPAQUE_HASH` and `standard_modules_hash_as_before_virtual_textures` pass
unchanged, so no golden was reblessed), and no existing pipeline, binding or graph pass changes:
the variant compiles only for materials a GI mesh's `gpu` names, and a cook without
`set_card_capture` writes the manifest it wrote before (tested). The surface cache's albedo,
normal and depth, and emissive atlas layers gain `STORAGE` usage (the capture writes them);
their formats, sizes and the light and combine passes are unchanged. No new crate, dependency
or layer edge. Provisional on: LGT-41, LGT-44 and LGT-09 (review), and carries forward their
Person checks.
Measured on lavapipe (llvmpipe, LLVM 20.1):
- The GPU capture against the cook's (`capture_cards_flat`) on a two-material box at levels 0,
  1 and 2 (18 cards, 2,600 texels): every texel's validity equal, albedo within two 8-bit steps
  (the scratch stores the base colour in 8 bits before the BRDF's albedo), depth within 1e-3,
  emissive within 1e-3 relative, normals within 0.004 (the standard material's flat normal map
  is 8-bit: its 128 is 0.0039 off 0.5, as in the G-buffer).
- The textured gate scene: the floor's red-over-green ratio in front of the wall's left half
  against its right, `(R/G left) / (R/G right)`: 1.327 captured through the material, 1.332 for
  the twin built of a red and a green box (0.4% apart), 1.000 for the per-triangle capture of
  the wall's one colour.
Choices made here (the owner delegated design decisions; no Open section is marked Decided):
- **A separate variant, not an entry in every module.** An entry added to the raster module
  would change every Surface and Masked module's text and hash and re-cook every shipped PSO;
  a module of its own (as the resolve variant is) leaves them as they are, and is compiled only
  where it is used. The spec's hit-lighting permutation (albedo, normal, emissive) is the same
  shape and can reuse it.
- **The contract lives in the renderer** (`euc_renderer::card_capture`, `CardCaptureDraw`),
  as masked shadows' `MaskedShadowDraw` does: lighting never depends on the material crate
  (no new layer edge). Lighting names the materials it wants
  (`GpuScene::request_card_captures`), the material feature compiles their variant and
  publishes a draw with the instance's group 3 and a revision that moves with every write of
  its parameters, and lighting draws it.
- **The variant writes the graph's outputs; lighting makes them card attributes.** Four
  targets (base colour, normal and depth, emissive, roughness/metallic/occlusion/facing), then
  lighting's own compute pass box-filters them to the card's level as `downsample_capture`
  does and applies LGT-44's `card_albedo`, from the same table. The material system knows
  nothing of the surface cache's formats or BRDF fit, and the twin stays exact.
- **Mesh space, no view.** The capture draws the cooked mesh in its own space (a GI mesh's cards
  and field are per mesh, shared by its instances), so instance overrides (tint, emission) and
  world-position-driven graphs see the mesh's space and are not captured per instance; time is
  0. Virtual textures sample what is resident and write no feedback (no pixel of a view), as
  shadow entries.
- **Facing from the rasteriser.** No culling; a one-sided material's back faces write that they
  are back faces (an invalid texel, as the CPU capture's), a two-sided one's count as front with
  their normals flipped. The card's projection mirrors on positive cards, which the uniform
  tells the shader.
- **Supersampled to the cooked resolution.** A card is rasterised at its resident size times
  `2^min(level, 2)` (at most 1,024 a side), so at levels 0 to 2 the GPU filters the same texels
  the CPU capture does; farther cards filter a 4 × 4 block. Scratch targets grow to the largest
  capture and are kept.
- **When.** A card is captured when its rectangle does not hold its current capture: it became
  resident or changed level, or a part's draw revision moved; the plan's new cards first, at
  most `r.gi.surface_cache_captures` a frame (Low and Medium 16, High and Ultra 64). Until its
  materials are published, or past the frame's budget, a new card gets its CPU capture, so
  nothing is ever black; the GPU capture replaces it a frame or two later.
- **The CPU capture stays.** `GiMeshDesc::captures` is the fallback and the only capture of a
  mesh without `gpu`; `capture_cards_flat` is the twin for flat materials and what a cook step
  can run without a GPU.
Still open:
- The capture's GPU time on a real GPU: each card is a render pass and a compute dispatch; a
  camera cut over hundreds of new cards spreads them over frames by the budget. Batching cards
  into one pass (a scratch atlas) if a person's measurement asks for it.
- Skinned and world-position-offset meshes: the capture draws the static vertex layout only
  (GI meshes are static). Instance overrides and per-instance materials of one mesh are not
  captured (cards are per mesh).
- The asset cook does not yet fill `GiMeshDesc::gpu` (games pass it with the mesh they upload);
  wiring cooked GI meshes to their renderer mesh and material instances is the cook's next step
  with LGT-30's `MeshGiProcessor`.
- The `eucalyptus` MCP server did not connect, so the board was not updated.
- Person check: PSO payloads of projects that turn SDF GI on are cooked again with
  `PsoCook::set_card_capture(true)`; the payload gains one `materials.<m>.card` record a Surface
  and Masked permutation. No existing record changes.
- Person check: the textured gate's bounds (within 5% of the twin, three times closer than the
  per-triangle capture) as the gate for this WP.
- Person check: LGT-44's, LGT-42's, LGT-41's and LGT-09's Person checks, carried forward.
- Person checks (delegated, Decision Maker, 2026-12-08, qa-lead): met; the PSO re-cook is a project's step when it turns SDF GI on (the default cook and every existing record unchanged); the textured gate's bounds approved; the capture's GPU time carried to VER-20; the cook's filling of `GiMeshDesc::gpu` filed as LGT-50; the carried checks settled at those WPs' markings (batch53-ruling B1).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch53-ruling.md` B1: MARK WITH CARRY (VER-20, the capture's GPU time) and FILING (LGT-50); record `reviews/done-sweep/LGT-43.md`, built in #897 (`4fa3e937`), merged tree = #897's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### LGT-44 SDF GI to the spec's goldens, response and stability

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-42 | done |

**Goal.** Bring the integrated SDF GI to the module spec's rows where LGT-42's gates measure it
short, by finding where the window room's light is lost and fixing the GI, never the threshold:
goldens at FLIP 0.10 (Medium) and 0.05 (High) against the path-traced reference (LGT-42: 0.164
and 0.150, the mean light 16% under), the response target of 4 frames (LGT-42: light switched on
8 frames at Medium, 7 at High), the white furnace within 2% (2.1% and 2.9% under, not a test
yet), and the temporal row (≤ 1% variance over 300 frames, not measured). Then tighten LGT-42's
gates to what is reached. A row out of reach on this architecture keeps its gate at what is
measured, with the measurements, a Person check and a follow-up WP.

**Read first.** Module spec: "Global illumination" (items 1 to 5), "Performance budgets" ("GI
lag"), "Testing and acceptance criteria" (Golden, Energy, Temporal), "Known traps" (a fudge factor
caught by the furnace). LGT-42's Built paragraph ("Still open") and `tests/sdf_gi_gates.rs`;
LGT-09's (the card update), LGT-39's (the radiance cache) and LGT-40's (the screen probes) Built
paragraphs. `units::brdf_cos` (the BRDF the reference and the resolve share).

**Change.** `euc_lighting`: `screen_probes.rs` and `screen_probes_gpu.rs` (the probes' SH, the
gather, a radiance cache read's trust), `surface_cache.rs` and `surface_cache_gpu.rs` (the card
albedo for the engine's BRDF, a texel's ray origin, the bounce's blend, `rc_sample`'s weight),
`radiance_cache.rs` (the weighted sample), `sdf_gi.rs` and `shaders.rs` (`RESOLVE_WGSL` only:
the specular without captures). Tests: `tests/sdf_gi_gates.rs` (new energy and stability gates,
the bounds), `tests/common/gi.rs` (cards capture `card_albedo`); goldens reblessed where the
image changes. **Lighting's own pipelines only: no material's source, hash or PSO changes; no
PSO re-cook.** No new crate, dependency, layer edge or setting. Docs: this build spec, the
module spec's Implementation status, `progress.md`.

**API.**

```rust
// euc_lighting::surface_cache (new)
pub fn specular_albedo(roughness: f32, f0: f32) -> f32;   // white-sky albedo of the GGX lobe
pub fn card_albedo(base: [f32; 3], roughness: f32, metallic: f32) -> [f32; 3];
pub fn bounce_blend(estimate: [f32; 3], old: [f32; 3]) -> f32;

// euc_lighting::screen_probes (new)
pub const SP_SH_FIT_MAX: f32 = 4.0;
pub fn project_sh_at(radiance: &[[f32; 3]; SCREEN_PROBE_TEXELS], n: [f32; 3]) -> [[f32; 4]; 3];

// euc_lighting::sdf_gi (changed): the factor on the environment, and radiance added
pub fn sdf_gi_specular(probes: [f32; 4], ambient: [f32; 3], w: f32) -> ([f32; 3], [f32; 3]);
```

**Steps.**
1. Measure where the light goes: the window room's lit image, the screen probes' gathered
   irradiance and the surface cache's card radiance at each pixel (LGT-41's debug view), each
   against the reference in 8 × 8 blocks; the same against a reference traced with Lambertian
   surfaces, to split off the BRDF's specular lobe (LGT-43's question: the boxes have flat
   colours, so card colours being per-triangle explain none of this scene's error).
2. Fix what the measurements find, each in the twin and the WGSL alike, and keep every
   GPU-against-twin test passing.
3. The white furnace as a test: a closed room whose every surface emits 100 nits; the gathered
   irradiance over π against `E / (1 − ρ)`, ρ the cards' albedo as stored.
4. The temporal row as a test: the window room, a static camera, 300 frames after 32; each
   pixel's σ / μ of the lit image, and the view's mean's.
5. Tighten LGT-42's bounds: the golden bounds to the spec's ceilings where they are reached
   (else measured × 1.3), the response to the target where it is reached (else the measured
   frames), the leaking bounds kept.

**Tests.** `tests/sdf_gi_gates.rs`: `medium_and_high_match_the_path_traced_reference`,
`test_gi_response`, `the_sealed_room_stays_dark` (bounds tightened or kept),
`the_white_furnace_keeps_its_energy` and `the_gi_is_stable_over_300_frames` (new). Unit tests
`card_albedo_matches_the_brdf` (the table against `brdf_cos` integrated numerically) and
`the_specular_reflects_the_room_s_light` (was `the_specular_is_only_ever_darkened`). The twins'
tests (`tests/screen_probes.rs`, `tests/surface_cache.rs`, `tests/radiance_cache.rs`,
`tests/sdf_gi.rs`) pass unchanged in their bounds.

**Settings.** None new or changed.

**Done when.** `cargo test -p euc_lighting --test sdf_gi_gates`, `--test sdf_gi`,
`--test screen_probes`, `--test radiance_cache`, `--test surface_cache`, `--test screen_space`,
`--test gpu` and `--lib`, `cargo run -p xtask -- check-plan` and `cargo run -p xtask -- ci` pass.

**Review.** Every fix is the GI's, not a scale on the result (the furnace holds); the twin and
the WGSL do the same arithmetic (the GPU-against-twin tests pass); no material hash changes; the
bounds follow the spec's numbers where reached and POST-03's rule where not, with the measured
values beside them; GPU memory and pass time unchanged or reported.

**Built.** As above. **Shaders and pipelines: lighting's own only (`RESOLVE_WGSL`'s
specular without captures, the screen probes' trace, filter and gather, the surface cache's light
pass and its trace include's `rc_sample`). No material's source, hash or PSO changes; no PSO
re-cook.** No new crate, dependency, layer edge or setting; GPU memory unchanged (no buffer or
format grows). Pass times on lavapipe within its run-to-run noise of `main`'s (screen probes'
trace 22 to 36 ms against 25 to 37, filter 1.8 to 2.1 against 1.8 to 2.0, gather about 5 ms in
both; the cards' light pass at Medium 8.4 to 9.4 ms against 9.9 to 21.6); no real-GPU sample.
Provisional on: LGT-42, LGT-41, LGT-40, LGT-39 and LGT-09 (review; this changes their code as
merged on `main`), and carries forward their Person checks.
Measured on lavapipe (llvmpipe, LLVM 20.1), LGT-42's numbers in brackets:
- Goldens: FLIP against the reference Medium 0.0950 (0.1637), High 0.0802 (0.1504); mean light
  4.6% under and 0.9% over the reference's (16.5% and 15.7% under).
- Response (frames to 90%): door 4 and 4 (4 and 7), lamp 6 and 6 (8 and 7) at Medium and High.
- White furnace (new test; every surface of a closed room emits 100 nits, expected 209.0 nits of
  incoming radiance): Medium 206.4 (−1.26%), High 205.5 (−1.67%).
- Temporal (new test; 300 frames of a static camera, lit HDR, no TAA): each pixel's σ/μ 19.3%
  at Medium and 11.2% at High on average; the view's mean σ/μ 1.86% and 1.64%.
- Leaking: the sealed room's mean 0.010% to 0.013% of the exterior's at both tiers (0% to
  0.079%), the brightest 8 × 8 block 1.16% at Medium beside the 40 cm wall (0.98%), under the
  1.3% bound.
Where the light went (step 1, High, 8 × 8 blocks against the reference): the cards were roughly
right (walls 70% to 110%) but the screen probes' gather read walls and ceiling at 50% to 80%;
and a reference traced with Lambertian surfaces came out 10% darker everywhere, the rough GGX
lobe of the engine's BRDF, which the cards relit as Lambertian. Card colours are flat in every
gate scene, so per-triangle card capture (LGT-43) explains none of this error.
Choices made here (the owner delegated design decisions; no Open section is marked Decided):
- **Each probe's L1 SH is fitted to its exact irradiance at its own normal.** L1 reads a bright
  source in front of a surface up to a quarter dark (`E = Φ/4 + Φ/2 · cos θ` against `Φ cos θ`),
  which is the sunlit patch seen from the walls and ceiling. The filter now also sums the 64
  texels' cosine-weighted radiance at the probe's normal and scales the SH per channel to give
  it (at most 4×), so L1 keeps the interpolation and the bent normal's variation and the probe's
  own plane is exact (`project_sh_at`). The gather's format is unchanged. This was the largest
  fix (the view's indirect light from 111 to 143 nits against the reference's 152).
- **Cards capture the BRDF's reflectance, not the base colour** (`card_albedo`): the diffuse
  albedo plus the GGX lobe's white-sky albedo, from a 17-entry table checked against `brdf_cos`
  integrated numerically (`specular_albedo`; 0.019 for a fully rough dielectric, 0.086 for a
  smooth one). The cache relights cards as Lambertian, so the lobe's view dependence is not kept,
  only its energy. Callers that build `GiMeshDesc` pass it (the gate scenes do).
- **The gather no longer darkens the probes by its screen-space visibility.** The bent normal is
  kept as the direction the SH is read at; the visibility factor counted the occluders the probes'
  own rays already see, lit (a white furnace lost 5% to 8% to it near corners).
- **The specular without captures takes the room's own light.** LGT-42's factor (the sky's or
  probes' reflection darkened by the GI, never brightened) is kept and the probes' irradiance
  beyond that source's is added as even radiance (`sdf_gi_specular` now returns both). A room lit
  by its lamps or a furnace reflects that light; the screen probes read the lit image, so its
  missing specular had fed back into the GI.
- **A radiance cache read past the near field is trusted only where it is seen.** `rc_sample`
  now returns the share of the trilinear weight its probes keep after LGT-42's visibility test;
  a screen-probe ray takes the cache only where that is at least half (`SP_RC_TRUST`) and traces
  on to the cards elsewhere (beside walls, where probes beyond the wall fade over half a spacing).
  A tighter fade instead (a quarter spacing) brought back the dark patches LGT-42 saw (FLIP
  0.116). The furnace went from −4.2% to −1.5%.
- **A card texel's shadow and bounce rays start one field voxel off the surface, not two.** The
  hit threshold is a quarter voxel; two voxels of a 16 m ground slab (25 cm voxels) moved the
  sunlit patch on the floor's cards 0.87 m toward the window under a 30° sun. Half a voxel scored
  better (Medium 0.0925) but drew thin dark lines at some card edges where blocks meet.
- **The cards' bounce blend follows large changes** (`bounce_blend`): half the new estimate as
  before, or its relative change in luminance where larger. A door opened now reaches 90% in 4
  frames at both tiers. Taking every estimate whole changed the image's noise by under 3% of
  itself (the screen probes dominate it) and gave the lamp 5 frames; the half floor is kept for
  the radiance cache, which reads the cards.
- **Gates.** Medium's golden at the spec's 0.10; High's by POST-03's rule at 0.105 (measured
  × 1.3; LGT-42's were 0.213 and 0.196); the mean light within 8% (was 20%); the door at the
  4-frame target, the lamp at 6 (both were 8); the furnace at the spec's 2%; the temporal row at
  measured × 1.3 (per-pixel σ/μ 0.251 and 0.146, the view's 0.025); the leaking bounds kept.
Still open:
- High's golden is over the spec's 0.05 (0.0802): the window's reveals and the wall above it
  are 20% to 80% bright, the box's and the walls' far corners 10% to 20% dark (block ratios in
  the PR). Filed as LGT-45.
- The lamp takes 6 frames against the 4-frame target: the screen probes' gather keeps 8 frames
  of history, clamped to its probes' spread, and a light's later bounces arrive within that
  spread; a frame of screen-trace lag and a bounce a frame remain by design. LGT-45.
- The temporal row: each pixel's σ/μ is 11% (High) to 19% (Medium) frame to frame without TAA
  (probes move within their tile each frame and trace 64 rays). Read as relative variance
  (σ²/μ²) that is 1.26% and 3.7% against the spec's 1%; read as σ/μ it is ten to twenty times
  over. LGT-45.
- The `eucalyptus` MCP server did not connect, so the board was not updated.
- Person check: High's golden bound (0.105) over the spec's ceiling (0.05), the lamp's response
  bound (6) over the target (4), and the temporal bounds, until LGT-45.
- Person check: the reading of the temporal row's "≤ 1% variance" (relative variance σ²/μ², or
  σ/μ), and whether it applies before or after TAA.
- Person check: the reblessed goldens `sdf_gi_medium.png`, `sdf_gi_high.png`,
  `surface_cache_medium.png` and `surface_cache_high.png` (the atlas's shadows moved with the
  ray origin).
- Person check: LGT-42's, LGT-41's, LGT-40's, LGT-39's and LGT-09's Person checks, carried
  forward.
- Person checks (delegated, Decision Maker, 2026-12-08, qa-lead): met; the bounds (High's golden 0.105, the lamp 6 frames, the temporal gate at measured × 1.3) approved as interim, with the spec's values held by LGT-46 and LGT-47 through LGT-45; the temporal row read as batch52-ruling Q3 sets it (σ²/μ² a pixel, lighting's output before TAA); the four reblessed goldens approved; the carried checks settled at those WPs' markings (batch52-ruling B2).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch52-ruling.md` B2: MARK; record `reviews/done-sweep/LGT-44.md`, built in #894 (`051e8f04`), merged tree = #894's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### LGT-45 SDF GI's High golden, light-switch response and temporal stability

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-44 | done |

**Goal.** Bring the rows LGT-44 left short to the module spec's numbers, by finding what holds
each one back and fixing the GI, never the threshold: High's golden at FLIP 0.05 against the
path-traced reference (LGT-44: 0.0802), the light-switch response at the 4-frame target (the
lamp took 6 at both tiers), and the temporal row (LGT-44: each pixel's σ/μ 19.3% at Medium and
11.2% at High without TAA; the view's mean 1.86% and 1.64%). Then tighten LGT-44's gates to
what is reached. A row out of reach on this architecture keeps its gate at what is measured,
with the measurements, a Person check and a follow-up WP.

**Read first.** Module spec: "Global illumination" (items 1 to 5), "Performance budgets" ("GI
lag"), "Testing and acceptance criteria" (Golden, Energy, Temporal, Response, Leaking), "Known
traps". LGT-44's Built paragraph ("Still open") and `tests/sdf_gi_gates.rs`; LGT-40's (the
screen probes' gather and history) and LGT-09's (the cards' bounce) Built paragraphs.

**Change.** `euc_lighting`, as measured to land: `screen_probes.rs` and `screen_probes_gpu.rs`
(the gather and its history), `surface_cache.rs` and `surface_cache_gpu.rs` (the cards' bounce)
where a fix is found; `tests/sdf_gi_gates.rs` (the bounds, and the stability gate's report of
the share of pixels whose relative variance is within 1%); goldens reblessed where the image
changes. **Lighting's own pipelines only: no material's source, hash or PSO changes; no PSO
re-cook.** No new crate, dependency or layer edge. Docs: this build spec, the module spec's
Implementation status, `progress.md`. (As built: the test and the docs only; see Built.)

**API.** None public; a change to the gather keeps the twin and the WGSL in step.

**Steps.**
1. Measure where High's golden loses: FLIP and the ratio to the reference in 8 × 8 blocks, and
   the floor the reference's own noise sets (FLIP of the reference against itself blurred).
2. Split the temporal noise by source: the probes' placement jitter, their ray jitter, and
   the caches beneath them (each frozen in turn), and the gather's history length with and
   without its clamp.
3. Follow a lamp switched on frame by frame through the cards, the lit image and the gather,
   with and without the gather's history.
4. Fix what the measurements find, in the twin and the WGSL alike, keeping every
   GPU-against-twin test, the white furnace and the leaking gates passing.
5. Tighten LGT-44's bounds where reached (the spec's numbers, else measured × 1.3 by POST-03's
   rule), never loosening one.

**Tests.** `tests/sdf_gi_gates.rs`: `medium_and_high_match_the_path_traced_reference`,
`test_gi_response`, `the_gi_is_stable_over_300_frames` (also reports the share of pixels whose
σ²/μ² is within 1%), `the_white_furnace_keeps_its_energy`, `the_sealed_room_stays_dark`, bounds
tightened or kept. The twins' tests (`tests/screen_probes.rs`, `tests/sdf_gi.rs`) pass unchanged in their
bounds.

**Settings.** None new or changed.

**Done when.** `cargo test -p euc_lighting --test sdf_gi_gates`, `--test sdf_gi`,
`--test screen_probes`, `--test surface_cache`, `--test radiance_cache`, `--test gpu` and
`--lib`, `cargo run -p xtask -- check-plan`, `check-settings` and `cargo run -p xtask -- ci`
pass.

**Review.** The fix is the GI's, not a scale on the result (the furnace holds); the twin and
the WGSL do the same arithmetic; no material hash changes; the bounds follow the spec's numbers
where reached and POST-03's rule where not, with the measured values beside them; GPU memory and
pass time unchanged or reported; the rows out of reach have their measurements and a follow-up.

**Built.** Measurements and two designs; **no engine change is shipped**: each change
that moved a row also broke a gate LGT-44 set, so this WP ends in its own "out of reach" branch
(the gates kept, the measurements below, follow-ups LGT-46 and LGT-47). The only code change is
the stability gate's report, which now gives the share of pixels whose relative variance is
within 1% beside σ/μ. **No shader, pipeline, material, hash or PSO changes; no PSO re-cook.** No
new crate, dependency, layer edge or setting; GPU memory and pass times unchanged. Provisional
on: LGT-44, LGT-43, LGT-42, LGT-41, LGT-40, LGT-39 and LGT-09 (review), and carries forward
their Person checks.
Measured on lavapipe (llvmpipe, LLVM 20.1), `main` as LGT-44 left it: goldens FLIP 0.0950
(Medium) and 0.0802 (High); door 4 and 4 frames, lamp 6 and 6; per-pixel σ/μ 19.3% and 11.2%,
the view's mean σ/μ 1.86% and 1.64%, 38.6% and 45.3% of pixels with σ²/μ² within 1%; white furnace −1.26% and −1.67%.
Where High's golden loses (step 1):
- 8 × 8 blocks against the reference: the concave creases (the wall-to-wall corner, the ceiling's
  edge, the wall under the window) are 120% to 185% of the reference and carry most of FLIP's
  error (0.15 to 0.30 a block); the ceiling and the far wall are 77% to 95%. At eight times the
  exposure the engine's image shows blotches a probe tile across: the probes' noise that 8
  frames of clamped history and the golden's 8-frame average leave.
- The reference's own noise is a floor: the reference against itself blurred 3 × 3 scores FLIP
  0.024 (5 × 5: 0.048), so a perfect smooth image would spend about half of High's 0.05.
- The gather's bent normal brightens the creases: it tilts a crease pixel's normal toward the
  open room, and since LGT-44 nothing darkens it. Reading the SH at the pixel's normal: High
  0.0716, Medium 0.0920. But the sealed room's brightest block beside its 40 cm wall goes from
  1.16% to 1.43% of the exterior (gated at 1.3%) and the lamp at High from 6 frames to 7 (its
  curve is noisy), so it is not shipped: LGT-47.
- GTAO on the GI (`r.gi.screen_probe_gtao`): High 0.0829 and 4.5% dark. A short-range occlusion
  in the gather that replaces the occluded share of the probes' light with the occluders' own
  last-frame light (energy-neutral in a furnace): 0.0716 to 0.0696 beside the bent normal's
  removal, a small part of the creases' error.
Where the temporal noise comes from (step 2, High, 100 frames):
- Probe placement jitter frozen: 11.2% to 8.3%; ray jitter frozen: 9.3%; both frozen: 1.26%
  (the view's mean 0.15%). The probes' sampling is the noise; the caches beneath add about 1.3%.
- The gather's history at 8, 16 or 32 frames, clamped to its 4 or 5 probes' range: 11.1% to
  11.2% at each length; the clamp, not the length, sets it. Unclamped at 32 frames: 5.7%.
- No history at all: 13.7%.
The lamp (step 3): without the gather's history it still takes 5 frames (15%, 57%, 68%, 84%,
94% of the change): the first frame reaches 15% because screen-trace hits read last frame's lit
image, which has no lamp yet, and the cards' indirect light settles over about six updates (one
bounce an update, blended at least half). With screen hits off the first frame is still 16%.
The design tried (step 4; commits 8fbce59 and f43a71f on this branch, not merged): each uniform
probe tile keeps change statistics in the filter pass (its probe's exact irradiance as
luminance: a mean, a relative variance about a drift, the frames since its last change, its
probe's depth; reprojected by motion), 32 bytes a tile twice; a change (off the mean by 3σ and
50%) restarts the count, the pixels it serves keep no history for 4 frames, a drift holds it
short; the gather caps a pixel's history by its tiles' counts instead of clamping it to the
probes' range. With the bent normal removed: per-pixel σ/μ 8.4% (High) and 14.1% (Medium), the
view's 1.09% and 1.31%; lamp 5 and 5, door 4 and 4; goldens 0.0712 and 0.0896. But the white
furnace at High falls to −2.22% (the spec's 2%) and the sealed room's block to 1.68% (gated at
1.3%). The clamp was hiding both: it pulls the history toward the probes' typical value, which
masks a leaking probe at the sealed room's wall top and favours the bulk of a furnace's rays
over its few dim ones; and a history inside the bounce loop (gathered light, the lit image,
the screen traces) slows each bounce by its length, so a 32-frame history takes about 66 frames
to settle a room of albedo one half (without history High's furnace is −1.7%, with it −2.2% at
64 frames). LGT-46.
Choices made here (the owner delegated design decisions; no Open section is marked Decided):
- **Ship no engine change.** Every candidate moved a row and broke a gate: a gate is never
  loosened, and the leak and the furnace are the spec's own rows.
- **The stability gate reports the literal reading.** The module spec asks for each pixel's
  luminance variance within 1%; the gate now prints the share of pixels whose σ²/μ² is at most
  1% beside the mean σ/μ, for the reading's Person check. Its bounds are unchanged.
- **The gates are kept as LGT-44 set them**; none was reached tighter.
Still open:
- High's golden is 0.0802 against 0.05: the creases (LGT-47) and the probes' noise (LGT-46);
  the reference's own noise spends about half of 0.05.
- The lamp takes 6 frames against 4: the first frame after a switch sees 15% (screen hits read
  last frame's image), and the cards and the gather each average the later bounces. LGT-46.
- The temporal row: σ/μ 19.3% and 11.2% a pixel, the view's 1.86% and 1.64%, without TAA.
  LGT-46.
- The `eucalyptus` MCP server did not connect, so the board was not updated.
- Person check: High's golden bound (0.105) over the spec's 0.05, the lamp's bound (6) over the
  target (4), and the temporal bounds, until LGT-46 and LGT-47.
- Person check: the reading of the temporal row (σ²/μ² a pixel, or σ/μ; each pixel or on
  average; before or after TAA), now with the share of steady pixels measured.
- Person check: whether High's 0.05 is judged against this reference (4,096 samples a pixel,
  whose own noise scores 0.024 against itself blurred) or a less noisy one.
- Person check: LGT-44's, LGT-43's, LGT-42's, LGT-41's, LGT-40's, LGT-39's and LGT-09's Person
  checks, carried forward.
- Person checks (delegated, Decision Maker, 2026-12-08, qa-lead): met; the bounds are LGT-44's, approved as interim, with the spec's values held by LGT-46 and LGT-47; the temporal row read as batch52-ruling Q3 sets it; the reference's own noise is LGT-47's (a less noisy reference, the 0.05 unchanged); the carried checks settled at those WPs' markings (batch53-ruling B2).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch53-ruling.md` B2: MARK, with LGT-43 (B1); record `reviews/done-sweep/LGT-45.md`, built in #904 (`84c45da7`), merged tree = #904's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### LGT-46 Screen probes' history held by a change test

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-45 | done |

**Goal.** The temporal row and the lamp's 4 frames, by LGT-45's design: each probe tile's
change statistics (mean, relative variance about a drift, frames since its last change) cap the
gather's history in place of the clamp to its probes' range, which LGT-45 measured as what keeps
the history from averaging (High 11.2% per pixel at any length clamped, 8.4% with the tiles).
First fix what the clamp was hiding: the probe that leaks at the sealed room's wall top (1.68%
of the exterior in one block, gated at 1.3%) and the furnace's loss under a long history (High
−2.2% at 64 frames against −1.7% without history). Then the lamp's first frame and the cards'
bounce, as far as they reach the 4-frame target without breaking another gate.

**Read first.** Module spec: "Testing and acceptance criteria" (Temporal, Response, Energy,
Leaking), "Performance budgets" ("GI lag"); LGT-45's Built paragraph and its commits 8fbce59 and
f43a71f (the tiles' GPU and twin code); `tests/sdf_gi_gates.rs`. The temporal row is read as
`reviews/done-sweep/batch52-ruling.md` Q3 sets it (σ²/μ² a pixel, lighting's output before TAA).

**Change.** `euc_lighting`: `screen_probes.rs` and `screen_probes_gpu.rs` (the tiles' change
test, the gather's history, the trace's back texels, the history's rounding);
`tests/screen_probes.rs` (the tiles against the twin); `tests/sdf_gi_gates.rs` (the bounds);
the goldens `sdf_gi_medium.png` and `sdf_gi_high.png` reblessed. **Lighting's own pipelines
only: no material's source, hash or PSO changes; no PSO re-cook.** No new crate, dependency,
layer edge or setting.

**API.** `screen_probes::{tile_update, history_cap, round_half}` and the constants they read
(`SCREEN_PROBE_MAX_HISTORY` now 16, `SP_CHANGE_SIGMAS`, `SP_CHANGE_FLOOR`, `SP_SETTLE`,
`SP_DRIFT_BLEND`, `SP_DRIFT_SIGMAS`, `SP_DRIFT_HISTORY`); `CpuScreenProbes::tiles`;
`ScreenProbesGpu::read_tiles`. The twin and the WGSL do the same arithmetic.

**Tests.** `tests/sdf_gi_gates.rs`: all six, bounds tightened where reached. `tests/screen_probes.rs`:
`the_gpu_matches_the_twin` also holds each tile's statistics (counts exactly, mean and variance
within 1%). Unit tests: `a_still_tile_keeps_its_history_and_a_switch_drops_it`,
`a_tile_whose_light_climbs_keeps_a_short_history`, `the_history_rounds_to_halves_without_bias`.

**Settings.** None new or changed.

**Done when.** `cargo test -p euc_lighting --test sdf_gi_gates`, `--test screen_probes`,
`--test sdf_gi` and `--lib`, `cargo run -p xtask -- check-plan`, `check-settings` and
`cargo run -p xtask -- ci` pass.

**Review.** The fixes are the GI's, never a scale on the result (the furnace holds); the twin
and the WGSL do the same arithmetic; no material hash changes; bounds at the spec's numbers
where reached and by POST-03's rule where not, none loosened; GPU memory reported.

**Built.** LGT-45's change test lands, with the two faults it exposed fixed. **Lighting's own
pipelines only (the screen probes' trace, filter and gather shaders); no material, hash or PSO
changes; no PSO re-cook.** No new crate, dependency, layer edge or setting. Provisional on:
nothing (LGT-45 is `done`).
- **The history follows a per-tile change test** (LGT-45's design, from its commits): the
  filter pass keeps, for each uniform probe tile, its probe's exact irradiance as luminance
  averaged over the frames since the tile's last change, a relative variance about a drift, the
  count and the probe's depth, reprojected by motion (`tile_update`, `sp_tile_update`; two
  buffers of 32 bytes a tile). A value off the mean by 3σ and by half the mean restarts the
  count, and the pixels the tile serves keep no history for 4 frames; a steady drift holds the
  count to 4 frames past that. The gather caps each pixel's history by its four tiles' counts
  (`history_cap`, at most 16 frames) instead of clamping it to its probes' range.
- **A probe's back texels mirror its front** (the leak). A texel facing more than 0.25 into the
  probe's own surface gets no ray and took the radiance cache's light that way; at the sealed
  room's wall top and under its roof the cache's probes there see the sunlit side through
  40 cm of wall and roof within their visibility ramp, and the SH carried that light to the
  gather's neighbouring normals (a block at 1.16% of the exterior clamped, 1.68% without the
  clamp, as the screen traces fed it back). Such a texel now takes the texel of its mirror image
  in the probe's plane, which is traced. Medium's brightest block went from 1.16% to 0.029%; the
  goldens improved too (Medium 0.0950 to 0.0753 before the re-trace).
- **The history rounds to halves without bias** (the furnace). It is Rgba16Float; a 16-frame
  history moves by a sixteenth of each difference, which the store's rounding (toward zero on
  lavapipe) dropped once under a half's step, so a history climbing to a steady light stopped
  short of it: High's furnace was −2.22% and flat from frame 15 (it was never the bounce
  loop's lag: frozen jitter gave the same, a 4-frame history −1.8%, an Rgba32Float one −1.67%).
  The gather now rounds each channel to one of the two halves around it with a hashed dither
  (`round_half`), which the store converts exactly: −1.67% at High, −1.17% at Medium, as
  without a history. GPU memory unchanged but the tiles' 64 bytes a uniform probe (0.9 MB at
  1440p with 16-pixel tiles).
Measured on lavapipe (llvmpipe, LLVM 20.1), against the reference LGT-47 re-traced: goldens FLIP
0.0739 (Medium) and 0.0697 (High), mean light within 2%; door 4 and 4 frames, lamp 5 and 6;
per-pixel σ/μ 8.39% (Medium) and 7.75% (High), the view's mean σ/μ 1.17% and 1.10%, 58.2% and
58.9% of pixels with σ²/μ² within 1%; white furnace −1.17% and −1.67%; sealed room means 0.006%
(Medium) and at most 0.023% (High), brightest block 0.029% and 0.127%. The GPU matches the twin
on every tile's count and within 1% on their means and variances.
Choices made here (the owner delegated design decisions; no Open section is marked Decided):
- **Mirror, not zero, for the back texels.** Zero would darken the SH's reading at a normal
  tilted toward the surface; the mirror keeps the front hemisphere's lateral variation and holds
  nothing from behind the plane.
- **Rounding in the shader, not a 32-bit history.** Rgba32Float gives the same furnace for
  59 MB more at 1440p; the dither costs a hash a pixel and adds noise of a quarter of a half's
  step.
- **The lamp stays at 6 frames.** With the change test the first frame after a switch reaches
  about 20% (screen hits read last frame's image, and the cards are relit that frame but carry
  a small share), then the light climbs a bounce a frame through the lit image (High 19%, 71%,
  81%, 89%, 87%, 92%): one bounce a frame of a room of albedo one half reaches 90% on the fourth
  frame after the first only without noise. Sending the first frame's screen hits to the cards
  gave less (the cards' later bounces settle over about ten updates), and the cards' bounce blend
  is LGT-44's, held for the radiance cache's noise.
- **Gates tightened** by POST-03's rule: High's golden 0.105 to 0.091, the per-pixel σ/μ 0.251
  and 0.146 to 0.110 and 0.101, the view's 0.025 to 0.016, the sealed room's brightest block
  1.3% to 0.17%; the door at 4, the lamp at 6, the furnace at the spec's 2% and Medium's golden
  at its 0.10 kept.
Still open:
- The lamp takes 6 frames at High (5 at Medium) against the 4-frame target: a bounce a frame
  through the lit image, see Choices. LGT-51 owns it.
- The temporal row: 58.9% (High) and 58.2% (Medium) of pixels have σ²/μ² within 1% before
  TAA; the rest is the probes' placement and ray jitter that 16 frames of history leave.
  LGT-51 owns it.
- The `eucalyptus` MCP server was not connected, so the board was not updated.
- Person check, answered by `reviews/pr1009-lgt47-ruling.md` (the qa-lead's approval): the
  tightened bounds and the reblessed goldens `sdf_gi_medium.png` and `sdf_gi_high.png`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 4: MARK; built in #1009 (`2d9e6c76`); goldens and bounds approved in `reviews/pr1009-lgt47-ruling.md` (its conditions met); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

### LGT-47 SDF GI's crease light for the High golden

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-45 | done |

**Goal.** High's golden at FLIP 0.05: the creases were 120% to 185% of the reference, because
the gather read the probes' SH at a bent normal that tilts a crease toward the open room and
nothing darkens it since LGT-44. Read the SH at the pixel's normal once the leak at the wall
top (LGT-46) no longer breaks the sealed room's gate. Before judging 0.05, re-trace the window
room's reference with more samples until its FLIP against itself blurred 3 × 3 is at most 0.01,
update `sdf_gi_reference.hash`, and rebless `sdf_gi_reference.png` with the qa-lead's approval;
the 0.05 does not change. If the re-trace's cost is out of reach for a test, say so with the
figures for a person to rule (`reviews/done-sweep/batch53-ruling.md` Q2). The reference's noise
is measured as FLIP between two traces with different seeds, at most 0.01, by
`reviews/pr1009-lgt47-ruling.md`, in place of the "against itself blurred 3 × 3" measure, which
has a floor of about 0.022 from the room's edges.

**Read first.** Module spec: "Testing and acceptance criteria" (Golden, Leaking); LGT-45's
Built paragraph; LGT-46.

**Change.** `euc_lighting`: the gather in `screen_probes.rs` and `screen_probes_gpu.rs` (the
bent normal removed); `tests/sdf_gi_gates.rs` (the reference's samples and High's bound);
`tests/goldens/sdf_gi_reference.png` and `.hash` traced again. Lighting's own pipelines only;
no material, hash or PSO changes. Docs: this build spec, the module spec's Implementation
status, `progress.md`.

**API.** None public (`SP_BENT_RADIUS_M`, crate-private, removed).

**Tests.** `tests/sdf_gi_gates.rs`: `the_reference_is_the_scene_s` (the new hash),
`medium_and_high_match_the_path_traced_reference`, `the_sealed_room_stays_dark`.

**Settings.** None new or changed.

**Done when.** As LGT-46, which lands with it.

**Review.** The crease fix is the gather's, not a darkening of the result; the sealed room and
the furnace hold; the reference is the scene's (its hash), traced by the test's own code.

**Built.** With LGT-46 in one change. **Lighting's own pipeline only (the gather); no material,
hash or PSO changes; no PSO re-cook.** No new crate, dependency, layer edge or setting.
- **The gather reads the probes' SH at the pixel's normal** (LGT-45's change, in its commits):
  the screen-space bent normal is gone from the twin and the WGSL. With LGT-46's mirrored back
  texels the sealed room stays at 0.13% or less in any block, so the gate LGT-45 saw it break
  holds tighter than before.
- **The reference is traced at 65,536 samples a pixel** (`GI_REF_SPP`; 4,096 before), by the
  test's own code with `EUC_LIGHTING_BLESS_REFERENCE=1`, 26 minutes on lavapipe on four cores;
  `sdf_gi_reference.hash` follows.
Measured on lavapipe: High's golden 0.0697 (0.0802 before both WPs; 0.0706 against the old
reference), Medium's 0.0739, mean light 1.3% and 1.9% under the reference.
Where the reference's own noise stands (window room, 128 × 128, two traces with different seeds
at each count):

| Samples a trace | FLIP between the two | FLIP against itself blurred 3 × 3 |
|---|---|---|
| 4,096 | 0.0229 | 0.0243 |
| 8,192 | 0.0179 | 0.0232 |
| 16,384 | 0.0144 | 0.0225 |
| 32,768 | 0.0113 | 0.0222 |
| 65,536 | 0.0093 (seeds 7 and 8, measured against the checked-in reference) | not measured |

The blurred measure does not fall with samples: a 3 × 3 blur softens the room's edges as much as
its noise, so it settles near 0.022 whatever the count, and the WP's "at most 0.01 against
itself blurred" cannot be reached by tracing longer. Between two independent traces the noise
falls about a fifth a doubling, to 0.0093 measured at 65,536 (seed 8 against the checked-in
seed-7 reference, `ci-logs/lgt46-47-pr1009-two-seed-65536.log`), so that count was chosen:
the reference's noise is now about a fifth of High's 0.05 where it was about half.
Choices made here (the owner delegated design decisions; no Open section is marked Decided):
- **65,536 samples, measured between two traces.** See the table; the 0.05 is unchanged.
- **No short-range occlusion in the gather.** LGT-45's energy-neutral occlusion gained 0.002;
  not worth a new term in the bounce loop.
Still open:
- High's golden is 0.0697 against the spec's 0.05 (gated at 0.091 by POST-03's rule). The
  probes' noise (LGT-46's Still open) and the creases' residue remain: LGT-51 owns it.
- Person check, answered by `reviews/pr1009-lgt47-ruling.md` (the qa-lead's approval): the
  re-traced `sdf_gi_reference.png` (65,536 samples) and its hash, and the reference's noise
  measured between two traces (0.0093) in place of the blurred one.
- Person check, answered by the same ruling: High's golden bound (0.091) over the spec's 0.05,
  until LGT-51.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 5: MARK; built in #1009 (`2d9e6c76`); the reference, its two-seed noise (0.0093) and High's bound approved in `reviews/pr1009-lgt47-ruling.md` (its conditions met); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

### LGT-48 The cook's BC6H nudge for run-time captures at Ultra

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | APIPE-40 | todo |

**Scope.** Filed by the #926 review of APIPE-40 (`reviews/p4m-pr926-review-b.md` C6, optional).
The cook nudges every two-region mode within 5/4 of the best; run-time captures' GPU encoder
(`lighting.capture_encode_two_region`) nudges the best block alone (1/1, LGT-34's choice and
cost), so baked and run-time captures can differ in a few blocks, always in the cook's favour.
Once a reference-GPU sample of `bench_capture_encode` (High) shows headroom under the "Capture
BC6H encode" row (≤ 0.3 ms, hard limit 0.6 ms; VER-20's person check), add an Ultra-only
setting (declared in `lighting-gi.settings.ron`) that builds the 5/4 variant
(`capture_encode_wgsl(true, (5, 4))`, which `runtime_captures`' parity tests already hold to
`bc6h_encode_block` bit for bit on llvmpipe) for run-time captures, with that variant's cost
measured on the reference GPU (on lavapipe, before review C6, the 5/4 encode was 303.7 ms
against 168.9 ms for LGT-34's). The
cook's bytes and `TEXTURE_PROCESSOR_VERSION` do not move.

**Spec.** "Performance budgets" (Capture BC6H encode); APIPE-40's Built paragraph
(`build/assets/asset-pipeline.md`).

### LGT-10 Hardware RT GI and hit lighting

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | LGT-41, RHI-16 | todo |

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
| P4 | M | LGT-14 | done |

**Goal.** Per view, lighting writes a coarse lighting volume on its own light grid: in every
cell, the light arriving there as L1 spherical harmonics (the local lights in the cell's
froxel, shadowed where they have a shadow map, and the ambient light from the probes or the
sky) and how much of the sun gets through (the cascades and the sun occlusion map). It is
published through the renderer's forward-lighting contract as `forward.lighting_volume`, with a
reader, `fwd_volume_irradiance`, that gives the diffuse light for any normal at any point in
O(1): four texture reads and the directional lights, whatever the number of lights. It is for
what is drawn too often to walk a light list each time: lit particles at weather scale (rain,
snow, dust, smoke), where VFX-07's per-vertex `fwd_direct` stops scaling, and later hair cards,
foliage cards and the fog's ambient. The volume costs nothing in a view where nothing reads it:
the pass that writes it is culled with its transient texture.

**Split.** The outline (L) was the volume and its readers. This WP is the volume, the contract
hook and its CPU twins (M). Lit particles reading it is **VFX-27** (outline, in the VFX build
spec): it changes VFX's lit stage and its material modules, so it is the VFX owner's. The fog
reading it is not filed: see "The fog's grid and this one" below.

**The fog's grid and this one.** ENV-05 built its own froxel grid rather than wait for this
WP. The two stay separate, each for its own job:
- **The fog's grid** (environment, 16-pixel tiles, `r.env.fog_slices` slices on the square of
  the depth to `r.env.fog_far_m`) holds a participating medium and integrates it front to
  back. It must be fine, because god rays are the sun's shadow sampled at every froxel, and it
  exists only while there is fog.
- **This volume** (lighting, on lighting's light grid: 64-pixel tiles and 32 log slices,
  optionally subdivided) holds light, not a medium. It is coarse because its readers are soft
  (particles, cards), and it is lighting's because its contents are lighting's: the light lists,
  the local shadow maps, the probes and the sky's SH. Each cell lies inside exactly one froxel
  of the light grid, so it walks that froxel's list and culls nothing of its own (ENV-D3).
- Sharing one grid would make either the fog coarse (no shafts) or the volume fine (the fog's
  921,600 froxels at 1440p, each walking a light list and four PCF taps, for readers that
  blur it anyway). Neither is good for a small game or a huge one.
- They can share data, not a grid: the fog's light pass could read this volume for its local
  lights and ambient (one read instead of a list walk and a probe blend) and keep its own sun
  shadow per froxel. That trades the fog's per-froxel local light for the volume's coarser one,
  so it is the environment owner's call, measured on a real GPU; no WP is filed for it here.

**Read first.** Module spec: "Phase 2 path" (clustered assignment, the probes, the sky),
"Integration points" (vfx, environment), the invariants. LGT-14's Built paragraph above and
`euc_renderer/src/forward_light.rs` (the contract, `ForwardLightReads`, `ForwardBindings`, the
twin) and `shaders.rs` (`FORWARD_LIGHT_WGSL`). `euc_lighting`: `feature.rs` (`build_view`, the
cluster pass, the captures), `shaders.rs` (`COMMON_WGSL`, `AMBIENT_WGSL`, `CLUSTER_WGSL`,
`sun_shadow`, `local_shadow`, `sun_occlusion`), `cluster.rs`, `probes.rs` (`ShL2`). ENV-05,
ENV-14 (the sky's SH; its Still open on the forward contract's hemispheres), ENV-06
(`SunOcclusion`) and ENV-19 (the fog part of the contract at bindings 10..=12) in the
environment build spec; VFX-07 and VFX-26 in the VFX build spec; REND-14 in the renderer's.

**Change.** `euc_renderer`: `src/forward_light.rs` (the volume part of the contract: names,
`ForwardVolume`, `forward_volume_layout_entries`, `ForwardVolumeReads`, fallbacks in
`ForwardBindings`, the twin's `volume_*`), `src/shaders.rs` (`FORWARD_VOLUME_WGSL`), `src/lib.rs`
(exports). `euc_lighting`: `src/volume.rs` (new: the grid, the L1 maths and the CPU twin of the
pass), `src/shaders.rs` (`VOLUME_WGSL`), `src/feature.rs` (the pass, the publish, captures of
array textures, `LightingHandle::read_volume`), `src/settings.rs`, `src/lib.rs`;
`tests/volume.rs` (new). `lighting-gi.settings.ron`: two new settings. No new crate or crate
edge; no material, VFX or environment code changes; no existing pipeline layout changes, so no
material module's hash changes and no cooked PSO is cooked again.

**API.**

```rust
// euc_renderer::forward_light
/// Uniform, ForwardVolume::BYTES: the volume's cell counts and its subdivision of the light
/// grid. 2D array texture, Rgba16Float: the volume (below).
pub const FORWARD_VOLUME: &str = "forward.volume";
pub const FORWARD_LIGHTING_VOLUME: &str = "forward.lighting_volume";
/// Texel blocks along x, one a coefficient: block 0 is (L0 rgb, the sun's visibility), blocks
/// 1, 2 and 3 the L1 coefficients of y, z and x (rgb, 0), each `dims[0]` texels wide.
pub const FORWARD_VOLUME_BLOCKS: u32 = 4;
pub struct ForwardVolume { pub dims: [u32; 3], pub detail: u32 }
impl ForwardVolume { pub const BYTES: u64 = 32; pub fn to_bytes(&self) -> [u8; 32]; }
/// Group 2 bindings 13..=15: 13 ForwardVolume (uniform), 14 the volume (float, 2D array),
/// 15 a linear clamping sampler (the renderer's).
pub fn forward_volume_layout_entries(visibility: ShaderStages) -> Vec<BindGroupLayoutEntry>;
pub struct ForwardVolumeReads { .. }
impl ForwardVolumeReads {
    pub fn declare(pass: &mut PassBuilder<'_>) -> Self;
    pub fn published(&self) -> bool;
    pub fn entries(&self, ctx: &PassContext<'_>, bindings: &ForwardBindings) -> Vec<BindGroupEntry>;
}
pub mod twin {
    /// `fwd_volume_irradiance` given the volume's four coefficients at the point.
    pub fn volume_irradiance(light: &ForwardLight, cell: &[[f32; 4]; 4], n: Vec3) -> [f32; 3];
    /// `fwd_volume_isotropic`: the mean radiance over the sphere, for isotropic scatterers.
    pub fn volume_isotropic(light: &ForwardLight, cell: &[[f32; 4]; 4]) -> [f32; 3];
}

// euc_renderer::shaders::FORWARD_VOLUME_WGSL, after FORWARD_LIGHT_WGSL
fn fwd_volume_at(p: vec3<f32>, px: vec2<f32>) -> array<vec4<f32>, 4>;
fn fwd_volume_irradiance(p: vec3<f32>, n: vec3<f32>, px: vec2<f32>) -> vec3<f32>;
fn fwd_volume_isotropic(p: vec3<f32>, px: vec2<f32>) -> vec3<f32>;

// euc_lighting::volume
pub struct VolumeGrid { pub dims: [u32; 3], pub detail: u32, pub tile_px: f32, .. }
impl VolumeGrid {
    pub fn for_grid(grid: &ClusterGrid, detail: u32) -> Self;
    /// The light grid's froxel that holds cell (x, y, z).
    pub fn froxel_of(&self, x: u32, y: u32, z: u32) -> [u32; 3];
    /// The cell's centre in view space, and the radius local lights are clamped to there.
    pub fn cell_centre(&self, view: &ClusterView, config: &ClusterConfig, x: u32, y: u32, z: u32) -> (Vec3, f32);
}
/// L0 and L1 of incident radiance, rgb, in the probes' basis and order.
pub struct ShL1 { pub coeffs: [[f32; 3]; 4] }
impl ShL1 {
    pub fn from_l2(sh: &ShL2) -> Self;
    pub fn from_hemispheres(up: [f32; 3], down: [f32; 3]) -> Self;
    pub fn add_delta(&mut self, l: Vec3, irradiance: [f32; 3]);
    pub fn irradiance(&self, n: Vec3) -> [f32; 3];
}
/// The CPU twin of `lighting.volume` at one point, without shadows: the local lights given,
/// then the probes' or the sky's ambient.
pub fn volume_cell(lights: &[GpuLight], p: Vec3, min_dist_m: f32, ambient: &ShL1) -> ShL1;

// euc_lighting::LightingHandle
/// Decoded `forward.lighting_volume` of `view`'s last frame, when it was captured
/// (`request_capture(&[FORWARD_LIGHTING_VOLUME])`).
pub fn read_volume(&self, device: &Device, view: ViewId) -> Result<VolumeData, LightingError>;
pub const VOLUME_PASS: &str = "lighting.volume";
```

**Steps.**
1. The grid: `r.light.volume_detail` cells per froxel along each axis (1 to 4). Cell (x, y, z)
   covers pixels `[x, x + 1)·tile/d` and slice coordinates `[z, z + 1)/d`, so it lies in froxel
   `(⌊x/d⌋, ⌊y/d⌋, ⌊z/d⌋)` and walks that froxel's list. Its centre is at the centre of both,
   in view space, on the light grid's log (or linear) slices.
2. `lighting.volume` (compute, `Lighting`, one invocation a cell, after the cluster and shadow
   passes): at the cell's centre, the froxel's local lights by the resolve's attenuation (area
   lights as cosine-lobed points at their centre, as `fwd_local` does), each times its shadow
   map where it has one, projected as a delta from its direction into L1; distances clamped
   below at half the cell's width there, so a light inside a cell does not blow it up; the
   ambient light added as the L1 part of the probes' L2 where they cover the point, else of the
   sky's SH (ENV-14), else of the two hemispheres projected exactly; and the sun's visibility,
   the cascades' filtered lookup with no normal bias, times the sun occlusion map (clouds).
   Writes four texels a cell into a transient `Rgba16Float` 2D array (layers are slices, at
   least two), clamped to the half-float range. Directional lights stay out of the SH: readers
   evaluate them exactly, so the sun keeps a sharp cosine lobe.
3. The publish: per view, `forward.volume` (imported uniform) and `forward.lighting_volume`
   (the transient). A view with `r.light.volume` off publishes neither, and its readers fall
   back. A view whose readers read neither culls the pass and the texture.
4. The reader (`FORWARD_VOLUME_WGSL`): the cell coordinates of a point from its pixel and view
   distance as `fwd_froxel` finds its froxel, but continuous; each block read bilinearly within
   its block (the coordinate clamped half a texel inside) and linearly between two layers.
   `fwd_volume_irradiance`: each directional light by `max(n·l, 0)` (light 0 times the
   visibility) plus the SH's irradiance, clamped at zero. Without a published volume it is the
   directional lights unshadowed plus `fwd_ambient_irradiance`, so a reader works with no
   lighting feature.
5. Captures of array textures copy every layer; `read_volume` decodes them.
6. Settings and docs.

**Tests.**
- Renderer unit: `forward_volume_packs_and_nothing_without_one`,
  `forward_volume_layout_is_bindings_13_to_15`, `volume_twin_is_exact_for_the_sun_and_l1`
  (one directional light and an SH: the twin against the closed forms),
  `volume_wgsl_declares_the_twin_functions`.
- Lighting unit (`volume.rs`): `cells_lie_in_their_froxel` (every cell's corners against its
  froxel's box, every detail, perspective and orthographic); `l1_of_a_uniform_sky_is_exact`;
  `l1_of_two_hemispheres_is_their_projection` (against quadrature);
  `l1_irradiance_of_a_delta_is_the_clamped_linear_lobe`; `l2_to_l1_keeps_the_first_four`;
  `a_cell_with_no_light_is_its_ambient`; settings read and clamped.
- `tests/volume.rs` (lavapipe; numbers, no golden):
  `the_volume_matches_the_cpu_twin` (point, spot and area lights, probes over half the view and
  the sky elsewhere, no casters: every cell within 1% plus a small absolute floor of
  `volume_cell`, and the sun's visibility 1 everywhere);
  `the_sun_visibility_follows_the_cascades` (a roof over part of the view: cells under it see
  none of the sun, cells in the open all of it);
  `a_sealed_room_does_not_leak` (the gate: a closed box, the sun overhead with cascades, a zero
  probe grid inside: the irradiance of every cell inside within 2 m of the centre is at most 1%
  of the open air's for every normal);
  `local_shadows_darken_the_volume` (a lamp with a shadow map behind a wall);
  `the_reader_matches_its_twin` (a test-local compute pass reads `fwd_volume_irradiance` at
  points and normals through the contract; against the twin on the read-back volume, filtered
  on the CPU);
  `a_reader_without_a_volume_falls_back`; `the_volume_is_culled_unless_read` (the pass is in
  the compiled graph's culled list without a reader, and the rendered frame is identical bit
  for bit with the volume on and off); `volume_settings_resize_and_switch_it_off`.

**Settings.** `r.light.volume` (Toggle, default on, live): lighting publishes the volume.
`r.light.volume_detail` (Int 1 to 4, default 2; Low and Medium 1, High and Ultra 2, live): cells
per froxel along each axis.

**Done when.** `cargo test -p euc_renderer`; `cargo test -p euc_lighting` (and `--features
tools`); `cargo test -p euc_vfx -p euc_env_render -p euc_materials`; `cargo run -p xtask --
check-settings`; `cargo run -p xtask -- ci`.

**Review.** No feature names another: the renderer's contract has no `lighting` string, and the
volume is read by graph name. Nothing that draws today changes: no existing pipeline layout or
WGSL changes, and frames with the volume on and off are identical. The pass culls nothing and
assigns no light itself: it walks lighting's froxel lists. Every term of the pass has a CPU twin
(module rule 1). Physical units throughout (rule 2).

**Spec.** `reviews/vfx07-lit-particles-flipbooks.md`, Follow-up WPs; this module's spec
(Phase 2 path, Integration points).

**Built (review).** As above: `euc_renderer::forward_light` gains the volume part of the
contract (`FORWARD_VOLUME`, `FORWARD_LIGHTING_VOLUME`, `FORWARD_VOLUME_BLOCKS`, `ForwardVolume`,
`forward_volume_layout_entries`, `ForwardVolumeReads`, two fallbacks in `ForwardBindings`, and
the twin's `volume_coord`, `volume_sample`, `volume_irradiance`, `volume_isotropic` and their
`_unpublished` forms), `shaders::FORWARD_VOLUME_WGSL` the reader; `euc_lighting` gains
`volume.rs` (`VolumeGrid`, `ShL1`, `incident`, `volume_cell`, `ambient_l1`, `VolumeData`),
`VOLUME_WGSL` and the `lighting.volume` pass, `LightingHandle::read_volume` and `volume_grid`,
captures of array textures, and `r.light.volume` and `r.light.volume_detail` (both live). The
resolve's shadow lookups moved, unchanged, into `SHADOW_LOOKUP_WGSL`, which the resolve and the
volume both include. Provisional on: nothing (LGT-14 is done). Choices made here, for a person
to confirm:
- **Bindings 13..=15, not 10.** ENV-19 takes 10..=12 for the fog part of the contract, so the
  volume follows it: 13 a 32-byte uniform (the cell counts, the slice mapping and the cell size,
  so the reader needs nothing else of lighting's), 14 the texture, 15 the renderer's linear
  clamping sampler, the same one the fog part binds at 12 (`ForwardBindings::fog_sampler`). It is opt-in like the fog part: no existing pipeline's
  layout or WGSL changed, so **no material module's hash changes and no cooked PSO is cooked
  again.** Readers bind 2..=9 too, for the directional lights and the fallback.
- **What a cell holds.** L1 of the incident radiance per colour (12 numbers) plus the sun's
  visibility, as four `Rgba16Float` texels in four blocks along x of a 2D array (one layer a
  slice of cells): block 0 is (L0 rgb, visibility), so an isotropic reader (smoke) reads one
  block. Coefficient-major blocks are filtered by the hardware within a block (the coordinate
  held half a texel inside it) and blended between two layers by hand. 32 bytes a cell: 64 KB
  at 96 × 64 and detail 2, about 7.5 MB at 1440p and detail 2.
- **Directional lights stay out of the SH.** The reader evaluates up to four of them exactly by
  `max(n·l, 0)`, with light 0 times the cell's visibility (cascades with no normal bias, times
  the sun occlusion map, so clouds shadow particles too). L1 of a delta would make the sun's
  lobe `E(1/4 + n·l/2)`: a quarter too dark facing it and lit from behind.
- **Local lights are shadowed in the volume**, by their shadow maps where they have one, which
  `fwd_direct` does not do; area lights are cosine-lobed points at their centre, as `fwd_local`
  takes them. A light's distance is clamped below at half the cell's width there, so a lamp
  inside a cell does not blow it up, and every coefficient is clamped below the half float's
  largest value. Local lights take the L1 lobe of a delta, so a surface facing a lamp sees 3/4
  of it and one facing away up to a quarter; the mean (`fwd_volume_isotropic`) is exact.
- **Ambient is the L1 part of what the resolve reads**: the probes where they cover the cell,
  else the sky's SH (ENV-14), else the two hemispheres, whose L1 projection gives exactly the
  contract's hemisphere irradiance on every normal. So translucent particles read the sky's SH
  through the volume, which ENV-14's Still open asked for, without changing the contract's
  `ForwardLight`.
- **On lighting's light grid, subdivided.** `r.light.volume_detail` cells per froxel along each
  axis (1 on Low and Medium, 2 on High and Ultra), lowered so the slices of cells fit 256 layers.
  Each cell lies inside one froxel (`cells_lie_in_their_froxel`) and walks its list; a cell in a
  part-covered last tile is centred on its on-screen part, as the froxel's box is clamped.
- **Paid for only when read.** The texture is a graph transient and the pass writes only it, so
  the graph culls both in a view where no pass declares `ForwardVolumeReads`; the frame is then
  identical with the volume on and off (`the_volume_is_culled_unless_read`). `r.light.volume`
  off publishes neither name and readers fall back.
- **The pass reads every uniform before branching and never returns early** (one dispatch row a
  slice of cells; only the store is skipped past the last cell), after GEOM-27's lavapipe fault.

Tests: in `euc_renderer`, `forward_volume_packs_and_nothing_without_one`,
`forward_volume_layout_is_bindings_13_to_15`, `volume_wgsl_declares_the_twin_functions`,
`volume_twin_is_exact_for_the_sun_and_l1`, `volume_sample_filters_within_blocks_and_between_layers`;
in `volume.rs`, `cells_lie_in_their_froxel`, `the_forward_grid_maps_a_cell_centre_back_to_its_cell`,
`l1_of_a_uniform_sky_is_exact`, `l1_of_two_hemispheres_is_their_projection`,
`l1_irradiance_of_a_delta_is_the_clamped_linear_lobe`, `l2_to_l1_keeps_the_first_four`,
`a_cell_with_no_light_is_its_ambient`,
`a_point_light_projects_its_inverse_square_and_clamps_inside_the_cell`,
`texels_clamp_to_the_half_float_range`; `volume_settings_are_read_and_clamped`; and in
`tests/volume.rs` (lavapipe) `the_volume_matches_the_cpu_twin` (a point, a spot, a two-sided
rectangle and a disc, probes over part of the view then the sky's SH: all 512 cells within 1%
of `volume_cell` over the GPU's own froxel lists; worst 9.5e-4 of a cell),
`the_sun_visibility_follows_the_cascades` (39 cells under a roof below 0.05, 823 in the open
above 0.95), `a_sealed_room_does_not_leak` (192 cells within 2 m of a closed room's centre under
a 100,000-lux sun: at most 1% of the open air's irradiance on six normals; it measured 0),
`local_shadows_darken_the_volume` (57 cells behind a wall below a tenth of their unshadowed L0,
29 on the lamp's side within 5%), `the_reader_matches_its_twin` (a test-local compute pass reads
`fwd_volume_irradiance`, `fwd_volume_isotropic` and `fwd_volume_coord` at 60 points through
`ForwardVolumeReads`: within 1% of the twin on the read-back volume),
`a_reader_without_a_volume_falls_back`, `the_volume_is_culled_unless_read` and
`volume_settings_resize_and_switch_it_off`. On lavapipe at 96 × 64 and detail 3 the pass took
about 0.2 ms; not a budget.

Still open:
- VFX-27: lit particles read the volume (VFX build spec; review).
- The fog's light pass could read the volume for its local lights and ambient ("The fog's grid
  and this one"); the environment owner's call, unfiled.
- Translucent surfaces keep `fwd_direct` and the contract's hemispheres: moving `ForwardLight`'s
  sky to SH (ENV-14's Still open) is still the renderer owner's.
- The sun's visibility is one filtered lookup at the cell's centre, so a shadow edge is as
  coarse as a cell and moves with the camera; jittered samples with a temporal blend (as ENV-17
  does for the fog) would smooth it.
- The light grid's last slice is open-ended, so the volume's last slices of cells are far apart;
  distant weather reads them.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch27-ruling-B.md P-LGT-16a. The binding numbers 13..=15 beside ENV-19's 10..=12, and the renderer hook in
  `forward_light.rs` and `shaders.rs`, with the renderer owner.
- Person check (delegated, Decision Maker, 2026-11-28): the default accepted and the cost carried to VER-20, reviews/done-sweep/batch27-ruling-B.md P-LGT-16b. The default (`r.light.volume` on; detail 2 on High) and the pass's cost on the reference GPU at
  1440p (about 235,000 cells at detail 2); lavapipe timings are not budgets.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-B.md P-LGT-16c. A run on real GPU hardware; the tests ran on lavapipe only. No golden was added.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #647 retro-reviewed and clear (`reviews/done-sweep/retro-LGT-16.md`); the bindings approved and the default accepted (P-LGT-16a, P-LGT-16b); carries: the pass's cost and a real GPU run to VER-20; record `reviews/done-sweep/LGT-16.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### LGT-17 Reflection captures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-07, ENV-14, ENV-26, LGT-23 | done |

**Scope (outline, kept).** Parallax-corrected cube-map captures, prefiltered into a GGX mip chain
by roughness, placed as box volumes with blend margins. The resolve's specular ambient and SSR's
miss fallback read the capture that covers the point, else the L2 SH probes, else the sky.
LGT-04's design proposed this WP (then named LGT-14) and it was never filed. Off the P3b → P4
gate. Filed by the LGT-04 done ruling (`reviews/done-sweep/conformance-ruling-3.md` C10).

**Goal.** A level places reflection captures, cooks them once, deterministically, through the
derived-data cache, and every surface that reads reflected light (the deferred resolve, SSR where
its ray leaves the screen, and translucent surfaces through the forward contract) sees a sharp,
parallax-corrected reflection of the room it is in, blended across capture boundaries, falling
back to the probes and the sky outside every capture. A low-end machine pays a lookup and the
memory of the captures it keeps resident; a large world keeps a bounded pool of them resident
around each view.

**Decision: captures are baked offline, through `euc_lighting_bake`.** The outline proposed
baking through `bake_probes`' cube renders; this WP bakes with the CPU path tracer instead:
- **Deterministic and cached.** The CPU tracer's bytes are the same on every machine and worker
  count, so a capture is a cook step (`euc.lighting.capture_bake`) baked once and read from the
  derived-data cache, local or shared, like probe volumes and lightmaps. GPU renders depend on
  the GPU and driver, so `bake_probes` is an editor preview, not a cook step.
- **Low-end first.** The prefiltered mip chain is in the cooked bytes: the run time uploads and
  samples, with no cube render, prefilter pass or compute at load or per frame. A low tier keeps
  fewer captures resident and reads them at the same cost.
- **Large worlds.** A capture is a small asset placed with a cell's content; the run time keeps
  a fixed pool of resident slots and picks each view's captures by distance, so memory does not
  grow with the world.
- **Rendered at run time later, same format.** Captures that follow the time of day or a changed
  scene need the GPU (render the six faces with the renderer, prefilter on the GPU). That is
  filed as LGT-24 and writes the same `ReflectionCapture` into the same slots, so nothing here
  is thrown away. Until then a capture holds the light of its bake; the probes, the sky and SSR
  stay live.

**Read first.** Module spec: "Reflections", "Baked fallback", "Phase 2 path", the
implementation status paragraphs of LGT-04 (SSR and its fallback), LGT-07, LGT-14 and LGT-23, and
ENV-14's `SkyCubemap` (the mip-per-roughness convention this WP reuses). This build spec: LGT-04,
LGT-07, LGT-14, LGT-20, LGT-21 and LGT-23. Code: `euc_lighting/src/shaders.rs`
(`SPECULAR_AMBIENT_WGSL`, `SSR_WGSL`, `RESOLVE_WGSL`), `feature.rs` (`build_view`, the resolve's
and SSR's layouts), `reflections.rs`, `probes.rs`; `euc_lighting_bake/src/lib.rs` (`ProbeBakeStep`,
the pattern) and `trace.rs` (`Tracer::radiance`); `euc_renderer/src/forward_light.rs`
(`forward_light_layout_entries`, `ForwardLightReads`, `ForwardBindings`) and `shaders.rs`
(`FORWARD_LIGHT_WGSL`, `TRANSLUCENT_WGSL`).

**Change.**
- `euc_renderer`: `src/captures.rs` (new): the per-view capture block's layout and packing
  (`CaptureBlock`, `GpuCapture`), shared by lighting's passes and the forward contract;
  `shaders.rs`: `CAPTURE_WGSL` (the block, a capture's weight at a point and its parallax-corrected
  lookup direction), included by `FORWARD_LIGHT_WGSL`, which gains `fwd_specular_radiance`;
  `TRANSLUCENT_WGSL` reads it; `forward_light.rs`: group 2 bindings 17..=19 in
  `forward_light_layout_entries`, `ForwardLightReads` and `ForwardBindings` (fallbacks: a block
  with no captures and a black one-cube array), names `forward.captures` and
  `forward.capture_cubes`; the CPU twin `forward_light::twin` follows.
- `euc_lighting`: `src/captures.rs` (new): `ReflectionCapture`, `CaptureBox`, the `MRCP` format,
  the CPU GGX prefilter, the CPU twin of the GPU lookup and blend, and the residency pool;
  `LightingHandle` capture methods; `feature.rs`: the slot array, per-view selection, upload and
  block, published to the forward contract and bound to the resolve (group 3 bindings 8, 9) and
  to SSGI/SSR's data group (bindings 5, 6); `shaders.rs`: `ambient_specular` reads captures
  before the probes; `settings.rs`: three keys.
- `euc_lighting_bake`: `src/capture.rs` (new): `CaptureBakeSettings`, `bake_reflection_capture`,
  `CaptureBakeStep` (`euc.lighting.capture_bake`) and `CaptureBaker`.
- `lighting-gi.settings.ron`: `r.gi.reflection_captures`, `r.gi.capture_slots`,
  `r.gi.captures_per_view`, live.

**API.**

```rust
// euc_lighting::captures
pub struct CaptureBox { pub centre: WorldPos, pub half_extents: Vec3, pub rotation: Quat }
pub struct CaptureDesc { pub position: WorldPos, pub bounds: CaptureBox, pub blend_m: f32,
                         pub face_size: u32 }
pub struct ReflectionCapture { pub desc: CaptureDesc, pub mips: u32,
                               pub levels: Vec<Vec<[f32; 3]>> }
impl ReflectionCapture {
    pub fn from_faces(desc: CaptureDesc, faces: [Vec<[f32; 3]>; 6]) -> Result<Self, LightingError>;
    pub fn to_bytes(&self) -> Vec<u8>;                 // `MRCP` v1, halves
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LightingError>;
    pub fn sample(&self, dir: Vec3, lod: f32) -> [f32; 3];   // the GPU's read, on the CPU
    pub fn weight(&self, p: WorldPos) -> f32;
    pub fn lookup_dir(&self, p: WorldPos, d: Vec3) -> Vec3;  // parallax correction
}
pub fn prefilter_ggx(face_size: u32, mips: u32, base: &[Vec<[f32; 3]>; 6]) -> Vec<Vec<[f32; 3]>>;
pub fn capture_specular(captures: &[&ReflectionCapture], p: WorldPos, d: Vec3, roughness: f32,
                        fallback: [f32; 3]) -> [f32; 3];
pub struct CaptureId(pub u64);
impl LightingHandle {
    pub fn set_reflection_capture(&self, id: CaptureId, capture: Option<Arc<ReflectionCapture>>)
        -> Result<(), LightingError>;
    pub fn reflection_captures(&self) -> Vec<CaptureId>;
    pub fn resident_captures(&self, view: ViewId) -> Vec<CaptureId>;
}
// euc_renderer
pub const MAX_VIEW_CAPTURES: usize = 16;
pub struct GpuCapture { /* origin, box centre, axes and half extents, blend, slot, last mip */ }
pub struct CaptureBlock { pub captures: Vec<GpuCapture> }   // to_bytes: 16 + 16 × 96 bytes
pub const FORWARD_CAPTURES: &str = "forward.captures";
pub const FORWARD_CAPTURE_CUBES: &str = "forward.capture_cubes";
// euc_lighting_bake
pub struct CaptureBakeSettings { pub desc: CaptureDesc, pub samples_per_texel: u32,
                                 pub max_bounces: u32, pub seed: u32 }
pub fn bake_reflection_capture(scene: &BakeScene, settings: &CaptureBakeSettings)
    -> Result<ReflectionCapture, BakeError>;
pub struct CaptureBakeStep;   // "euc.lighting.capture_bake", inputs `scene` and `capture`
pub struct CaptureBaker<'a> { pub runner: &'a StepRunner }
```

**Steps.**
1. Format and prefilter. Mip 0 is the radiance at `face_size`; mip `m` is GGX-prefiltered for
   roughness `m / (mips − 1)` (n = v = r, ENV-14's convention), down to 4 texels a face. The
   prefilter sums source texels weighted by `D(h) (n·l) dω` from the box-downsampled radiance
   one level finer than the output (mip 1 from its own size), using only `+ − × ÷ √`, so its
   bytes are the same everywhere. Texels are stored as halves.
2. Bake: each texel of each face traces `samples_per_texel` jittered paths with
   `Tracer::radiance` (Lambertian surfaces, the sky, emitters, every bounce; the direct sun and
   point lights are not seen, as in a probe), seeded by the texel; texels in parallel through
   `CookCtx::par_map`, joined in order.
3. Run time: `set_reflection_capture` adds, replaces or removes a capture (every capture in a
   handle has the same face size and mip count; another is `LightingError::BadCapture`). Each
   frame, each view picks up to `r.gi.captures_per_view` captures, nearest box first (0 inside),
   and orders them smallest box first; a fixed `r.gi.capture_slots`-layer cube array holds the
   union, filled on first use and evicted least recently used. The view's `CaptureBlock` lists
   its resident captures.
4. Shading: a capture's weight at `p` is 0 outside its box, rising by smoothstep to 1 at
   `blend_m` inside it; in the block's order, each capture adds its share of what remains;
   what still remains is the probes or the sky. A capture is read at mip
   `roughness × (mips − 1)` in the direction from its position to where the reflected ray
   leaves its box. The resolve reads it through `ambient_specular` (so SSR's misses and rough
   surfaces get it); the forward contract's `fwd_specular_radiance` does the same for
   translucent surfaces, with the probes' SH as the fallback.

**Tests.**
- `euc_lighting` unit: `capture_round_trips_through_bytes`;
  `capture_prefilter_matches_the_ggx_integral` (the prefilter against an f64 Monte Carlo GGX
  integral of an analytic environment, at three roughnesses);
  `parallax_lookup_hits_the_box_wall`; `capture_blend_hands_the_remainder_to_the_fallback`.
- `euc_lighting` GPU (`tests/captures.rs`): `captures_match_the_cpu_twin` (resolve output on a
  smooth floor against `capture_specular`); `ssr_falls_back_to_the_capture_offscreen` (LGT-04
  test 3's scene with a capture: `R_off` matches the capture's prefiltered radiance, and its FLIP
  against the path-traced reference is below the probe run's by a stated measure — the golden);
  `translucent_surfaces_read_captures` (a translucent glossy pane against the forward twin);
  `captures_off_change_nothing` (no capture, or the setting off: the image is the same bit for
  bit); `residency_is_bounded_by_the_slots`.
- `euc_lighting_bake`: `capture_bake_is_deterministic` (twice, and through the cook step with a
  different worker count: same bytes); `capture_bake_matches_the_tracer` (a capture of a
  uniform sky and an emissive wall against the analytic radiance).

**Settings.** Live: `r.gi.reflection_captures` (toggle, on), `r.gi.capture_slots` (resident
cubes: Low 8, Medium 16, High 32, Ultra 64), `r.gi.captures_per_view` (Low 4, Medium 8, High 16,
Ultra 16; at most 16).

**Done when.** `cargo test -p euc_lighting -p euc_lighting_bake -p euc_renderer -p euc_materials
-p euc_vfx -p euc_env_render` and `cargo run -p xtask -- ci` pass.

**Review.** Every forward pipeline's group 2 layout gains bindings 17..=19 (PSO change, listed
in the PR); materials' translucent modules change text, so their hashes change. The bake is
deterministic and cached; the run time does no per-capture GPU work beyond the upload when a
capture becomes resident. Nothing changes, bit for bit, in a scene without captures.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("What to build" 12,
"Reflections", "Baked fallback").

**Built (review).** As above, with these results and choices:
- **Baked offline, through `euc_lighting_bake`** (the decision above). `CaptureBakeStep`
  (`euc.lighting.capture_bake`, version 1) traces each texel at the face size with
  `Tracer::radiance` and prefilters with `euc_lighting::captures::Prefilter`; both spread over
  `CookCtx::par_map` and the bytes are the in-thread bake's on one or four workers and under
  the double-cook (`capture_bake_is_deterministic`). The capture holds what a probe holds: the
  direct sun and point lights are not seen; Lambertian surfaces only, as the bake scene has.
- **The prefilter** sums the source texels by `D(h) (n·l) dω`, with `dω` the first-order texel
  solid angle (arithmetic and a square root, so no `atan` whose rounding differs between
  machines), from the box pyramid one level finer than the output (mip 1 from its own size).
  Against an f64 Monte Carlo of the same integral on an analytic environment it is within 6%
  at every rough mip (`capture_prefilter_matches_the_ggx_integral`). Mip 0 is the radiance, so
  a mirror and SSR's misses read it unfiltered.
- **Format `MRCP` v1**: the description, then every mip as RGB halves; the run time uploads
  `Rgba16Float`. A 128² capture is 6 mips and 0.8 MB in memory (1.05 MB with alpha on the GPU).
  No compression yet (LGT-25).
- **Run time.** `LightingHandle::set_reflection_capture` keyed by `CaptureId`, so a streamed
  cell adds and removes its own; every capture in a handle has one face size. Per view the
  nearest `r.gi.captures_per_view` boxes are picked (distance 0 inside) and blended smallest
  box first; `r.gi.capture_slots` cubes hold them in one cube array, filled on first use and
  evicted least recently used, never one another view asked for this frame. Only a capture
  becoming resident costs an upload. Probe bakes (`bake_probes`) see no captures.
- **Blend.** Weight 0 outside a box, smoothstep to 1 at `blend_m` inside; each capture adds its
  share of what the ones before it left; the remainder goes to the probes or the sky as before.
  Read at mip `roughness × (mips − 1)` in the direction from the capture's position to where the
  reflected ray leaves the box (oriented boxes). No roughness correction for the distance to the
  box wall.
- **Where it is read.** `ambient_specular` (the resolve's indirect specular, SSR's miss and
  over-rough fallback, so `r.gi.reflections = probes` and `ssr` both get it) behind a new flag
  (65536), and the forward contract's `fwd_specular_radiance`, which `translucent_shade` now
  calls with the surface's roughness. With no capture placed, captures off, or no capture over a
  point, the image is the same bit for bit (`captures_off_change_nothing`).
- **PSO and material hash changes (listed loudly).** Every forward pipeline's group 2 layout
  gains bindings 17 (uniform `CaptureBlock`, 1,552 bytes), 18 (filterable float cube array) and
  19 (filtering sampler): translucency's default pipelines, materials' translucent and particle
  modules, VFX's lit particles, the environment's fog light pass (compute) and anything else
  built on `forward_light_layout_entries`. `FORWARD_LIGHT_WGSL` and `TRANSLUCENT_WGSL` change
  text, so every material whose module includes them (translucent and lit particle domains)
  gets a new shader hash. Lighting's own layouts: the resolve's group 2 gains bindings 8 and 9,
  SSGI's and SSR's shared group 2 bindings 5 and 6. `ForwardLightReads::bind_entries` returns
  12 entries (was 9).
- **Tests.** Unit: the twin's weight, lookup and packing (`euc_renderer::captures`), round trip
  through bytes, face coordinates, the prefilter against the integral, parallax, the blend's
  remainder, view selection and residency (`euc_lighting::captures`). GPU on lavapipe
  (`euc_lighting/tests/captures.rs`): `captures_match_the_cpu_twin` (14,080 floor pixels at
  roughness 0.35, 1,920 in the blend margin; mean error 0.12%, worst 3.8% at cube-face edges,
  where the GPU filters across faces and the twin clamps), `ssr_falls_back_to_the_capture_offscreen`
  (LGT-04 test 3's scene: SSR misses on 3,556 pixels whose mirror ray reaches the off-screen
  panel, which now show 0.86 of the capture's radiance, the floor's split-sum reflectance; the
  golden against the path-traced reference: full FLIP 0.0715, bound 0.093 by POST-03's rule,
  0.0887 without the capture; ROI 0.1052 against 0.9775 without; noise floor 0.0070),
  `translucent_surfaces_read_captures` (a glossy pane translucent at full opacity matches the
  opaque resolve on 2,542 of 2,542 pixels), `captures_off_change_nothing`,
  `residency_is_bounded_by_the_slots`. Bake (`euc_lighting_bake/tests/captures.rs`):
  determinism and the cache, the bake against the scene's radiance (open sky and the panel
  exactly, as stored), bad settings refused.

Provisional on: LGT-07 (review). Also builds on LGT-04 (done), LGT-14 (done), ENV-14 (review,
the sky cubemap convention) and ENV-26 and LGT-23 (review, the forward contract's bindings 16
and the probe sun flag, which this leaves as they are).

Still open:
- Captures hold the light of their bake: a time of day or a changed scene needs captures
  rendered at run time (LGT-24), or relit.
- A pixel reads at most `r.gi.captures_per_view` captures, the nearest to the camera: a far
  room's capture past that limit falls back to the probes. Per-froxel capture lists (LGT-26,
  filed by LGT-25) remove the limit.
- The bake sees Lambertian surfaces: a glossy floor in a capture shows its diffuse light only.
- Rough lobes read at a box wall far from the capture are not widened for the distance
  (LGT-28).
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P19. The PSO and material hash changes above, and binding numbers 17..=19 in the
  forward contract (and 8, 9 and 5, 6 in lighting's own groups), with the renderer owner.
- Person check (delegated, Decision Maker, 2026-11-28): approved as lavapipe measurements, the real GPU run carried to VER-20, reviews/done-sweep/batch28-ruling.md P20. The golden's bound (0.093) and the twin's tolerances, measured on lavapipe only;
  a run on real GPU hardware. Cube arrays are needed (every desktop backend; not WebGL2).
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch28-ruling.md P21. The slot and per-view defaults per tier (8/16/32/64 slots, 4/8/16/16 a view)
  and the memory they cost (about 1 MB a 128² slot).
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-LGT-17.md`); its Provisional links added to Depends on (Q1); P19 to P21 approved or met; carry: the golden on real GPU hardware to VER-20; record `reviews/done-sweep/LGT-17.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### LGT-24 Reflection captures rendered at run time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-17, LGT-25, LGT-26, LGT-28 | done |

**Scope (outline, as filed).** Captures that follow the time of day and changed scenes: render a
placed capture's six faces through the renderer with the lighting feature (as `bake_probes`
renders its cubes), prefilter on the GPU into the GGX mip chain, and write the result into the
capture's slot in place of its baked mips, a few faces a frame under a budget setting, highest
priority nearest the camera. Also: relighting a baked capture by the ratio of the probes'
irradiance now to their irradiance at the bake, as the cheap path for low tiers. The run-time
capture writes the same slots and blend as LGT-17, so nothing else changes. Filed by LGT-17.

**Split.** The outline holds three things: run-time rendering and the GPU prefilter (this WP);
relighting baked captures for low tiers (LGT-31); and keeping run-time captures compressed, which
needs a GPU BC6H encoder (LGT-32). This WP builds the first; the other two are filed below.

**Goal.** A capture can be placed as a *run-time capture*: no baked texels, only its
`CaptureDesc`. The lighting feature renders its six faces at run time as capture views of the
scene, a few faces a frame under `r.gi.capture_faces_per_frame`, prefilters them on the GPU into
LGT-17's GGX mip chain, and writes them into a slot of LGT-17's pool, which the resolve, SSR's
fallback and the forward contract already read. It is rendered again when its slot was lost, when
asked, when the sun or the sky has changed past `r.gi.capture_relight_deg`, or all the time
(`CaptureRefresh::Always`), highest priority to those covering most of the main views.

**Read first.** Module spec: "Reflections", "Baked fallback", invariant 1. LGT-17's work
package and Built paragraph (format, pool, blend, goldens), LGT-25's (BC6H slots), LGT-26's
(per-froxel lists), LGT-28's (roughness correction). Code: `euc_lighting/src/captures.rs`
(`Prefilter`, `CaptureResidency`, `select_view_captures`), `src/feature.rs` (`view_captures`,
`build_view`, `begin_bake`), `src/probes.rs` (`bake_probes`, `cube_face_rotation`),
`euc_renderer/src/renderer.rs` (`render`), `src/feature.rs` (`RenderFeature`),
`tests/captures.rs`. ENV's sun and sky reach lighting as its first directional light and its
sky (`set_sky`, the ECS sky).

**Change.**
- `euc_renderer`: `RenderFeature::extra_views`, a default no-op hook: before a frame's prepare
  a feature may add views, which render before the caller's views in the same frame. The
  renderer's own behaviour is unchanged when no feature adds one.
- `euc_lighting::captures`: `PlacedCapture` holds a description and, for a baked capture, its
  texels; `CaptureRefresh` and `RuntimeCaptures`, the CPU scheduler (which capture and which
  faces each frame, under the budget, and when a capture must be rendered again), with
  `CaptureLight`, the sun and sky a capture was rendered under.
- `euc_lighting::feature`: `LightingHandle::set_runtime_capture`, `refresh_reflection_capture`
  and `read_reflection_capture` (a resident capture read back as a capture of halves, so a tool
  can save a run-time capture as a baked one). The feature adds the scheduled faces as capture
  views (`RUNTIME_CAPTURE_VIEW`..+6); in those views GI runs from the probes, AO, SSR and contact
  shadows are off and no capture is read (as the bake renders); after the view's lit HDR a pass
  writes the face into a staging cube, and after the sixth face the staging cube's box pyramid
  and the GGX prefilter go into the capture's slot. A run-time capture is listed to views only
  once all six faces are in its slot.
- WGSL (`src/shaders.rs`): `CAPTURE_UPDATE_WGSL`: `capture_face`, `capture_downsample`,
  `capture_prefilter`. Three new compute pipelines. No change to an existing shader, binding,
  block or material: no existing PSO or material hash changes.
- Settings: `r.gi.runtime_captures`, `r.gi.capture_faces_per_frame`,
  `r.gi.capture_relight_deg`.

**Decisions** (why, for review):
- **Format: halves.** A BC6H slot cannot be written on the GPU without a GPU BC6H encoder. A
  run-time capture is written as `Rgba16Float`; while any run-time capture is placed the pool is
  `Rgba16Float` (with storage use), and baked BC6H captures are decoded when uploaded, as on a
  GPU without BC (LGT-25's path, already tested). The resolve, SSR, forward contract and twin are
  unchanged. Cost: the pool's memory is 8× while run-time captures are placed; LGT-32 (a GPU
  BC6H encode into the slot) removes it.
- **When.** Faces render as views of the frame they are scheduled in; a capture's six faces go
  into a staging cube and reach its slot only together, so a reader never sees a half-updated
  capture. At most one capture is in flight; `r.gi.capture_faces_per_frame` (0 to 6) bounds the
  faces a frame. A capture is rendered again: when placed or replaced, when its slot was taken by
  another capture, on `refresh_reflection_capture`, when the first directional light's direction
  moved more than `r.gi.capture_relight_deg`, or its or the sky's colour changed by more than
  1/32, since its last render, and always for `CaptureRefresh::Always`. Priority: an unrendered
  or stale capture before a fresh `Always` one; then coverage of the frame's main and editor
  views, as `select_view_captures` measures it; then the oldest render.
- **Cost.** A face is a capture view of `face_size`² pixels with lighting's cascades and the
  renderer's per-view work; the prefilter is a few dispatches. Defaults 1/1/2/3 faces a frame
  (low to ultra): a 128² capture refreshes in 6/6/3/2 frames. The bench rows for it are LGT-31's.
- **Prefilter on the GPU.** Mip 0 is the radiance; mip `m` is GGX of roughness
  `m / (mips − 1)` with n = v = r as LGT-17's `Prefilter`, but by filtered importance sampling
  (256 Hammersley GGX samples, each read from the staging cube's box pyramid at the mip its
  solid angle covers) rather than the full convolution the offline bake affords. Held to the
  CPU `Prefilter` of the same mip 0.

**API.**

```rust
// euc_renderer
pub trait RenderFeature {
    /// Views this feature adds to the frame, rendered before `views` (the caller's).
    fn extra_views(&mut self, _views: &[View], _frame: u64, _out: &mut Vec<View>) {}
}
// euc_lighting::captures
pub enum CaptureRefresh { OnChange, Always }
pub struct CaptureLight { pub sun_direction: Option<Vec3>, pub sun: [f32; 3], pub sky: [f32; 3] }
pub struct RuntimeCaptures { .. }   // the scheduler
// euc_lighting
pub const RUNTIME_CAPTURE_VIEW: ViewId;
impl LightingHandle {
    pub fn set_runtime_capture(&self, id: CaptureId, capture: Option<(CaptureDesc, CaptureRefresh)>)
        -> Result<(), LightingError>;
    pub fn refresh_reflection_capture(&self, id: CaptureId);
    pub fn read_reflection_capture(&self, device: &Device, id: CaptureId)
        -> Result<ReflectionCapture, LightingError>;
}
```

**Tests.**
- `euc_renderer` unit: `extra_views_render_before_the_callers`.
- `euc_lighting` unit (`captures.rs`): the scheduler: the budget, one capture in flight, six
  faces then ready, priority by coverage, a lost slot, the relight step, `Always`, removal mid-
  flight.
- `euc_lighting` GPU (`tests/runtime_captures.rs`): `runtime_capture_meets_lgt17s_golden`
  (LGT-17's off-screen scene and path-traced reference with the capture rendered at run time:
  FLIP within LGT-17's bound 0.093 and the ROI under half of the image without a capture);
  `gpu_prefilter_matches_the_cpu_prefilter` (the slot read back; each mip against `Prefilter`
  of its mip 0); `faces_follow_the_budget` (one face a frame: nothing listed for six frames, then
  listed, and a refresh keeps it listed); `runtime_captures_off_change_nothing`.
- Settings parse and clamp.

**Settings.** Live: `r.gi.runtime_captures` (toggle, on), `r.gi.capture_faces_per_frame` (0 to 6;
1/1/2/3), `r.gi.capture_relight_deg` (0.1 to 45; 2).

**Done when.** `cargo test -p euc_renderer -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** The renderer hook (a new trait method with a default) and the three new pipelines;
the memory note on the pool's format; the golden measured on lavapipe only.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Reflections", "Baked
fallback").

**Built (review).** As above, with these results and choices:
- **Where the faces come from.** A feature could not add views to a frame, and the client,
  studio and tests each pass their own; rather than ask every host to add capture views, the
  renderer gained `RenderFeature::extra_views` (a default no-op; views added render before the
  caller's, and features see them in `PrepareContext::views`). Lighting adds its faces as
  `ViewKind::Capture` views, ids `RUNTIME_CAPTURE_VIEW` + face, so post neither scales nor
  jitters them and every feature draws into them as into the probe bake's views.
- **Format: halves, decided by the pool.** While a run-time capture is placed and read the
  pool is `Rgba16Float` with storage use, and baked BC6H captures go up decoded, as on a GPU
  without BC (LGT-25's path). Readers, bindings and the twin are unchanged. The cost is LGT-25's
  memory saving while run-time captures are placed; LGT-32 (a GPU BC6H encode into the slot)
  takes it back.
- **No half-updated slot.** Faces render over several frames into one staging cube; only after
  the sixth does the capture's slot change, all mips in one pass, and a capture is read from the
  frame after its slot first held it, whatever order the frame's passes run in. A refresh keeps
  the old capture readable until the new one is in. One capture is in flight at a time, so one
  staging cube; the budget is at most six faces a frame.
- **When, and which.** Stale first (placed, slot lost, asked, the sun turned past
  `r.gi.capture_relight_deg` or its or the sky's colour moved by 1/32), then `Always` captures
  by their last render; among those, the largest coverage of the frame's main and editor views
  (`capture_coverage`, among the captures those views would keep, frustum aside so turning the
  camera does not re-render). Only captures a view would read are rendered, so a large world's
  far captures cost nothing. The light is the first directional light (ENV's sun) and the sky
  the handle holds, as of the last frame.
- **Prefilter.** Filtered importance sampling, the run-time standard: 256 GGX samples a texel
  (64 measured 12% L1 at the roughest mip; 256, 3.7%), each read at the staging pyramid's mip
  whose texel covers its solid angle, no bias (a +1 bias doubled mip 1's error). Mip 0 is copied.
- **Results** (lavapipe). `runtime_capture_meets_lgt17s_golden`: LGT-17's off-screen scene and
  reference with the capture rendered at run time: full FLIP 0.0716 (baked 0.0715, none
  0.0887), ROI 0.1064 (baked 0.1052, none 0.9775), the floor's reflection of B 0.9994 of the
  baked capture's; LGT-17's bound 0.093 kept. `gpu_prefilter_matches_the_cpu_prefilter`: mip 0
  agrees with the bake's rays on 24,576 of 24,576 texels (the cube convention); mips 1 to 4
  within L1 0.0141, 0.0134, 0.0179, 0.0373 of `Prefilter` of the same mip 0, means within 3.5%
  (bounds 0.049 and 4.5%). `faces_follow_the_budget`, `runtime_capture_follows_the_sun` (a 1°
  turn renders nothing; 60° to 20° renders again, the floor 0.400 as bright, sin 20°/sin 60°
  = 0.395), `runtime_captures_off_change_nothing` (bit for bit). Unit: the scheduler (budget,
  one in flight, priority, refresh, replacement, lost slot, the light step), the settings, and
  `extra_views_render_before_the_callers` in the renderer.
- **PSO and material hashes.** Three new compute pipelines (`lighting.capture_face`,
  `lighting.capture_downsample`, `lighting.capture_prefilter`), made only when a run-time
  capture first renders. No existing shader, binding, block or material changes, so no existing
  PSO or material hash changes. The pool texture gains `COPY_SRC` when it holds halves and
  `STORAGE` while run-time captures are placed (texture usage, not a PSO key).
- **Settings.** Live: `r.gi.runtime_captures` (on), `r.gi.capture_faces_per_frame` (1/1/2/3),
  `r.gi.capture_relight_deg` (2).

Provisional on: LGT-17, LGT-25, LGT-26 and LGT-28 (review), whose pool, format, readers and
goldens this builds on; REND's graph and views (the new hook).

Still open:
- LGT-31 (relit baked captures for low tiers, and the bench rows for faces and the prefilter
  on a real GPU) and LGT-32 (run-time captures kept as BC6H) are filed above.
- A face sees the scene as the bake does: probes for GI, so glossy surfaces in a capture show
  their diffuse light and the probes' specular, not other captures.
- A face renders the sun's cascades of its own: the cost of a face is a full view of the
  renderer and lighting at `face_size`²; it is not measured on a real GPU yet.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P29. The renderer hook `RenderFeature::extra_views` (renderer API, with the
  renderer owner).
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch28-ruling.md P29. The defaults (1/1/2/3 faces a frame, 2°, 1/32) and the pool's 8× memory while
  run-time captures are placed.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch28-ruling.md P29. The goldens and bounds were measured on lavapipe only; a run on real GPU
  hardware.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-LGT-24.md`); P29 approved and met; carry: the goldens on real GPU hardware to VER-20 (the face cost is LGT-31's); record `reviews/done-sweep/LGT-24.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### LGT-31 Relit baked reflection captures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-24 | done |

**Scope (outline, as filed).** The cheap path for low tiers, split from LGT-24: a baked capture
records the probes' irradiance at its position when baked; at run time each capture's mips are
scaled by the ratio of the probes' irradiance there now (after a time-of-day change relit them) to
then, per colour channel, in the resolve's capture read (a scale in `GpuCapture`) rather than in the
texels, so BC6H slots stay compressed. Also the bench rows for LGT-24's run-time faces and
prefilter on a real GPU. Filed by LGT-24.

**Goal.** A game whose low tiers cannot afford to render captures at run time still sees its
reflections follow the time of day: a baked capture can carry *light terms*, and when the sun or
the sky changes the lighting feature rebuilds the capture's slot from them, as a bake under the new
light would give it, with no face render and no prefilter. A capture without terms, and a
handle with relighting off, behave as LGT-17's. The bench rows for run-time captures (the face
render, the prefilter, the BC6H encode) and for the relight exist and run on any GPU with
timestamps.

**Decision: light terms, not a probe ratio.** The outline's per-channel ratio of probe irradiance
cannot work as filed and would not be enough if it could:
- **Probes do not change at run time.** Baked probes hold the light of their bake; runtime probe
  relighting is not built ("Where the code stands": Missing). A ratio of the probes now to the
  probes then is 1 whatever the sun does.
- **A ratio cannot move light.** Turning the sun moves the sunlit patches in the room a capture
  sees; one scale per channel brightens or tints the whole capture and keeps its patches where
  the bake left them.
- **Light is linear.** The bake traces Lambertian surfaces lit by the scene's sky (two
  hemispheres), its sun, its point lights and emitters; the radiance a capture holds is a sum
  over those sources, per channel, each times its colour, and the GGX prefilter and every mip
  are linear too. So the bake can trace each path once and keep, beside the radiance, what it
  owes to each source at unit strength: a *static* term (emitters and point lights), an *upper
  sky* and a *lower sky* term (per nit of each hemisphere), and one *sun* term per *sun key*
  (per lux, with the sun in that key's direction). At run time the capture under any sky and any
  sun colour is exactly `static + upper × sky_upper + lower × sky_lower + sun × sun_term`, and
  a sun direction between keys is the two nearest keys' terms blended by angle.
- **Where the sum is taken.** In the slot, once per change, not in the resolve: the resolve,
  SSR's fallback, the forward contract and the CPU twin read the slot as they read every capture
  (no shader, binding or block changes, no material hash changes), and a pixel pays one capture
  read whatever the number of terms. A compute pass, `lighting.capture_relight`, sums the terms
  of one capture a frame into its slot: halves through LGT-24's storage views, or BC6H through
  LGT-32's encoder, so BC6H pools stay compressed. A relight is far cheaper than a run-time
  capture: no six views of the scene and no prefilter, one sum a texel and, for BC6H, one encode.
- **Memory.** The terms live in CPU memory with the capture, in its encoding (BC6H: 131 KB a 128²
  term); only the capture being relit has its terms on the GPU, in one terms texture the relight
  reuses. A relit capture's slot costs what any capture's does.
- **Keys are content.** Sun keys are bake settings: a game bakes the directions its sun takes
  (for a fixed day arc, every couple of hours of it, from its time-of-day model). A sun far from
  every key still gets the nearest key's pattern at the right strength and colour.

**Read first.** Module spec: "Reflections", "Baked fallback". LGT-17's, LGT-24's, LGT-25's and
LGT-32's work packages and Built paragraphs. The environment spec's implementation status (the sun
is lighting's first directional light; the sky reaches lighting as two hemisphere radiances through
`set_sky` or `SkyLight`). Code: `euc_lighting/src/captures.rs` (`ReflectionCapture`, `MRCP`,
`CaptureLight`), `src/runtime_captures.rs` (`CaptureUpdate`, `SlotTarget`, the encode),
`src/feature.rs` (`capture_array`, `view_captures`, `capture_light`, `read_reflection_capture`),
`src/shaders.rs` (`CAPTURE_*_WGSL`); `euc_lighting_bake/src/trace.rs` (`Tracer::path`) and
`src/capture.rs`; `euc_lighting/tests/bench.rs` and `src/bench.rs`; `euc_verify_harness::bench`.

**Change.**
- `euc_lighting_bake`: `Tracer` traces a path once and splits it by source
  (`radiance_terms`), consuming the same random numbers as `radiance`, so the capture's own mips
  are the plain bake's bit for bit; `CaptureBakeSettings::relight` (`Option<SunKeys>`, up to 13
  keys) bakes and prefilters the terms beside the radiance, in the same encoding, through
  `CookCtx::par_map`. The settings' bytes and the step's bytes for a capture without terms are
  unchanged (no cache key or step version changes for existing content).
- `euc_lighting::captures`: `CaptureTerms` (the bake's light, the sun keys and the terms),
  `ReflectionCapture::with_terms` / `terms` / `relit` (the CPU twin of the relight);
  `CaptureTerms::weights` (the per-term colour for a light); `MRCP` v3, written only for a capture
  with terms (v2 for every other, unchanged); `CaptureLight` gains the lower sky.
- `euc_lighting::runtime_captures`: `lighting.capture_relight` and its terms texture, beside
  LGT-24's passes, sharing LGT-32's encode targets and encode pass.
- `euc_lighting::feature`: a baked capture with terms is uploaded as before (its own mips, the
  bake's light), then, when `r.gi.relit_captures` is on and the light has moved from the light
  its slot holds by `r.gi.capture_relight_deg` or 1/32 of a colour (LGT-24's rule), relit; at
  most one capture a frame, the first in the view's blend order. The pool is written on the GPU
  (storage for halves, the encoder for BC6H) while such a capture is placed.
  `read_reflection_capture` reads a resident relightable capture back from its slot.
- GPU timestamps on the run-time capture's compute passes (`lighting.capture_face`,
  `lighting.capture_downsample`, `lighting.capture_prefilter`, `lighting.capture_encode`) and the
  relight, through the lighting timer, so `LightingHandle::pass_timings` names each.
- Benches (`euc_lighting/tests/bench.rs`): `bench_capture_face`, `bench_capture_prefilter`,
  `bench_capture_encode`, `bench_capture_relight`; four budget rows in the module spec and their
  baselines through `budgets-sync --write`.
- Settings: `r.gi.relit_captures`.

**API.**

```rust
// euc_lighting::captures
pub const MAX_SUN_KEYS: usize = 13;
pub struct CaptureLight { pub sun_direction: Option<Vec3>, pub sun: [f32; 3], pub sky: [f32; 3],
                          pub sky_lower: [f32; 3] }            // + sky_lower
pub struct CaptureTerms { pub bake_light: CaptureLight, pub sun_keys: Vec<Vec3>,
                          pub terms: Vec<ReflectionCapture> }   // static, upper, lower, suns
impl CaptureTerms { pub fn weights(&self, light: &CaptureLight) -> Vec<[f32; 3]>; }
impl ReflectionCapture {
    pub fn with_terms(self, terms: CaptureTerms) -> Result<Self, LightingError>;
    pub fn terms(&self) -> Option<&CaptureTerms>;
    pub fn relit(&self, light: &CaptureLight) -> Result<ReflectionCapture, LightingError>;
}
// euc_lighting_bake
pub struct SunKeys { .. }   // Copy, up to MAX_SUN_KEYS unit directions toward the sun
impl SunKeys { pub fn new(keys: &[[f32; 3]]) -> Result<Self, BakeError>; pub fn keys(&self) -> &[[f32; 3]]; }
pub struct CaptureBakeSettings { .., pub relight: Option<SunKeys> }
impl CaptureBakeSettings { pub fn with_relight(self, keys: SunKeys) -> Self; }
```

**Steps.**
1. The terms bake: the tracer's split path, the settings, the bake and the step; held to the
   plain bake (the capture's own mips, bit for bit) and to bakes under other lights.
2. The format and the CPU relight: `CaptureTerms`, `MRCP` v3, `weights`, `relit`.
3. The GPU relight: the pass, the terms texture, the pool rule, scheduling, read-back.
4. Goldens: the relit slot against its CPU twin and against a direct bake under the new light; the
   image against the image with the direct bake.
5. Timestamps on the capture passes and the four benches; budget rows and baselines; samples
   measured on lavapipe recorded in the Built paragraph for a person to replace.

**Tests.**
- `euc_lighting` unit (`captures.rs`): `relight_weights_follow_the_keys` (on a key, between two by
  angle, one key, none, sky colours, no sun); `relit_is_the_weighted_sum_of_the_terms`;
  `capture_terms_round_trip_through_mrcp_v3` (and a capture without terms writes v2 as before);
  `terms_that_do_not_match_are_refused`; settings parse.
- `euc_lighting_bake` (`tests/captures.rs`): `relightable_bake_keeps_the_plain_bake` (its own
  mips, bit for bit; the step's bytes on one and four workers, double-cooked);
  `terms_rebuild_the_bake_under_another_light` (a capture baked under a key's sun and another
  sky against the terms relit to that light: within half rounding).
- GPU (`euc_lighting_bake/tests/relit_captures.rs`, the golden): a courtyard whose sunlit patch
  moves with the sun, baked with keys under one light; the lighting feature told of another light
  (another sky, the sun between two keys and of another colour):
  `relit_slot_matches_the_cpu_relight` (halves: within one half step of `relit`; BC6H: the slot's
  blocks against `bc6h_encode_block` of `relit`'s halves, the share bit for bit stated, every block
  within LGT-32's tolerance); `relit_capture_is_a_bake_under_the_new_light` (the slot against a
  capture baked directly under the new light, per mip, stated; and the rendered image of a glossy
  floor reflecting it: FLIP against the image with the direct bake, stated and bounded, and far
  below the stale capture's); `relighting_off_or_no_terms_changes_nothing` (relighting off: the
  slot holds the bake's mips, bit for bit; a capture without terms: the same image as before).
- Benches skip cleanly without hardware (as LGT-02's).

**Settings.** Live: `r.gi.relit_captures` (toggle, on, every tier).

**Done when.** `cargo test -p euc_lighting -p euc_lighting_bake`; `cargo run -p xtask --
budgets-sync --check`; `cargo run -p xtask -- ci`.

**Review.** The decision above (terms, not a ratio); `lighting.capture_relight` (a new compute
pipeline; no existing PSO or material hash changes); the four budget rows and their targets; the
goldens and samples measured on lavapipe only.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Reflections", "Baked
fallback", "Performance budgets").

**Built (review).** As above, with these results and choices:
- **Light terms, not a probe ratio** (the decision above). The bake's tracer hands each path's
  light to a sink in the order it finds it (`Tracer::radiance_terms`): the radiance, and the same
  light split into the static sources, the upper and the lower sky (per nit) and the sun at each
  key (per lux, one shadow ray a key a bounce). It draws the same random numbers as
  `Tracer::radiance`, so a relightable capture's own mips are the plain bake's bit for bit
  (`relightable_bake_keeps_the_plain_bake`), and every term is prefiltered and encoded as the
  capture is. `CaptureBakeSettings::relight` (`SunKeys`, up to 13 unit directions toward the sun)
  turns it on; settings without it keep their version 2 bytes, so no existing cache key or step
  version changes. Relit by its terms to another light (another sky, the sun on a key, of another
  colour), a capture is the bake under that light within half rounding (worst 0.098%, mean
  0.009%, `terms_rebuild_the_bake_under_another_light`).
- **Format.** `MRCP` v3 adds, after the capture's mips, the bake's light (`CaptureLight`), the sun
  keys and each term's mips in the capture's encoding; it is written only for a capture with
  terms, and every other capture keeps its v2 bytes. `CaptureTerms` (`ReflectionCapture::
  with_terms`, `terms`) holds them; `CaptureTerms::weights` gives each term's colour under a light
  (the sun's colour times its lux shared between the two nearest keys by angle,
  `sun_key_shares`), and `ReflectionCapture::relit` is the CPU twin of the GPU sum
  (`relight_texel`). A 128² BC6H capture with four keys is eight captures' bytes (about 1 MB) in
  CPU memory; on the GPU it costs one slot.
- **The relight.** While `r.gi.relit_captures` is on (every tier) and a capture with terms is
  placed, the pool is written on the GPU (halves with storage use, or BC6H through LGT-32's
  encoder, by LGT-32's rule). A capture goes up with its own mips and the bake's light; then, in
  the first view that lists it, when the frame's light (the first directional light, the sky's two
  hemispheres) has moved from the light its slot holds by `r.gi.capture_relight_deg` or 1/32 of a
  colour (LGT-24's `CaptureLight::moved_from`), `lighting.capture_relight` uploads its terms into
  one terms texture and sums them, times the weights, into the slot (straight into halves, or into
  the encode source and through `capture_encode`). One capture a frame, the first in the view's
  blend order: the terms texture holds one capture. A slot is consistent at pass granularity, so a
  reader sees the old or the new capture, never a mix. Off, a relit slot goes back to the bake's
  own mips. `read_reflection_capture` reads a resident relightable capture from its slot.
- **Interpolation between keys.** On a key the relit slot is the direct bake within half
  rounding (worst 0.13%); between keys 20° apart the two nearest keys' terms are cross-faded, so a
  sunlit patch that moves shows as two half-strength patches: mean error 13.7% against the direct
  bake (the stale capture's 46.5%), image FLIP 0.069 (stale 0.241). Denser keys narrow it; a game
  bakes keys along the arc its sun takes.
- **GPU goldens** (`euc_lighting_bake/tests/relit_captures.rs`, lavapipe): a courtyard (a roof
  over half, a pillar) baked with keys every 20° under a white noon sun and a blue sky, lit at run
  time by a warm sun and an evening sky. `relit_slot_matches_the_cpu_relight`: halves, 0 of 24,480
  values more than a half step from `relit`; BC6H, 299 of 510 blocks bit for bit the cook's
  encoding of the twin's halves (the GPU's sum of a texel rounds to the next half where the CPU's
  does not, a fused multiply-add or the BC decoder, about half the values, and a block of other
  halves is another block), the slot's error against the twin 0.0120 mean and 0.319 worst against
  the cook's encoding's 0.0121 and 0.319. `relit_capture_is_a_bake_under_the_new_light`: the
  figures above, bounds × 1.3 (capture mean 0.18, FLIP 0.09, each also under half the stale
  capture's). `relighting_off_or_no_terms_changes_nothing`: off, the slot is the bake's own mips
  and the image is the image of the same mips without terms, bit for bit; on, under the bake's own
  light, nothing is relit.
- **Bench rows.** Four rows in the module's budget table with baselines (`budgets-sync --write`;
  `--check` passes): `bench_capture_face` (one capture view, every renderer pass but the write
  into the staging cube), `bench_capture_prefilter` (box pyramid and GGX), `bench_capture_encode`
  (every mip, the mean of a frame's encodes) and `bench_capture_relight` (the sum; its encode is the
  encode row), over the city day at High with a 128² run-time capture rendered every frame (six
  faces, `CaptureRefresh::Always`) and a BC6H capture with seven terms relit every frame (the sun
  turns 3° a frame). The capture compute passes now take timestamps through the lighting timer
  under their own names. The benches record only on a real GPU with timestamps; the ignored
  `measure_capture_costs_on_any_adapter` prints the same medians on any adapter and records
  nothing. **Lavapipe-only samples** (llvmpipe, Mesa 25.2.8, 9 frames, a software rasteriser on a
  shared container CPU, not a budget figure): face 46.6 ms, prefilter 81.8 ms, encode 47.2 ms,
  relight 24.2 ms (6.4 ms with halves terms; lavapipe decodes BC6H in software). The targets
  (0.4, 0.15, 0.3, 0.05 ms) are set from the work, not measured.
- **PSO and material hashes (listed loudly).** **One new compute pipeline,
  `lighting.capture_relight`** (two uniform records, a 2D-array texture read by `textureLoad` and
  a write-only `Rgba16Float` storage 2D array; no storage buffer, nothing near the visbuffer cull),
  made when a capture is first relit (with LGT-24's three, which a relight makes too). The
  existing capture passes gain timestamps (pass descriptors, not PSO keys) and the downsample runs
  in a compute pass of its own; no existing shader, binding, block or material changes, so **no
  existing PSO or material hash changes**.
- **Changed for LGT-24.** `CaptureLight` gains `sky_lower`, so a change of the lower sky alone now
  makes a run-time capture stale, as it should have.
- **Settings.** Live: `r.gi.relit_captures` (on, every tier).

Provisional on: LGT-24, LGT-32, LGT-17 and LGT-25 (review), whose pool, run-time passes, encoder,
format and goldens this builds on; LGT-07 (review), the tracer.

Still open:
- One capture is relit a frame; a view with many stale relightable captures takes as many
  frames to relight them all, the stale ones still showing their last light.
- Between keys the sun's patches cross-fade rather than move (above); point lights and emitters
  are baked into the static term and do not follow changes.
- The bake costs about one more shadow ray a key a bounce and a prefilter and encode a term.
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch31-ruling.md P4. The decision to relight by light terms rather than the outline's probe ratio.
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch31-ruling.md P4. The new `lighting.capture_relight` pipeline (above).
- Person check (delegated, Decision Maker, 2026-11-29): met, the qa-lead sign-off below, reviews/done-sweep/batch31-ruling.md Q2; the samples carried to VER-20, reviews/done-sweep/batch31-ruling.md P2. The four budget rows' targets and hard limits, and their baselines in
  `verify/baselines/reference/euc_lighting.json` (a protected path); the samples above are
  lavapipe's, to be replaced by `bench_capture_*` on the reference GPU.
- Person check (delegated, Decision Maker, 2026-11-29): carried to VER-23, reviews/done-sweep/batch31-ruling.md P1. The goldens and bounds were measured on lavapipe only; a run on real GPU
  hardware.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

QA-lead sign-off (delegated, Decision Maker, 2026-11-29, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `verify/baselines/reference/euc_lighting.json`, rows `bench_capture_face`, `bench_capture_prefilter`, `bench_capture_encode`, `bench_capture_relight` (33836c48, #774), approved, reviews/done-sweep/retro-b31-prs.md

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 3; relighting by light terms and `lighting.capture_relight` decided (P4); its ignored capture benches run in `ci-logs/done-sweep/extra-b31-2.log`; carries: the four rows' samples to VER-20 (P2), `relit_captures.rs` on real GPU to VER-23 (P1); record `reviews/done-sweep/LGT-31.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### LGT-32 Run-time captures kept as BC6H

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-24, LGT-25, LGT-17 | done |

**Scope (outline, as filed).** LGT-24 writes run-time captures as halves, so while one is placed
the pool is `Rgba16Float` and baked BC6H captures are decoded at upload (8× their memory). A GPU
BC6H encoder (mode 11, then two-region modes, as the texture cook's) after the prefilter writes
blocks into a buffer copied into a `Bc6hRgbUfloat` slot, so the pool stays compressed; held to the
CPU encoder's error bounds and to LGT-17's golden. Filed by LGT-24.

**Split.** The outline holds two encoders: mode 11 (the texture cook's only mode today) and the
two-region modes. Two-region modes need an encoder *and a decoder* in the asset pipeline first:
`euc_asset_format::bc6h_decode_block` decodes mode 11 only, and the CPU twin, `read_reflection_
capture` and the BC fallback all decode a slot's blocks through it. Writing modes 1 to 10 on the GPU
before the CPU can read them would break the twin and the read-back. This WP builds the mode 11
GPU encoder into the slot; two-region modes on both sides are filed as LGT-33.

**Goal.** While run-time captures are placed on a GPU with BC, the capture pool stays
`Bc6hRgbUfloat`: a run-time capture's prefiltered mips are encoded to BC6H on the GPU, by the same
algorithm as the texture cook's `bc6h_encode_block`, and copied into its slot, so the pool costs an
eighth of LGT-24's halves and baked BC6H captures go up as they are. A GPU without BC, or a handle
whose baked captures are halves, keeps LGT-24's `Rgba16Float` pool.

**Read first.** Module spec: "Reflections", "Baked fallback". LGT-17's, LGT-24's and LGT-25's work
packages and Built paragraphs (above and below). Code: `euc_lighting/src/runtime_captures.rs`
(`CaptureUpdate`, `SlotTarget`), `src/feature.rs` (`capture_array`, `view_captures`,
`add_capture_face`, `read_reflection_capture`), `src/shaders.rs` (`CAPTURE_*_WGSL`),
`tests/runtime_captures.rs`; `euc_asset_pipeline/src/texture.rs` (`bc6h_encode_block`, its
candidates, least squares and endpoint nudges); `euc_asset_format/src/bc.rs` (`bc6h_palette`,
`bc6h_unquantize`, `bc6h_decode_block`); `euc_rhi` `copy_buffer_to_texture` (256-byte rows),
`DeviceCaps::texture_compression_bc`, `DeviceDesc::compressed_textures`.

**Change.**
- `euc_lighting::runtime_captures`: `SlotTarget` says how the slot is written: storage views of
  halves (LGT-24) or BC6H. For BC6H, the prefilter writes into an *encode source* (a half cube of
  the capture's size and mips, kept with the staging cube) instead of the pool; a new compute pass,
  `capture_encode`, encodes each mip of the staging cube's mip 0 and the encode source's mips 1
  and up into a storage buffer of blocks laid out for `copy_buffer_to_texture` (rows padded to
  256 bytes); then one copy per mip into the slot's six layers. All of it in the last face's pass,
  as before, so a slot still never holds half a capture.
- `#[doc(hidden)] pub fn gpu_bc6h_encode`: the same pipeline on texels the caller gives, for the
  tests to hold the GPU encoder to the CPU's.
- WGSL (`src/shaders.rs`): `CAPTURE_ENCODE_WGSL`, `capture_encode`: one thread a block, the CPU
  encoder's steps in its order. The steps WGSL does not pin down are done in integers so they are
  exact on every GPU: the half patterns (read from a half texture, so exact), the 64/31 scale (a
  correctly rounded integer division), Rust's round-half-away, and the 64-bit error sums.
- `euc_lighting::feature`: the pool is `Bc6hRgbUfloat` with `COPY_SRC` while run-time captures
  are placed when the GPU has BC, `r.gi.capture_bc6h` is on and the baked captures are BC6H (or
  none is placed); otherwise LGT-24's halves. `read_reflection_capture` reads a BC6H slot back as
  blocks (`ReflectionCapture::from_bc6h`).
- Settings: `r.gi.capture_bc6h`.
- **PSO.** One new compute pipeline, `lighting.capture_encode`, with a storage buffer in its own
  pass (not the visbuffer cull). `lighting.capture_prefilter` is unchanged (it writes the encode
  source, a texture of the same format, through the same binding). No existing shader, binding,
  block or material changes: no existing PSO or material hash changes.

**Decisions** (why, for review):
- **Same algorithm, not a GPU-friendly one.** A faster GPU encoder (bounding box only, no
  nudges) would be cheaper but would not match the cook; matching it keeps one error model for
  baked and run-time captures, lets the tests compare block for block, and keeps the encode cost
  where it is paid once per capture render. Mode 11 only, so every reader still decodes it.
- **Bit-exact where the spec allows.** Add, subtract and multiply are correctly rounded in WGSL;
  division and `sqrt` are not, and compilers may fuse a multiply and an add. The power iteration
  and least squares keep the CPU's float steps; elsewhere integers make it exact. The test states
  how many blocks match bit for bit and holds the others to the CPU block's error.
- **Encode source, not the pool.** A BC6H texture cannot be a storage target, so the prefilter
  writes halves into a texture the encoder reads; mip 0 is read from the staging cube itself.
- **When BC6H.** The device decides (BC sampling), then the baked captures (one encoding per
  handle, LGT-25), then `r.gi.capture_bc6h` (on), which keeps the halves path one key away for a
  comparison or a driver problem.

**API.**

```rust
// euc_lighting (hidden, for tests)
#[doc(hidden)]
pub fn gpu_bc6h_encode(device: &Device, shaders: &ShaderLibrary, width: u32, height: u32,
    texels: &[[f32; 3]]) -> Result<Vec<[u8; 16]>, RenderError>;   // blocks row-major
```

**Steps.**
1. The WGSL encoder and `gpu_bc6h_encode`; held to `bc6h_encode_block` on random HDR blocks,
   flat, grey, saturated and painted-environment blocks.
2. The slot path: the encode source, the block buffer, the copies; the pool format rule and the
   read-back.
3. The goldens and the memory: LGT-17's golden with the capture rendered at run time into a BC6H
   pool; the slot read back against the CPU encoder of the same halves.

**Tests.**
- `euc_lighting` GPU (`tests/runtime_captures.rs`): `gpu_bc6h_matches_the_cpu_encoder` (blocks
  of several kinds: the share bit for bit, stated; every block's error within the CPU block's
  error × 1.05 + one half step², and every block decodes);
  `runtime_capture_meets_lgt17s_golden_as_bc6h` (LGT-17's off-screen scene and path-traced
  reference with the capture rendered at run time into a BC6H pool: FLIP within 0.09, and within
  0.005 of LGT-24's halves); `bc6h_slot_is_the_cpu_encoding_of_the_halves` (the same capture
  rendered with `r.gi.capture_bc6h` off and on: each BC6H mip against `bc6h_encode_block` of the
  half slot's texels); `the_pool_stays_bc6h` (format and slot bytes while a run-time capture is
  placed); `without_bc_the_pool_is_halves` (a device made without compressed textures).
- Settings parse.

**Settings.** Live: `r.gi.capture_bc6h` (toggle, on, every tier).

**Done when.** `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** The new pipeline (listed above); the bit-exact share and tolerance, measured on
lavapipe only; the encode's cost per capture render.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Reflections", "Baked
fallback").

**Built (review).** As above, with these results and choices:
- **Split.** Mode 11 on the GPU (this WP); two-region modes on both sides are LGT-33, because
  every reader (the CPU twin, `read_reflection_capture`, the BC fallback) decodes slots through
  `bc6h_decode_block`, which decodes mode 11 only, and the decoder and cook encoder are the asset
  pipeline's.
- **The cook's algorithm, on the GPU.** `CAPTURE_ENCODE_WGSL` is `bc6h_encode_block` step for
  step (one thread a block): the principal axis by eight power iterations, its two insets and the
  box's four diagonals as candidates, two least-squares refits, endpoint nudges of ±1 and ±2, the
  first-index swap, mode 11's bit layout. Integers where WGSL does not pin floats down: the half
  patterns (the source is a half texture), 64/31 as a correctly rounded integer division, Rust's
  round-half-away, 64-bit error sums as two words, the first of equal errors. **Bit for bit on
  lavapipe:** 2,304 of 2,304 test blocks (random HDR over six decades, saturated, grey ramps,
  flat, part black, a painted environment) and 2,046 of 2,046 blocks of a rendered capture's
  slot (every mip) equal `bc6h_encode_block` of the same halves. The stated tolerance, for GPUs
  that round a division or `sqrt` differently or fuse a multiply-add in the power iteration or
  least squares: at least 90% of blocks bit for bit, and every block's error (squared, in half
  steps) within 1.05 × the CPU block's + 48.
- **The slot path.** The prefilter writes mips 1 and up into an *encode source* (a half cube kept
  with the staging cube; a BC6H texture cannot be a storage target), `capture_encode` reads mip 0
  from the staging cube and the rest from the source and writes a block buffer laid out for
  buffer-to-texture copies (rows padded to 256 bytes), and one copy a mip fills the slot's six
  layers, all in the last face's pass, so a slot still never holds half a capture.
- **When BC6H.** While run-time captures are placed and read, the pool is `Bc6hRgbUfloat` when
  the GPU samples BC, `r.gi.capture_bc6h` is on (the default) and the baked captures are BC6H or
  none is placed; otherwise LGT-24's halves (with storage use). The pool gains `COPY_SRC` while
  run-time captures write it, and `read_reflection_capture` reads a BC6H slot back as blocks
  (`ReflectionCapture::from_bc6h`), through a buffer copy, since the RHI reads back no compressed
  texture.
- **Memory.** A 128² slot is 131,040 bytes instead of 1,048,320; the encode keeps a 128² encode
  source (1,048,320 bytes) and a block buffer (145,920 bytes) once, made when a capture first goes
  into a BC6H pool. At medium's 16 slots the pool falls from 16.8 MB to 2.1 MB plus 1.2 MB.
- **Results** (lavapipe). `runtime_capture_meets_lgt17s_golden` now renders the capture both
  ways: as BC6H full FLIP 0.0716 and ROI 0.1064, the same as the halves to four places (bound
  0.09, and within 0.005 of the halves), and the floor's reflection of B 1.0000 of the halves'.
  `gpu_bc6h_matches_the_cpu_encoder`, `bc6h_slot_is_the_cpu_encoding_of_the_halves` (which also
  checks a device made without compressed textures keeps the halves, texel for texel the halves
  path's), `baked_bc6h_and_runtime_captures_share_a_bc6h_pool` (a baked BC6H capture and a
  run-time one read from one BC6H pool; with a baked capture of halves the pool is halves). LGT-24's
  `gpu_prefilter_matches_the_cpu_prefilter` pins `r.gi.capture_bc6h` off, as it measures the
  halves the prefilter writes.
- **PSO.** **One new compute pipeline, `lighting.capture_encode`** (a uniform record, a half
  2D-array texture and a read-write storage buffer, in its own compute pass; not the visbuffer
  cull), made when a capture first goes into a BC6H pool. `lighting.capture_prefilter` is
  unchanged (the same binding, pointed at the encode source). No existing shader, binding, block
  or material changes, so no existing PSO or material hash changes.
- **Settings.** Live: `r.gi.capture_bc6h` (on, every tier).

Provisional on: LGT-24, LGT-25 and LGT-17 (review), whose run-time path, BC6H slots and goldens
this builds on; APIPE-21 (done), the encoder this matches.

Still open:
- LGT-33 (two-region BC6H in the asset pipeline's decoder and encoder, then here) is filed below.
- The encode's GPU time per capture render is not measured: each block tries about a hundred
  endpoint pairs (as the cook does); a 128² capture is 8,190 blocks once per render. The bench
  rows for run-time captures on a real GPU are LGT-31's.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P30. The new `lighting.capture_encode` pipeline (above).
- Person check (delegated, Decision Maker, 2026-11-28): approved, the real GPU run carried to VER-20, reviews/done-sweep/batch28-ruling.md P30. Bit-exactness and the tolerance (≥ 90% of blocks bit for bit, error within
  1.05 × + 48) were measured on lavapipe only; a run on real GPU hardware.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch28-ruling.md P30. `r.gi.capture_bc6h` on by default for every tier.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-LGT-32.md`); P30 approved and met; carry: the slot test on real GPU hardware to VER-20 (the encode cost is LGT-31's); record `reviews/done-sweep/LGT-32.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### LGT-33 Two-region BC6H for captures and lightmaps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-32, LGT-25, LGT-20 | done |

**Scope (outline, as filed).** The texture cook's BC6H encoder writes mode 11 only (one colour
line a block), which LGT-25 measured shifts hue in small strongly coloured mips (worst 34% of a
channel). Add the two-region modes (1 to 10: 32 partitions, endpoint deltas) to
`euc_asset_format`'s decoder and the cook's encoder (mode 11 kept where it is better), then to
LGT-32's GPU encoder with the same rules, so baked and run-time captures and LGT-20's lightmaps
gain them together. It changes the cooked bytes of every BC6H texture, lightmap and capture (step
versions) and LGT-25's and LGT-32's error bounds. The decoder and the CPU encoder are the asset
pipeline's. Filed by LGT-32.

**Goal.** Every BC6H block decodes on the CPU, whatever mode wrote it, exactly as a GPU samples
it; and the texture cook's `bc6h_encode_block` chooses, block by block and by error, between
mode 11 and the ten two-region modes, so a block whose colours lie on two lines (a coloured
edge, a small mip of a saturated face, two lights of different hue on a lightmap texel run) keeps
both hues. Every BC6H the engine cooks gains it at once: HDR textures, LGT-20's lightmaps and
LGT-25's baked captures. The cook stays deterministic (the same texels give the same bytes on
any machine and worker count). The asset pipeline's APIPE-14 asks for the same two things on its
BC6H side; this WP builds that half and leaves multi-mode BC7 to APIPE-14.

**Read first.** This spec: LGT-20's, LGT-25's and LGT-32's work packages and Built paragraphs
(the lightmap and capture blocks, LGT-25's encoder error, LGT-32's GPU twin of the encoder).
Asset-pipeline spec: the BC6H paragraph (APIPE-06) and "Still to do"; its build spec: APIPE-06,
APIPE-14 (this WP's BC6H half) and APIPE-21 (`euc_asset_format`). The BC6H format: the Khronos
Data Format Specification's BC6H section (mode table, bit layouts, partition and anchor tables,
unquantisation and interpolation) and D3D's "BC6H Format". Code:
`euc_asset_format/src/bc.rs` (`BitReader`, `bc6h_unquantize`, `bc6h_palette`,
`bc6h_decode_block`), `src/texture.rs` (`level_rgba16f`); `euc_asset_pipeline/src/texture.rs`
(`bc6h_encode_block` and its tests, `TEXTURE_PROCESSOR_VERSION`, the `bc6h_format_golden`);
`euc_asset_pipeline/src/image_import.rs` (KTX2 BC6H levels kept as they are);
`euc_lighting_bake/src/lightmap.rs` and `src/capture.rs` (the step versions, the blocks),
`tests/lightmaps.rs` (`the_lightmap_bytes_are_pinned`), `tests/captures.rs`;
`euc_lighting/src/captures.rs` (`from_bc6h`, the BC6H tests), `src/shaders.rs`
(`CAPTURE_ENCODE_WGSL`), `tests/runtime_captures.rs` (the GPU twin tests);
`euc_renderer/tests/texture.rs` (the GPU decoder comparisons).

**Change.**
- `euc_asset_format::bc`: `bc6h_decode_block` decodes all fourteen unsigned modes: the two-bit
  and five-bit mode codes, each mode's scattered endpoint bits (one table of bit runs a mode,
  shared with the encoder), the sign-extended endpoint deltas of the transformed modes wrapped to
  the base precision, unquantisation at each mode's precision, the 32 two-region partitions and
  their anchor texels, 3-bit and 4-bit weights, and the final `× 31 / 64`. The four reserved
  mode codes (`10011`, `10111`, `11011`, `11111`) are refused (`FormatError::Texture`): no
  encoder writes them, so they mark damage. Hidden helpers the encoder shares:
  `bc6h_unquantize_bits`, `BC6H_PARTITIONS`, `BC6H_ANCHORS`, `BC6H_WEIGHTS3`, `Bc6hMode`
  (precisions and layout), `bc6h_pack_block`.
- `euc_asset_pipeline::texture`: `bc6h_encode_block` keeps today's mode 11 search as its first
  candidate, then, when a cheap two-line estimate says it can do better, fits the two-region
  modes and writes whichever block has the least error (mode 11 on ties). The mode 11 search
  stays available as `bc6h_encode_block_mode11` for LGT-32's GPU twin. `TEXTURE_PROCESSOR_VERSION`
  4. The crate-root re-exports gain `bc6h_encode_block_mode11`.
- `euc_lighting_bake`: `LIGHTMAP_BAKE_STEP_VERSION` 2 and `CAPTURE_BAKE_STEP_VERSION` 3 (their
  bytes change through the encoder; the record formats do not). Repin
  `the_lightmap_bytes_are_pinned`.
- `euc_lighting`: the run-time GPU encoder stays mode 11 (see Decisions); its twin tests compare
  against `bc6h_encode_block_mode11`. `bad_blocks_are_refused` uses a reserved mode, since mode
  `00` is now a valid block. LGT-25's capture error bounds are measured again.
- `euc_renderer`: tests only (every mode against the GPU's own decoder).
- No WGSL, PSO, binding, material or record-format change; `MTEX`, `MRCP` and the lightmap
  record are unchanged.

**API.**

```rust
// euc_asset_format::bc
pub fn bc6h_decode_block(block: &[u8; 16]) -> Result<[[u16; 3]; 16], FormatError>; // all 14 modes
#[doc(hidden)] pub fn bc6h_unquantize_bits(q: u32, bits: u32) -> u32;
#[doc(hidden)] pub const BC6H_PARTITIONS: [u16; 32];   // bit i: texel i is in region 1
#[doc(hidden)] pub const BC6H_ANCHORS: [u8; 32];       // region 1's anchor texel
#[doc(hidden)] pub const BC6H_WEIGHTS3: [u32; 8];
#[doc(hidden)] pub struct Bc6hMode { /* code, regions, base bits, delta bits, transformed */ }
#[doc(hidden)] pub const BC6H_MODES: [Bc6hMode; 14];
#[doc(hidden)] pub fn bc6h_mode_of(block: &[u8; 16]) -> Option<usize>;   // None: reserved
#[doc(hidden)] pub fn bc6h_region(partition: u32, texel: usize) -> usize;
#[doc(hidden)] pub fn bc6h_interpolate(a: [u32; 3], b: [u32; 3], weight: u32) -> [u16; 3];
#[doc(hidden)] pub fn bc6h_pack_block(mode: usize, fields: &[[u32; 3]; 4], partition: u32,
    indices: &[u8; 16]) -> [u8; 16];   // fields as stored: w, then deltas or endpoints
// euc_asset_pipeline (re-exported at the root)
pub fn bc6h_encode_block(texels: &[[f32; 3]; 16]) -> [u8; 16];        // mode 11 or two-region
pub fn bc6h_encode_block_mode11(texels: &[[f32; 3]; 16]) -> [u8; 16]; // mode 11 only (LGT-32)
```

**Steps.**
1. Decoder: the mode table, the bit-run layouts, deltas, unquantisation, partitions, anchors.
   Tests against hand-built blocks of every mode and against the GPU's decoder.
2. Encoder: the two-line estimate over the 32 partitions, the fit for each two-region mode on
   the best partitions (quantise, least squares, nudges within the delta ranges, the anchor
   swaps), the choice by error against mode 11. Round trips, determinism and the error bounds.
3. Versions and goldens: `TEXTURE_PROCESSOR_VERSION`, the lightmap and capture step versions,
   the `bc6h_format_golden` and the pinned lightmap bytes; the lighting tests' error bounds
   measured again; LGT-32's twins against `bc6h_encode_block_mode11`.

**Tests.**
- `euc_asset_format` unit: `bc6h_layouts_cover_every_bit` (each mode's runs cover w at the
  base precision and x, y, z at the delta precisions exactly once, 82 or 65 header bits),
  `bc6h_delta_endpoints_wrap_and_sign_extend` (hand-built mode 1 and mode 14 blocks),
  `bc6h_reserved_modes_are_refused`, `bc6h_partitions_and_anchors_agree` (each anchor is in
  region 1; region 0's anchor is texel 0), and `bc6h_pack_and_decode_round_trip` (random fields
  for every mode packed and decoded back, against a decode worked out without the tables).
- `euc_asset_pipeline` unit: `bc6h_round_trip_error_bound` (the crossed-channel bounds tighten
  to the measured values; APIPE-14's target for it is a mean of 0.029 and a worst of 0.18 stops),
  `bc6h_two_region_blocks_keep_both_hues` (two shades of a warm colour beside two of a cold
  one: a two-region mode, with a fraction of mode 11's error), `bc6h_never_does_worse_than_mode11`
  (random noise, split and ramp blocks: the chosen block's error is never above mode 11's, and
  another mode is written only when it is lower), `bc6h_encode_is_deterministic` (random HDR
  blocks from half patterns twice, and a pinned hash of their bytes), `bc6h_format_golden`
  (repinned).
- `euc_renderer` GPU: `bc6h_every_mode_matches_the_gpu` (random fields for every mode, and the
  cook's own two-region blocks, sampled on the GPU and decoded on the CPU: bit for bit).
- `euc_lighting_bake`: `the_lightmap_bytes_are_pinned` (repinned), the capture and lightmap
  determinism tests on any worker count, `half_and_bc6h_bakes_agree` (measured again).
- `euc_lighting`: LGT-25's `bc6h_capture_is_close_to_the_halves` (measured again, bounds
  tightened), `bad_blocks_are_refused`, LGT-32's GPU twin tests against the mode 11 encoder.

**Settings.** None. The encoder has no run-time key; its choice is part of the cook's version.

**Decisions** (why, for review):
- **The GPU encoder stays mode 11.** A WGSL port would have to search 32 partitions and ten
  modes per block, each with its own endpoint quantisation and delta checks, in one thread a
  block: several times LGT-32's register use and per-block work, for a capture re-rendered at
  run time, with bit-exactness to the CPU harder to hold (more float steps the spec leaves
  loose). The gain is in the small mips of strongly coloured captures, which feed rough
  reflections. Every reader decodes both, so baked two-region and run-time mode 11 captures
  share one BC6H pool. The port is filed (LGT-34), to be weighed against the encode's GPU time
  that LGT-31's bench rows measure on real hardware.
- **Two-region search bounded by an estimate.** Each partition is scored by fitting a line to
  each region's points without quantisation; the full fit (each mode's quantisation, least
  squares, nudges) runs only on the best few partitions and only when the estimate beats mode
  11's error, so smooth blocks cost about what they cost before.
- **Ties keep mode 11**, so a block two-region cannot improve keeps its old bytes.
- **Modes 12 to 14** (one region, more endpoint precision through deltas) are decoded but not
  written: the hue loss LGT-25 measured is a second colour line, not endpoint precision.

**Done when.** `cargo test -p euc_asset_format -p euc_asset_pipeline -p euc_renderer
-p euc_lighting -p euc_lighting_bake`; `cargo run -p xtask -- ci`.

**Review.** The decoder against the spec's tables (and the GPU comparison); the encoder's
determinism; every repinned golden (listed as Person checks in Built); the GPU path left on
mode 11.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Reflections", "Baked
fallback"); [asset-pipeline.md](../../modules/assets/asset-pipeline.md) (the BC6H paragraph).

**Built (review).** As above, with these results and choices:
- **The decoder.** One table of bit runs a mode (`BC6H_MODES`), read by the decoder and written
  by the encoder's packer, with each mode's code, regions, base and delta precisions; the deltas
  sign-extended and wrapped to the base precision; unquantisation at each precision (unchanged
  past 15 bits); the 32 partitions and anchors; 3- and 4-bit weights. **Against the GPU's own
  decoder (lavapipe): bit for bit** on 1,792 random blocks, 128 of each of the fourteen modes
  (`bc6h_every_mode_matches_the_gpu`); swapping two bits of one mode's table fails it. The four
  reserved codes are refused (`FormatError::Texture`), as damage: GPUs decode them as zero, but
  no encoder writes them and the cook's readers refuse damaged blocks elsewhere.
- **The encoder.** Mode 11's search is unchanged (`bc6h_encode_block_mode11`, so LGT-32's GPU
  encoder still matches it bit for bit: 2,304 of 2,304 test blocks and 2,046 of 2,046 slot
  blocks). Then every partition is scored from each region's sums (the points' squared distance
  off the region's principal line plus a uniform spread over its 7 index steps); when the best
  score beats mode 11's error, the best **two** partitions are fitted in all ten two-region modes:
  the regions' line ends, the nearer one to each anchor first, quantised at the mode's base
  precision with x, y and z clamped within its deltas of w, two least-squares refits, then two
  rounds of ±1 and ±2 nudges on the best block, each candidate's anchors swapped and kept only if
  it still fits the deltas. The block with less error wins; mode 11 on ties. Fitting two, four,
  eight or all 32 partitions gave the same error on the tests' images (two guards the score's
  ranking); more nudge rounds changed nothing measurable.
- **Determinism.** Only IEEE add, multiply, divide and `sqrt` (correctly rounded in Rust, no
  fused multiply-add), a stable sort with `total_cmp`, and the first of equal errors: the same
  texels give the same bytes on any machine, debug or release, and on any worker count (the
  lightmap and capture steps' worker-count tests pass). `bc6h_encode_is_deterministic` pins a hash
  of 300 blocks built from half patterns.
- **Results.** HDR gradients: mean 0.0134 and worst 0.0695 stops (log2) (mode 11: 0.018 and
  0.09); crossed channels: 0.0278 and 0.217 (mode 11: 0.042 and 0.51; APIPE-14's target, from
  `intel_tex_2`'s basic profile, is 0.029 and 0.18, so the mean meets it and the worst does
  not). Two coloured shades a region: 34,888 squared half steps against mode 11's 614,696, worst
  4.5% of a channel against 11.6% (BC6H's deltas only reach regions 1.7 stops apart at 8 bits).
  LGT-25's painted capture: mean 1.07% and worst 15.3% of a channel against the halves (mode 11:
  1.57% and 34.2%); the baked room: 0.46% and 15.2% (0.53% and 16.4%). The capture twin with
  BC6H: mean 0.18%, worst 5.67%. LGT-17's golden with the baked capture as BC6H: FLIP 0.0715 and
  ROI 0.1052, unchanged to four places. Bounds are the measured values × 1.3.
- **Cost.** In release on this container the encoder takes about 76 µs a block on smooth
  gradients (70% of them go two-region) and 92 µs on noise, against mode 11's 16 and 25: the
  partition score is about 16 µs and runs on every block; the fits run only where the score wins.
- **The GPU stays on mode 11** (as Decisions above). Filed as LGT-34 below, to be weighed against
  LGT-31's GPU timings.
- **Versions.** `TEXTURE_PROCESSOR_VERSION` 4 (every cook key moves, as every source keys on
  every processor's version), `LIGHTMAP_BAKE_STEP_VERSION` 2, `CAPTURE_BAKE_STEP_VERSION` 3. The
  probe bake (LGT-07) has no BC6H: its pinned bytes are unchanged. `MTEX`, `MRCP` and the
  lightmap record are unchanged; their readers decode any mode.
- **No WGSL, PSO, binding or material hash change** (only Rust doc comments in `shaders.rs`).
- **Settings.** None.

Provisional on: LGT-32, LGT-25 and LGT-20 (review), whose GPU encoder, BC6H captures and BC6H
lightmaps this changes; APIPE-06 and APIPE-21 (done), the encoder and decoder it extends.

Still open:
- LGT-34 (two-region modes in the GPU capture encoder) is filed below.
- Carried to APIPE-40 (delegated review, Decision Maker, 2026-11-28, `reviews/done-sweep/retro-LGT-33.md` S1): APIPE-14's worst on
  crossed channels (0.18 stops) is not met (0.217); a wider search (both ends' insets, more
  modes nudged) or modes 12 to 14, with the cook encoder's `powi(2)` written as `x * x`.
- The texture cook encodes a texture's blocks on one thread; at about 5× mode 11's cost a large
  HDR sky takes seconds. Encoding a level's rows through the step's workers would win it back.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P31. The repinned goldens: `bc6h_format_golden` (`tests/golden/bc6h_gradients.mtex`)
  and `bc6h_encode_is_deterministic`'s hash in `euc_asset_pipeline`; the cook keys in
  `cook_tests.rs` (`a_png_key_is_pinned_and_sheets_key_on_their_own_input`,
  `png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default`), moved only by
  `TEXTURE_PROCESSOR_VERSION`; LGT-20's `the_lightmap_bytes_are_pinned` (lightmap hash). LGT-25's
  and LGT-32's goldens and LGT-07's pinned bytes did not change.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P31. The tightened error bounds (above), measured on lavapipe and this CPU.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch28-ruling.md P31. Reserved BC6H modes are refused on the CPU while GPUs decode them as zero.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed (`reviews/done-sweep/retro-LGT-33.md`, no B; S1 filed as APIPE-40, with N1's `powi(2)` folded in); P31 approved; carries: APIPE-40, `bc6h_every_mode_matches_the_gpu` on real GPU hardware to VER-20; record `reviews/done-sweep/LGT-33.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### LGT-34 Two-region BC6H in the GPU capture encoder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-33, LGT-31 | done |

**Scope (outline, as filed).** LGT-32's GPU encoder writes mode 11 only, held bit for bit to the texture
cook's `bc6h_encode_block_mode11`; since LGT-33 the cook also writes the ten two-region modes,
so run-time captures keep mode 11's hue loss in small strongly coloured mips (LGT-25's painted
capture: a worst of 34% of a channel, against 15% baked). Port LGT-33's partition score and
two-region fit to `CAPTURE_ENCODE_WGSL` with the same rules, integers wherever WGSL leaves floats
loose, held to `bc6h_encode_block` by LGT-32's share-and-tolerance test, once LGT-31's bench rows
give the mode 11 encode's GPU time on real hardware to weigh the cost against (the CPU search
costs about 4 to 5 times mode 11's). Filed by LGT-33.

**Goal.** A run-time capture encoded on the GPU gets the same blocks the texture cook's
`bc6h_encode_block` writes for the same halves: mode 11, or one of the ten two-region modes where
it has less error. So run-time and baked captures share one error model again (LGT-25's painted
capture: a worst of about 15% of a channel rather than 34%), the relit captures (LGT-31) gain it
too, and a game whose GPU budget cannot afford the search turns it off with one key and keeps
LGT-32's mode 11 encoder, unchanged.

**Read first.** This spec: LGT-25's, LGT-31's, LGT-32's, LGT-33's and LGT-36's work packages and
Built paragraphs (the slot path, the bench rows, the GPU encoder and its share-and-tolerance
test, the CPU two-region search and its cost). Asset-pipeline build spec: APIPE-14 and APIPE-39
(a deterministic encoder kept fast without changing its bytes). Code:
`euc_lighting/src/shaders.rs` (`CAPTURE_ENCODE_WGSL`), `src/runtime_captures.rs`
(`encode_pipeline`, `encode_targets`, `record_encode`, `gpu_bc6h_encode`, `SlotWrite`),
`src/feature.rs` (where a slot's write is chosen), `src/settings.rs`, `src/bench.rs`
(`measure_captures`), `tests/runtime_captures.rs`; `euc_asset_pipeline/src/texture.rs`
(`bc6h_encode_block`, `bc6h_two_region`, `RegionLine`, `bc6h_two_region_fit`,
`bc6h_quantize_bits`, `bc6h_quantize_ends`, `bc6h_two_region_refit`); `euc_asset_format/src/bc.rs`
(`BC6H_MODES`, `BC6H_PARTITIONS`, `BC6H_ANCHORS`, `BC6H_WEIGHTS3`, `bc6h_unquantize_bits`,
`bc6h_interpolate`, `bc6h_pack_block`).

**Change.**
- WGSL (`src/shaders.rs`): `CAPTURE_ENCODE_WGSL` keeps LGT-32's mode 11 search as it is, then,
  behind a constant `ENC_TWO_REGION` the pipeline's source sets, runs `bc6h_two_region` step for
  step: every partition scored from each region's sums in the CPU's order of additions (the
  power iteration, the line's extent, its squared distance and the 7-step spread), the best two
  (the lower partition on equal scores) fitted in the ten modes only when the best score is
  below mode 11's error (converted from 64 bits to f32 with round-to-nearest-even in
  integers), quantised at each mode's base precision within its deltas, two least-squares
  refits, the anchors' swaps, two rounds of nudges, and the mode's bit layout packed from tables.
  Integers wherever WGSL leaves floats loose: quantisation's round-half-away, every palette and
  error (64-bit sums as two words), the first of equal errors, the u64 to f32 conversion. The
  power iteration, the score and the least squares keep the CPU's float steps in its order, as
  LGT-32's mode 11 path does. The mode tables in the WGSL (layout runs, precisions, partitions,
  anchors) are checked against `euc_asset_format`'s by a unit test, so they cannot drift.
- `euc_lighting::runtime_captures`: the encode pipeline is made from the source with
  `ENC_TWO_REGION` true or false: two variants of one shader, each made the first time a capture
  needs it, so the mode 11 variant compiles to exactly LGT-32's work. `SlotWrite::Bc6h` carries
  which; the timer's pass name stays `lighting.capture_encode` (LGT-31's bench row times either).
  `gpu_bc6h_encode` gains the same choice.
- `euc_lighting::feature`: a BC6H slot write (run-time render or relight) takes
  `r.gi.capture_bc6h_two_region`.
- Settings: `r.gi.capture_bc6h_two_region`.
- **PSO.** `lighting.capture_encode` changes: a new shader (the two-region variant, labelled
  `lighting.capture_encode_two_region`) beside the mode 11 one, the same layout (record, half
  texture, block buffer). The mode 11 variant's WGSL changes too (the constant and the dead
  branch), so its shader hash moves although its work does not. No other shader, binding,
  block or material changes: no material hash changes.

**API.**

```rust
// euc_lighting (hidden, for tests)
#[doc(hidden)]
pub fn gpu_bc6h_encode(device: &Device, shaders: &ShaderLibrary, width: u32, height: u32,
    texels: &[[f32; 3]], two_region: bool) -> Result<Vec<[u8; 16]>, RenderError>;
// euc_lighting::settings
pub const CAPTURE_BC6H_TWO_REGION: &str = "r.gi.capture_bc6h_two_region";
```

**Steps.**
1. The WGSL tables and helpers (the modes' runs and precisions, partitions, anchors, the 3-bit
   palette, quantisation at any precision, the packer), checked against `euc_asset_format`'s.
2. The score, the fits, the refits and the nudges, and `gpu_bc6h_encode(.., true)` held to
   `bc6h_encode_block` on LGT-32's test blocks and on blocks that go two-region.
3. The setting, the two pipeline variants, the slot path and the relight; the painted capture
   and the rendered slot measured; the GPU cost of both variants on lavapipe.

**Tests.**
- `euc_lighting` unit: `capture_encode_tables_match_the_format` (the WGSL's tables against
  `BC6H_MODES`, `BC6H_PARTITIONS` and `BC6H_ANCHORS`); settings parse.
- `euc_lighting` GPU (`tests/runtime_captures.rs`): `painted_capture_on_the_gpu_keeps_both_hues`
  (LGT-25's painted capture, every mip encoded by `gpu_bc6h_encode` both ways: against the
  halves, the two-region worst within LGT-33's bound for the cook and below mode 11's);
  `gpu_bc6h_matches_the_cpu_encoder` runs
  both variants (mode 11 against `bc6h_encode_block_mode11`, two-region against
  `bc6h_encode_block`) with LGT-32's test: the share bit for bit stated (at least 90%), every
  block's error within 1.05 × the CPU block's + 48, the total within 1% + 48;
  `gpu_two_region_blocks_are_the_cooks` (blocks built to go two-region: two hues a block, edges,
  saturated small mips: most blocks written two-region, the same share-and-tolerance test);
  `gpu_bc6h_encode_is_deterministic` (the same texels twice, the same bytes);
  `bc6h_slot_is_the_cpu_encoding_of_the_halves` (the rendered slot against `bc6h_encode_block`
  with the key on, `bc6h_encode_block_mode11` with it off).
- `euc_lighting` bench (ignored): `measure_capture_encode_two_region` (the encode pass's GPU time
  for one 128² capture with the key off and on, through the timer, recorded in Built).

**Settings.** Live: `r.gi.capture_bc6h_two_region` (toggle; the default is chosen in Built from
the measured cost).

**Done when.** `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** The changed pipeline (listed above, PSO change); the share and tolerance on lavapipe
only; the cost on lavapipe and the default; the GPU time on a reference GPU (a Person check).

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Reflections", "Baked
fallback").

**Built.** As above, with these results and choices:
- **The cook's search, on the GPU.** `CAPTURE_ENCODE_WGSL` runs `bc6h_encode_block`'s
  two-region search after LGT-32's mode 11 search, step for step: each of the 32 partitions
  scored by a line through each region, from the region's sums in the CPU's order of additions
  (eight power iterations, the extent along the axis, the squared distance off it, the 7-step
  spread × (31/64)²); the best two (the lower partition on equal scores, as the CPU's stable
  sort) fitted only when the best score is below mode 11's error; each of the ten modes
  quantised at its base precision within its deltas, two least-squares refits while they help,
  the anchors' swaps and the delta check; two rounds of ±1 and ±2 nudges on the best; the block
  written when its error is below mode 11's (mode 11 on ties). Integers wherever WGSL leaves
  floats loose: quantisation's round-half-away (the 2^(bits−16) scale is exact), every palette
  and error, 64-bit error sums as two words, the first of equal errors, and mode 11's 64-bit
  error converted to f32 with round-to-nearest-even, as Rust's `as f32`. The power iteration,
  the score and the least squares keep the CPU's float steps in its order, as LGT-32's do.
- **Tables from the format.** The ten modes' bit runs, precisions, partitions and anchors are
  WGSL constants; `capture_encode_tables_match_the_format` regenerates them from
  `euc_asset_format`'s `BC6H_MODES`, `BC6H_PARTITIONS` and `BC6H_ANCHORS` and fails if the
  shader's differ (the failure prints the tables to paste).
- **Bit for bit on lavapipe, both ways:** LGT-32's 2,304 test blocks (1,313 of them
  two-region) against `bc6h_encode_block`, and against `bc6h_encode_block_mode11` with the key
  off; 576 of 576 two-hue blocks (every one two-region, with 12.8% of mode 11's error); every
  mip of LGT-25's painted capture (495 of 510 blocks two-region); and the rendered capture's slot,
  2,046 of 2,046 blocks with the key on (91 two-region) and off. The tolerance for other GPUs is
  LGT-32's: at least 90% of blocks bit for bit, every block's error within 1.05 × the CPU
  block's + 48, the total within 1% + 48. The same texels give the same bytes run after run
  (`gpu_bc6h_encode_is_deterministic`).
- **Quality.** LGT-25's painted capture, encoded on the GPU, against its halves: mean 1.07% and
  worst 15.3% of a channel with the two-region modes, against mode 11's 1.57% and 34.2%; the
  same as the baked capture's (LGT-33), so run-time and baked captures share one error model
  again.
- **Cost** (lavapipe, this container, `measure_capture_encode_two_region`: LGT-31's 128²
  run-time capture in the High city, 8,190 blocks, the encode pass's timestamps, median of 15
  frames): **41.3 ms with mode 11 only, 210.2 ms with the two-region modes, 5.1×** (5.6× before
  the shortcut below), in line with the CPU's 4 to 5×. The score runs on every block that mode
  11 does not fit exactly; the fits only where the score wins. A block mode 11 fits exactly
  skips the search: every score is at least 0, so the CPU's own rule never fits it.
- **Two pipelines, not a branch.** The key picks one of two variants of one shader
  (`capture_encode_wgsl(two_region)` sets `ENC_TWO_REGION`), each made the first time a capture
  needs it, so with the key off the compiler drops the search and the encoder does exactly
  LGT-32's work (the off run above is LGT-32's cost). A uniform flag would have kept one
  pipeline but paid the two-region path's registers on every block.
- **Default: on at High and Ultra, off at Low and Medium.** The encode runs once a capture
  render or relight, in the frame of its last face, so its cost is a spike in one frame rather
  than a steady load; at High and Ultra the hue it keeps is visible in rough reflections and the
  GPUs have the headroom; Low and Medium keep LGT-32's cost until the reference GPU's numbers say
  the spike is small enough (Person check below). A game turns it on or off with
  `r.gi.capture_bc6h_two_region`; every reader decodes both, so a pool can hold blocks of either.
- **Relit captures** (LGT-31) take the same key: their encode is the same pass.
  `relit_slot_matches_the_cpu_relight` (`euc_lighting_bake`) now holds a BC6H relit slot at
  High to `bc6h_encode_block` of the CPU twin: 282 of 510 blocks bit for bit (the others are
  blocks of other halves, where the GPU's sum of the terms rounds to the next half, as LGT-31
  found), and the slot's error against the twin is the cook encoding's (worst 0.2141, mean
  0.0123), where mode 11's was a worst of 0.3738.
- **PSO change.** **`lighting.capture_encode`'s shader changes** (the constant and the
  dead branch: its hash moves, its work does not), and **one new compute pipeline,
  `lighting.capture_encode_two_region`**, with the same layout (a uniform record, a half
  2D-array texture, a read-write storage buffer) in the same pass. No other shader, binding or
  block changes. **No material hash changes:** materials and their PSO manifest are
  `euc_materials`', which neither reads nor hashes `euc_lighting`'s compute shaders.
- **Settings.** Live: `r.gi.capture_bc6h_two_region` (on; Low and Medium off).

Provisional on: LGT-33 and LGT-31 (done), whose CPU search this matches and whose bench rows
measure the encode; LGT-32 (done), the encoder and slot path it extends.

Still open:
- The encode's GPU time on real hardware: LGT-31's `bench_capture_encode` row times whichever
  variant the tier picks; `measure_capture_encode_two_region` prints both on any adapter.
- A cheaper score with the same bytes (APIPE-39's kind: a floor on each partition's estimate
  so most partitions are passed over) would cut the 5× on both CPU and GPU; not attempted here,
  as the floors must bound the f32 estimate as computed, on every GPU.
- Person check (delegated, Decision Maker, 2026-12-08): approved, reviews/done-sweep/batch39-ruling-a.md Q4. Person check: the PSO change above (one changed and one new compute pipeline).
- (Delegated, Decision Maker, 2026-12-08: the default decided, reviews/done-sweep/batch39-ruling-a.md P4; carried to VER-20, batch39-ruling-a.md P2.) Person check: measure `measure_capture_encode_two_region` (or `bench_capture_encode` at each
  tier) on the reference GPU and confirm the default (on at High and Ultra only).
- (Carried to VER-23, batch39-ruling-a.md P1.) Person check: bit-exactness and the tolerance were measured on lavapipe only; a run of
  `runtime_captures.rs` on real GPU hardware.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-a.md` row 4; record `reviews/done-sweep/LGT-34.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`. Carried to VER-20 and VER-23: see its Person-check lines.

### LGT-25 BC6H reflection captures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-17, LGT-20 | done |

**Scope (outline, as filed).** Lift LGT-17's limits for large worlds: per-froxel capture lists
built in the light-assignment pass, so a pixel reads the captures over it rather than the view's
nearest 16; BC6H capture mips through the texture cook's encoder (a quarter of the memory); a
distance-based roughness correction for rough lobes read at a far box wall; capture placement
and baking from cooked world-partition cells (with LGT-22's bake scenes) so a cell streams its
captures in with its content. Filed by LGT-17.

**Split, by value.** The outline holds four independent parts. In order of value:
1. **BC6H capture mips (this WP).** It changes the cooked format, so it goes first, before
   captures are cooked in volume and every one of them must be cooked again. It is the part every
   game and tier gets: a resident 128² capture falls from 1.05 MB (`Rgba16Float`) to 128 KiB
   on the GPU, and its cooked bytes and the CPU copy the handle keeps from 768 KiB to 128 KiB,
   so a low tier keeps the same captures in an eighth of the memory, or eight times the
   captures in the same memory, and a large world's placed captures cost a sixth of the RAM.
2. **Per-froxel capture lists (LGT-26).** Correctness at scale: a far room past the view's
   nearest `r.gi.captures_per_view` captures falls back to the probes today. It touches the
   light-assignment pass, the resolve and the forward contract, and its cost has to be
   measured on a real GPU.
3. **Captures placed and streamed from cooked cells (LGT-27).** Needs LGT-22's bake scenes
   from cooked content (todo) to bake from a real cell; it uses world partition's public API
   (a `CellPayloadKind`) to place a cell's captures as it activates.
4. **Roughness correction at the box wall (LGT-28).** A quality refinement of rough lobes
   read far from the capture; small, and it changes LGT-17's goldens, so it is measured on its
   own.

**Goal.** A baked reflection capture is stored, kept in memory and kept resident on the GPU as
BC6H, encoded at bake time by the texture cook's encoder (`euc_asset_pipeline::
bc6h_encode_block`, as LGT-20's lightmaps are) and uploaded as it is, so a capture slot costs an
eighth of LGT-17's `Rgba16Float` slot; a GPU without BC support decodes on the CPU at upload, as
`euc_renderer::upload_cooked_texture` does. The CPU twin reads the decoded blocks, so it matches
the GPU's read as closely as it matched the halves.

**Read first.** Module spec: "Reflections", "Baked fallback", "Data formats and schemas" (baked
GI), invariant 1 (bakes are deterministic). LGT-17's work package and Built paragraph (above),
LGT-20's (BC6H lightmaps through the texture cook's encoder). Code: `euc_lighting/src/
captures.rs` (`ReflectionCapture`, `MRCP`), `feature.rs` (`view_captures`, `CaptureArray`),
`tests/captures.rs`; `euc_lighting_bake/src/capture.rs` and `src/lightmap.rs` (how LGT-20
encodes its blocks); `euc_asset_pipeline/src/texture.rs` (`bc6h_encode_block`, mode 11, the same
texels always the same bytes); `euc_asset_format/src/bc.rs` (`bc6h_decode_block`);
`euc_renderer/src/texture.rs` (the BC fallback); `euc_rhi` `DeviceCaps::texture_compression_bc`
and `DeviceDesc::compressed_textures`.

**Change.**
- `euc_lighting`: `src/captures.rs`: `CaptureEncoding` (`Half`, `Bc6h`); `ReflectionCapture`
  keeps its texels private and compact (RGB halves, or BC6H blocks) behind accessors
  (`encoding`, `texel`, `level`, `rgba16f`, `bc6h`); `ReflectionCapture::from_bc6h`;
  `block_texels` (a 4×4 block of a level, as the encoder takes it); `MRCP` v2 (an encoding
  byte, then halves or blocks); `capture_slot_bytes`. `src/feature.rs`: one encoding per handle
  as there is one face size; the cube array is `Bc6hRgbUfloat` when the captures are BC6H and
  the device has BC, else `Rgba16Float` with the blocks decoded at upload; the array is made
  again when the format changes. `Cargo.toml`: dev-dependency `euc_asset_pipeline` without
  default features (the GPU tests encode as the bake does; dev-dependencies are not layered).
- `euc_lighting_bake`: `src/capture.rs`: `CaptureBakeSettings::encoding` (default `Bc6h`),
  `MBKC` v2 (one more byte), the step's version 2; the blocks are encoded in the cook step
  through `CookCtx::par_map` and joined in order.
- No renderer, material or shader change: the binding (filterable float cube array, 18) and
  WGSL are unchanged, so **no PSO and no material hash changes**. The capture array texture's
  format changes, which is a resource, not a pipeline.

**API.**

```rust
// euc_lighting::captures
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureEncoding { Half, Bc6h }
impl ReflectionCapture {
    pub fn from_levels(desc: CaptureDesc, levels: Vec<Vec<[f32; 3]>>) -> Result<Self, LightingError>; // Half
    pub fn from_bc6h(desc: CaptureDesc, blocks: Vec<Vec<u8>>) -> Result<Self, LightingError>;
    pub fn encoding(&self) -> CaptureEncoding;
    pub fn texel(&self, mip: u32, index: usize) -> [f32; 3];      // as the GPU reads it
    pub fn level(&self, mip: u32) -> Vec<[f32; 3]>;
    pub fn rgba16f(&self, mip: u32) -> Vec<u8>;                     // decoded for BC6H
    pub fn bc6h(&self, mip: u32) -> Option<&[u8]>;
    pub fn to_bytes(&self) -> Vec<u8>;                              // `MRCP` v2
}
pub fn block_texels(level: &[[f32; 3]], size: u32, block: usize) -> [[f32; 3]; 16];
pub fn capture_slot_bytes(face_size: u32, encoding: CaptureEncoding) -> u64;
// euc_lighting_bake
pub struct CaptureBakeSettings { /* as LGT-17's */ pub encoding: CaptureEncoding }
```

**Steps.**
1. Format. `MRCP` v2: v1's header, an encoding byte (0 halves, 1 BC6H), then every mip:
   RGB halves texel by texel, or BC6H blocks face by face, blocks row-major in each face (the
   last mip, 4 texels across, is one block a face). v1 is refused (it was never cooked outside
   review, and the step version changes every cache key).
2. Bake. The prefilter's mips, at full precision, go to `bc6h_encode_block` four by four through
   `CookCtx::par_map`; the in-thread bake does the same in order, so the bytes are the cook's.
3. Run time. `set_reflection_capture` refuses a capture whose encoding differs from the placed
   ones. `view_captures` picks the array format from the first picked capture and the device's
   caps, makes the array again (and empties the residency) when it changes, and uploads blocks
   as they are, or `rgba16f` decoded.

**Tests.**
- `euc_lighting` unit: `bc6h_capture_round_trips_through_bytes`;
  `bc6h_texels_are_the_decoded_blocks` (`texel`, `level` and `rgba16f` agree with
  `bc6h_decode_block`); `bc6h_capture_is_close_to_the_halves` (a painted environment: mean and
  worst relative error over every mip, stated); `bad_blocks_are_refused`; `slot_bytes`.
- `euc_lighting` GPU (`tests/captures.rs`): `bc6h_captures_match_the_cpu_twin` (LGT-17's twin
  test with the capture encoded: the same tolerances); `bc6h_captures_decode_without_bc` (a
  device made without compressed textures: the same image as with BC within the twin's
  tolerance); the golden `bc6h_ssr_falls_back_to_the_capture_offscreen` (LGT-17's off-screen
  scene with the capture encoded: FLIP against the path-traced reference within LGT-17's bound
  0.093, and within 0.005 of the half capture's); `mixed_encodings_are_refused`.
- `euc_lighting_bake`: `capture_bake_is_deterministic` and the cache test cover BC6H (the
  default); `half_and_bc6h_bakes_agree` (the same bake both ways: blocks within the encoder's
  error of the halves).

**Settings.** None. The encoding is a bake setting (`CaptureBakeSettings::encoding`), not a
run-time key; `r.gi.capture_slots`' defaults are not changed here (a Person check).

**Done when.** `cargo test -p euc_lighting -p euc_lighting_bake` and `cargo run -p xtask -- ci`
pass.

**Review.** The `MRCP` and `MBKC` versions and the step version change: every capture cooked
before is cooked again (none is outside tests). No PSO, layout, WGSL or material hash change.
The bake stays deterministic.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Reflections", "Baked
fallback").

**Built (review).** As above, with these results and choices:
- **Split by value.** The outline's four parts are independent; this WP builds the first (BC6H)
  and files the others as P4 outlines: per-froxel capture lists (LGT-26), captures placed and
  streamed from cooked cells through world partition's public API (LGT-27, after LGT-22), and
  the roughness correction at the box wall (LGT-28). BC6H goes first because it changes the
  cooked format (better before captures are cooked in volume), every tier gets it, and it needs
  no new binding or shader change.
- **BC6H through the texture cook's encoder.** The bake encodes each mip's 4×4 blocks with
  `euc_asset_pipeline::bc6h_encode_block` from the prefilter's full-precision texels, through
  `CookCtx::par_map` joined in order (the in-thread bake encodes in the same order), so the bytes
  are the same on one or four workers and under the double-cook
  (`capture_bake_is_deterministic`). Faces are encoded apart; every mip is whole blocks (the
  last is 4 texels across, one block a face). `CaptureBakeSettings::encoding` keeps halves
  available (`MBKC` v2); the step is version 2.
- **Memory.** A 128² capture slot is 131,040 bytes on the GPU (was 1,048,320 as
  `Rgba16Float`), `capture_slot_bytes`; the cooked `MRCP` v2 bytes and the copy a handle keeps
  are about 128 KiB (were 768 KiB of halves, and LGT-17 kept them as f32 in memory, 1.5 MiB).
  `ReflectionCapture` now keeps its texels compact and private, behind `texel`, `level`,
  `rgba16f` and `bc6h`; the CPU twin decodes blocks as it reads.
- **Run time.** One encoding per handle, as there is one face size (another is
  `LightingError::BadCapture`). The slot array is `Bc6hRgbUfloat` when the captures are BC6H
  and the device has BC (`DeviceCaps::texture_compression_bc`), and the blocks go up as they
  are; otherwise `Rgba16Float`, decoded at upload, as `upload_cooked_texture` does. The array
  is made again (residency emptied) when its format changes.
- **No PSO or material hash change.** Binding 18 stays a filterable float cube array, which
  BC6H unsigned is; no layout, WGSL or forward-contract change; only the texture's format.
- **Encoder error.** The cook's encoder writes mode 11 only (one colour line a block). Against
  the halves: a baked room, mean 0.53% and worst 16.4% of a channel
  (`half_and_bc6h_bakes_agree`); a strongly coloured painted environment, mean 1.6% and worst
  34% (`bc6h_capture_is_close_to_the_halves`). The worst are in the last mips, where one block
  covers a face and a saturated face loses some of its weakest channel. Bounds are the measured
  values × 1.3.
- **GPU tests (lavapipe, which has BC).** `bc6h_captures_match_the_cpu_twin`: 14,080 floor
  pixels, mean 0.20% and worst 6.85% at cube-face edges (halves: 0.12% and 3.8%), bound 0.09;
  on a device made without compressed textures the image is the same, bit for bit as measured
  (bound 2e-3 for other GPUs' filtering). The golden (`ssr_falls_back_to_the_capture_offscreen`,
  LGT-17's scene and reference, the capture as BC6H beside the halves): full FLIP 0.0715 and ROI
  0.1052, the same as the halves to four places, within LGT-17's bound 0.093.
  `residency_is_bounded_by_the_slots` also checks mixed encodings are refused.
- **Settings.** None. The encoding is a bake setting, not a run-time key.

Provisional on: LGT-17 (review), whose format, slots and goldens this builds on; LGT-20
(review), whose use of the texture cook's encoders this follows; APIPE-21 (done), the encoder.

Still open:
- The encoder's mode 11 shifts hue in strongly coloured blocks (above). A two-region BC6H
  encoder (modes 1 to 10) in the texture cook would help lightmaps too; it is the asset
  pipeline's, and would change LGT-20's bytes.
- Run-time captures (LGT-24) write slots on the GPU: with BC6H slots they need a GPU BC6H
  encode into the slot, or a handle of halves.
- LGT-26, LGT-27 and LGT-28 are filed as outlines above.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch28-ruling.md P22. `r.gi.capture_slots`' defaults (8/16/32/64) are unchanged; at an eighth of the
  memory a tier could keep more. Raising them is a budget decision.
- Person check (delegated, Decision Maker, 2026-11-28): approved as measured, the real GPU run carried to VER-20, reviews/done-sweep/batch28-ruling.md P23. The twin's worst bound for BC6H (0.09, at cube-face edges) and the encoder
  error bounds, measured on lavapipe and the CPU; a run on real GPU hardware.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P24. `euc_lighting` gains `euc_asset_pipeline` (no default features) as a
  dev-dependency for its GPU tests; dev-dependencies are not layered, and no normal edge changes.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-LGT-25.md`); P22 to P24 met or approved; carry: the BC6H twin bound on real GPU hardware to VER-20; record `reviews/done-sweep/LGT-25.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### LGT-26 Per-froxel reflection capture lists

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-25, LGT-17, LGT-28 | done |

**Scope (outline, as filed).** A pixel reads the captures whose boxes cover it, not the view's
nearest `r.gi.captures_per_view`: the light-assignment pass bins capture boxes into the froxel
grid beside the lights (a capture index range per froxel, a fixed per-froxel cap, smallest box
first), the resolve, SSR's fallback and the forward contract walk the froxel's list, and the
per-view block becomes the resident set the lists index. Residency picks by screen coverage
rather than distance to the camera. Constraints: the visbuffer cull already uses storage
binding 17, so no new storage buffer goes there; any forward-contract binding change is a PSO
change listed in the PR; goldens against LGT-17's reference, and a scene with more rooms than
`r.gi.captures_per_view` whose far rooms read their own capture. Cost measured on the reference
GPU. Filed by LGT-25 (the outline's first part).

**Goal.** A shaded point reads the reflection captures whose boxes can cover it, found through
its froxel, instead of walking every capture the view picked: the view's block grows from 16
captures to a resident set of up to 64, picked by how much of the screen each covers, and the
froxel light-assignment pass marks, per froxel, which of them its box overlaps. The walk in the
resolve, SSR's fallback and the forward contract visits only the marked captures, smallest box
first as before, so a far room reads its own capture whatever the number of rooms in view, and
a pixel's cost follows the captures over it, not the view's count. No new buffer or binding
anywhere; the image of LGT-17's scenes is unchanged.

**Read first.** Module spec: "Reflections", "Clustered lighting", invariant 1. LGT-17's work
package and Built paragraph (the block, the blend, the residency, the goldens), LGT-25's (BC6H
slots), LGT-28's (the corrected lookup). Code: `euc_lighting/src/cluster.rs` (`ClusterView`,
`froxel_box`, `assign_lights`, the CPU oracle of `build_clusters`), `src/shaders.rs`
(`CLUSTER_WGSL`'s `build_clusters`, `froxel_of`, `SPECULAR_AMBIENT_WGSL`'s `ambient_specular`,
the SSR and resolve groups), `src/feature.rs` (the froxel buffers and their sizes,
`view_captures`, the `lighting.clusters` pass and its layout, the froxel readback),
`src/captures.rs` (`select_view_captures`, `CaptureResidency`, `capture_specular`),
`euc_renderer/src/captures.rs` (`CaptureBlock`, `GpuCapture`, the twin),
`euc_renderer/src/shaders.rs` (`CAPTURE_WGSL`, `fwd_froxel`, `fwd_specular_radiance`),
`euc_renderer/src/forward_light.rs` (the contract's froxel names), `tests/captures.rs`.

**Change.**
- **Where the lists live (no new buffer).** The froxel grid (`forward.froxel_grid`, `(first,
  count)` a froxel) is unchanged. The light-index buffer (`forward.froxel_lights`) grows by two
  words a froxel after its light capacity: froxel `f`'s capture mask is the two words at
  `base + 2f`, bit `i` set when capture `i` of the view's block may cover the froxel. `base`
  (the light capacity) and the froxel maths travel in the capture block's header, so the
  lighting passes and the forward contract read the lists with the bindings they have. A
  64-bit mask a froxel costs 8 bytes a froxel whatever the scene, cannot overflow, needs no
  count or sort (the block is already smallest box first, so bit order is blend order), and
  needs no per-froxel cap. Light readers are untouched: they never read past their counts.
  The visbuffer cull is not involved; SSR's pass gains no storage buffer either: it binds the
  index buffer it lacked (read-only, one storage buffer: three a stage in all).
- `euc_renderer`: `src/captures.rs`: `MAX_VIEW_CAPTURES` 16 → 64; `CaptureBlock` gains
  `lists: Option<CaptureLists>` (the mask base and the froxel maths), packed into a 48-byte
  header (`counts`, `froxels`, `froxel_maths`), so the block is 48 + 64 × 96 = 6,192 bytes (was
  1,552); flag `CAPTURE_FLAG_FROXEL_LISTS`; `CaptureBlock::specular_masked` (the walk over a
  mask; `specular` is it with every bit); `CaptureLists::froxel` (a view-space point's froxel,
  the twin of `refl_froxel`). `src/shaders.rs`: `CAPTURE_WGSL`: the header, the 64-capture
  array, `REFL_FROXEL_LISTS`, `refl_froxel` (a view-space point's froxel from the block's
  maths); `fwd_specular_radiance` reads its mask from `fwd_froxel_lights` when the flag is set
  and walks the set bits (`countTrailingZeros`), else every capture as before.
  `src/forward_light.rs`: `FORWARD_FROXEL_LIGHTS`' doc gives the mask tail.
- `euc_lighting`: `src/cluster.rs`: `ClusterView::capture_froxel_box` (the froxel's box padded
  by a pixel and 0.1% of depth, so a jittered or rounded point never lands in a froxel whose
  box misses its capture), `obb_touches_box` (separating axes: the box's three and the
  capture's three, conservative), `assign_captures` (the CPU oracle of the masks),
  `ClusterView::capture_lists`. `src/shaders.rs`: `build_clusters` reads the view's capture block
  (a uniform at binding 5 of its group) and writes each froxel's mask; `ambient_specular` walks
  the froxel's mask (`froxel_lights` declared in SSR's group 2 at binding 7).
  `src/captures.rs`: `select_view_captures` ranks by screen coverage (`(radius / distance)²`
  of the box's bounding sphere, a box holding the eye first; boxes wholly outside the view's
  frustum are left out), keeps `r.gi.captures_per_view`, orders smallest box first.
  `src/feature.rs`: the index buffer is sized `capacity + 2 × froxels` words; the cluster
  layout gains the uniform; the block carries the lists when on; SSR's layout gains the
  index buffer; the froxel readback returns the masks. `src/settings.rs`:
  `r.gi.captures_per_view` 1..=64, defaults 8/16/32/64 (the slots);
  `r.gi.capture_froxel_lists` (toggle, on, live).
- **PSO and material hash changes (loud).** `CAPTURE_WGSL` and so `FORWARD_LIGHT_WGSL` change
  text and the `ReflectionCaptures` block size: every pipeline whose module includes either
  compiles a new module (the resolve, SSR, SSGI, the cluster build, translucency's default
  pipelines, materials' translucent and particle modules, VFX's lit particles, the
  environment's fog light pass, anything on the forward contract); every material in the
  translucent and lit particle domains gets a new shader hash. Layout changes: the cluster
  build's group 1 gains a uniform (binding 5); SSR's group 2 gains a read-only storage buffer
  (binding 7). The forward contract's bindings and layouts are unchanged (binding 17's block is
  bigger; its layout entry has no minimum size).

**API.**

```rust
// euc_renderer::captures
pub const MAX_VIEW_CAPTURES: usize = 64;
pub struct CaptureLists {
    /// Word of `forward.froxel_lights` where froxel 0's mask starts (two words a froxel).
    pub mask_base: u32,
    pub grid: [u32; 3],
    pub near_m: f32,
    /// Slices per unit of ln(depth / near) (perspective) or of depth (orthographic).
    pub slice_scale: f32,
    pub tile_px: f32,
}
pub struct CaptureBlock {
    pub captures: Vec<GpuCapture>,
    pub roughness_correction: bool,
    pub lists: Option<CaptureLists>,
}
impl CaptureBlock {
    pub fn specular_masked(&self, p: Vec3, d: Vec3, roughness: f32, fallback: [f32; 3],
        mask: u64, read: impl FnMut(&GpuCapture, Vec3, f32) -> [f32; 3]) -> [f32; 3];
}
// euc_lighting::cluster
pub fn obb_touches_box(centre: Vec3, axes: [Vec3; 3], half: Vec3, lo: Vec3, hi: Vec3) -> bool;
pub fn assign_captures(view: &ClusterView, config: &ClusterConfig, captures: &[GpuCapture])
    -> (ClusterGrid, Vec<u64>);
// euc_lighting::captures
pub fn select_view_captures(captures: &BTreeMap<CaptureId, PlacedCapture>, view: &View,
    origin: WorldPos, max: usize) -> Vec<CaptureId>;
```

**Steps.**
1. Block and twin (`euc_renderer`): the header, 64 captures, `specular_masked`, the WGSL
   block; unit tests for the packing and that a full mask is `specular`.
2. CPU oracle (`euc_lighting::cluster`): padded froxel box, the OBB test, `assign_captures`;
   unit tests: never a miss for a point inside a capture in any froxel it projects to (random
   views, rotated boxes), and a froxel far from a box is not marked.
3. GPU build: `build_clusters` reads the block and writes the masks after the light capacity;
   the index buffer grows; the block's header carries the base and the maths.
4. Readers: `ambient_specular` (resolve, SSR) and `fwd_specular_radiance` walk the mask when the
   flag is set; SSR's group binds the index buffer.
5. Residency by screen coverage; settings; the toggle.
6. Tests, goldens, docs.

**Tests.**
- `euc_renderer` unit: the header packs; `specular_masked` with every bit is `specular`, with
  none is the fallback; `CaptureLists::froxel` matches lighting's slice maths.
- `euc_lighting` unit: `captures_in_a_froxel_never_miss_a_point` (the lights test's shape, for
  rotated capture boxes); `froxels_far_from_a_box_are_not_marked` (with `obb_touches_box`
  cases);
  selection: coverage order, the eye's box first, a box behind the camera left out, the
  setting's range.
- `euc_lighting` GPU (`tests/captures.rs`): `capture_masks_match_the_cpu_oracle` (the masks
  read back equal `assign_captures` bit for bit, or differ only at froxels the padded test is
  within float rounding of); `many_rooms_read_their_own_captures`: 24 rooms in a row (more than
  LGT-17's most a view, 16), each with its own painted capture, the floor's reflections against
  the twin over every room's pixels, and with the lists off and `captures_per_view` 16 the far
  rooms fall back (the case LGT-17 left); LGT-17's twin tests and goldens
  (`captures_match_the_cpu_twin`, `bc6h_…`, `…_uncorrected`,
  `ssr_falls_back_to_the_capture_offscreen` against LGT-17's path-traced reference,
  `rough_floor_reads_the_capture_corrected`, `translucent_surfaces_read_captures`,
  `captures_off_change_nothing`) measured again with the lists on, with their bounds; and in
  `capture_masks_match_the_cpu_oracle`, the same image with the lists off and on where every
  capture fits the block.

**Settings.** Live: `r.gi.capture_froxel_lists` (toggle, on; scope Game, cost Gpu, phase 4).
Changed: `r.gi.captures_per_view` range 1..=64, defaults 8/16/32/64; it is now the resident set
the froxel lists index, not a per-pixel walk.

**Done when.** `cargo test -p euc_renderer -p euc_lighting -p euc_materials -p euc_vfx -p
euc_env_render` and `cargo run -p xtask -- ci` pass.

**Review.** The PSO, layout and material hash changes above are listed in the PR. The bake and
the cooked bytes are unchanged. With the lists off the walk is LGT-17's over the bigger block.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Reflections").

**Built (review).** As above, with these results and choices:
- **Masks after the light indices, not a list.** The outline asked for a capture index range per
  froxel with a cap. A 64-bit mask a froxel does the same job with less: it is 8 bytes a froxel
  whatever the scene, cannot overflow (no counter, no capacity, nothing dropped), needs no
  per-froxel sort (the block is smallest box first, so bit order is blend order) and no cap (a
  pixel's walk is bounded by the captures over its froxel, and stops once they hold it). The
  masks go in the light-index buffer after its light capacity (`forward.froxel_lights`, which
  grows by two words a froxel), so no buffer is added anywhere: the forward contract and the
  resolve already bind it; light readers never read past their counts. The capture block's
  header says where the masks start and carries the froxel maths, so a reader needs nothing
  else. The resident set is capped at 64 captures a view (two mask words): a view that sees
  more keeps the 64 that cover most of it; the rest fall back to the probes (still open).
- **The point's froxel from its position.** `ambient_specular(p, d, r)` and
  `fwd_specular_radiance(p, d, r, sh)` keep their signatures: each projects `p` with the view
  matrix and `proj[0][0]`, `proj[1][1]` (no jitter) to its pixel and slice (`refl_froxel`), the
  same maths the cluster pass builds froxel boxes with. A froxel's box is grown by a pixel across
  and 0.1% of its depth range for the capture test, so TAA's jitter and float rounding cannot put
  a point in a froxel whose mask misses its capture (`captures_in_a_froxel_never_miss_a_point`,
  random views and rotated boxes, perspective and orthographic). No caller changes, so no
  material source changes.
- **The box test.** Separating axes on the froxel box's three and the capture box's three, in
  view space, conservative (the nine edge-pair axes are left out: a few boxes that miss near an
  edge are marked; a mark only costs a weight test). `obb_touches_box` is the CPU twin;
  `assign_captures` the oracle.
- **Residency by screen coverage.** `select_view_captures` keeps the boxes in the view's frustum
  (conservative plane test) with the largest `(radius / distance)²` of their bounding sphere, a
  box holding the eye first, then orders them smallest box first. A box out of view is no longer
  kept (LGT-17 kept the nearest, in view or not): `captures_off_change_nothing` now places one in
  view that holds no surface.
- **Settings.** `r.gi.capture_froxel_lists` (toggle, on, live). `r.gi.captures_per_view` is now
  the resident set, 1 to 64, defaults 8/16/32/64 (the slots; were 4/8/16/16 a pixel's walk).
- **PSO, layout and material hash changes.** `CAPTURE_WGSL` changes text and its
  `ReflectionCaptures` block grows from 1,552 to 6,192 bytes (a 48-byte header, 64 captures);
  `FORWARD_LIGHT_WGSL` includes it and `fwd_specular_radiance` changes. Every pipeline whose
  module includes either compiles a new module: lighting's resolve, SSR, SSGI and the cluster
  build, translucency's default pipelines, materials' translucent and particle modules, VFX's
  lit particles, the environment's fog light pass, anything on the forward contract; every
  material in the translucent and lit particle domains gets a new shader hash. Layouts: the
  cluster build's group 1 gains binding 5 (the capture block, uniform); SSR gets a layout of its
  own (`lighting.ssr`: SSGI's seven plus binding 7, the light-index buffer, read-only storage;
  three storage buffers a stage in that pass). The forward contract's bindings and layouts are
  unchanged. The visbuffer cull is not touched.
- **Results (lavapipe).** Masks read back against the oracle: 0 of 512 froxels differ (36
  marked, 158 bits). `many_rooms_read_their_own_captures`: 24 rooms (6 × 4, every other one
  turned 0.3 rad), 17,760 floor pixels against the twin over all 24: mean 0.006%, worst 0.1%;
  every room's own pixels (161 to 533 a room) show its capture; with the lists off and 16 a view
  (LGT-17's limit) the 8 rooms not kept show the probes (black). Lists off against on: 0 pixels
  differ. LGT-17's, LGT-25's and LGT-28's tests with the lists on: the twin 0.14% mean and 4.1%
  worst (BC6H 0.24% and 7.1%, uncorrected 0.12% and 3.8%), the golden
  `ssr_falls_back_to_the_capture_offscreen` FLIP 0.0715 and ROI 0.1052 (unchanged, bound 0.093),
  `rough_floor_reads_the_capture_corrected` 0.1114 and 0.0841 (unchanged), translucent 2,542 of
  2,542 pixels match the resolve.

Provisional on: LGT-17, LGT-25 and LGT-28 (review), whose block, slots, lookup and goldens this
builds on.

Still open:
- At most 64 captures a view. A view over more (a city block of rooms seen from above) keeps the
  64 covering most of it. Four mask words (128) would fit the uniform block (12 KiB) if a game
  needs it.
- A froxel's box bounds its frustum piece: far slices are long and wide, so they mark captures
  their piece only nears. The cost is a weight test a mark.
- Cost not measured on the reference GPU: the cluster pass now tests up to 64 boxes a froxel
  (the lights' loop runs beside it), and each shaded point projects itself once more.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P27. The PSO, layout and material hash changes above, with the renderer owner, and
  the bigger capture block (6,192 bytes) in the forward contract.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch28-ruling.md P28. `r.gi.captures_per_view`'s new meaning, range and defaults (8/16/32/64, equal to
  the slots, so one view can take every slot; a second view in the same frame gets what is
  left, as before).
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch28-ruling.md P28. The cost of the cluster pass and the walk on real GPU hardware.
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-LGT-26.md`); P27 and P28 approved or met; carry: the cluster pass and walk timed on the reference GPU to VER-20; record `reviews/done-sweep/LGT-26.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### LGT-27 Reflection captures placed and streamed from cooked cells

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-25, LGT-22 | done |

**Scope (outline, as filed).** A level's captures are authored as cell content: the world cook
bakes each with `euc.lighting.capture_bake` over LGT-22's bake scene of its cell (and the
neighbours its box reaches), stores the `MRCP` bytes as a cell payload, and world partition's
public API places them (a `CellPayloadKind` that calls `LightingHandle::set_reflection_capture`
as the cell activates and removes them as it deactivates, keyed by a `CaptureId` from the cell
and the capture's index). A rebake after an edit cooks only the captures whose scene changed.
Gate: cook determinism over a generated cell; a streamed walk keeps residency within
`r.gi.capture_slots`. Filed by LGT-25 (the outline's fourth part).

**Goal.** A game whose world is baked by LGT-22 streams its reflection captures with its cells:
the captures authored in a cell's `static_lighting` payload are baked by the world cook, each
over a scene of the content its box reaches, written as cell payloads, and placed in lighting
as the view comes near them; at most `r.gi.capture_slots` are held at once, the nearest the
view, and relit captures (LGT-31) read from disk only the sun terms of the time keys LGT-36's
pair names. A rebake after an edit traces again only the captures whose scene the edit changed.
A game that places its captures by hand, or streams none, works exactly as today.

**Read first.** Module spec: "Reflections", "Baked fallback", Implementation status (LGT-17,
LGT-22, LGT-24, LGT-25, LGT-31, LGT-36, LGT-37). In this spec: the Built paragraphs of LGT-17
(`CaptureId`, `set_reflection_capture`, the pool of `r.gi.capture_slots` and its LRU
residency, `select_view_captures`), LGT-22 (`cell_scene`, `CellBaker`, `static_lighting`
captures, steps keyed by scene bytes), LGT-25 (`MRCP` v2, BC6H), LGT-31 (`CaptureTerms`, `MRCP`
v3, `sun_key_shares`, `lighting.capture_relight`, the `relit` map), LGT-36 (`held_key_blend`,
`TimeKeyStats::to_sun`) and LGT-37 (the pattern this follows: `WorldBakedLighting`,
`defer_payload_kind`, `baked_cell_payloads`, reads through the game's `CellIo`, residency during
a swap, its rig test). World partition: WPART-13 (payload kinds) and WPART-32 (a subsystem
reading payloads the cell does not). Code: `euc_lighting` `src/captures.rs`,
`src/feature.rs` (`place_capture`, `relight_captures`, `view_captures`), `src/baked_cells.rs`;
`euc_lighting_bake` `src/cell.rs`, `src/capture.rs`, `src/cell_payloads.rs`;
`euc_world_render` `src/baked_lighting.rs`.

**Decision: a scene a capture.** LGT-22 bakes a cell's captures over the cell's scene (its
content and `r.gi.bake_margin_m` round it), so a box that reaches past the margin misses the
neighbours it reflects, and any edit in the cell's reach traces every capture of the cell again.
Here each capture gets a scene of its own: every static instance's triangles and every static
light, from any cell at any level, within `r.gi.bake_margin_m` of the box (and of the capture's
position), with the scene's origin at the capture's position. The neighbours its box reaches
are in it however far they are from the cell, and the step's key (the scene's bytes) changes
only when content near that capture changes, so a rebake after an edit traces only the captures
whose region it touched. The probe and lightmap scenes are unchanged.

**Decision: payloads.** Captures are big (a 128² BC6H capture is 128 KiB; with LGT-31's terms,
4 + one per sun key times that) and a city cell may hold dozens, of which a view reads a
handful. So, as LGT-37 did for keys, the index is read with the cell and the texels are read
only when wanted:
- `reflection_captures` (`MRCI`, version 1), one per cell with captures, read with the cell:
  the sun keys of the cell's relit captures, and per capture its index in the cell's
  `static_lighting` captures, its description, encoding, whether it has terms, and the assets
  of its parts.
- `reflection_capture` (deferred), one per capture part, each an `MRCP`: the base part (the
  capture and, for a relit capture, its three fixed terms with no sun key: `MRCP` v3 with no
  keys) and, for a relit capture, one part a sun key (that key's term as an `MRCP` v2 of the
  same description).
The run time assembles a capture from its base and the sun terms of the keys it holds
(`assemble_capture`); relit over the keys of LGT-36's pair, it is the full capture relit
(`sun_key_shares` picks those two keys either way), so no reader changes. No step's version or
bytes change (`euc.lighting.capture_bake` stays version 3); the payloads are a pure function of
the cached steps' bytes, the same on any worker count.

**Decision: residency.** The streamer, not lighting, decides which captures are placed:
lighting's handle keeps a CPU copy of every placed capture, so placing every active cell's
captures would hold them all in memory. Each tick it ranks the active cells' captures by the
distance from the view to the box (0 inside, ties by the smaller box, then the id, as LGT-17
orders a blend), a placed or loading capture taking `r.gi.capture_stream_hysteresis_m` off its
distance so a view on a border does not swap two captures back and forth, and wants the first
`r.gi.capture_slots`. A capture no longer wanted is removed at once (its reads cancelled); a
wanted one is placed once its base and its pair's keys are in. So no more than
`r.gi.capture_slots` captures are placed, every placed capture can hold a slot, and the view's
`r.gi.captures_per_view` (at most the slots) come from them. Removal is safe mid-frame: the
feature works on its own copy of the placed set; a slot freed is written for another capture
only by a later queue write (LGT-17's pool, unchanged).

**Decision: keys change without an upload.** When the sun's pair changes, a placed relit capture
reads the new key's term, keeps the keys it has until the pair is in (as LGT-37's cells do),
then swaps its terms with `LightingHandle::set_reflection_capture_terms` (the same capture with
the new pair's terms, which shares the streamer's copy): the capture keeps its generation and slot (no upload of the bake's own mips, which would show the bake's light for a
frame or more while one capture a frame is relit) and its slot is relit with the new terms on
the next relight (`PlacedCapture::terms_generation`). With the sun below the horizon, no key is
wanted and only the fixed terms are held.

**Change.**
- `euc_lighting`: new `src/streamed_captures.rs` (`MRCI`, `split_capture`, `assemble_capture`);
  `src/captures.rs` (`ReflectionCapture::without_terms` and `same_mips`,
  `PlacedCapture::terms_generation`);
  `src/feature.rs` (`set_reflection_capture_terms`; the relit map relights a slot whose terms
  changed); `src/settings.rs`; `src/lib.rs`.
- `euc_lighting_bake`: `src/cell.rs` (`capture_scene`, the gather shared with `cell_scene`;
  `CellBaker` bakes each capture over its own scene); `src/cell_payloads.rs`
  (`capture_payloads`, called by `baked_cell_payloads`); `src/command.rs` (`--payloads` writes
  `.mrci` and `.mrcp`).
- `euc_world_render`: new `src/streamed_captures.rs` (`WorldCaptures`, `streamed_capture_id`).
- Settings in `lighting-gi.settings.ron`. No new crate edge, crate or third-party dependency.

**API.**

```rust
// euc_lighting::streamed_captures
pub const REFLECTION_CAPTURES_NAME: &str = "reflection_captures";
pub const REFLECTION_CAPTURE_NAME: &str = "reflection_capture";
pub struct StreamedCapture {
    pub index: u32, pub desc: CaptureDesc, pub encoding: CaptureEncoding,
    pub relit: bool, pub base_asset: u128, pub key_assets: Vec<u128>,
}
pub struct StreamedCaptures { pub sun_keys: Vec<Vec3>, pub captures: Vec<StreamedCapture> }
// encode/decode/check; `check_part` refuses a part whose description or encoding differ.
pub fn split_capture(c: &ReflectionCapture) -> (ReflectionCapture, Vec<ReflectionCapture>);
pub fn assemble_capture(base: &ReflectionCapture, keys: &[(Vec3, ReflectionCapture)])
    -> Result<ReflectionCapture, LightingError>;

// euc_lighting
impl ReflectionCapture {
    pub fn without_terms(&self) -> ReflectionCapture;
    pub fn same_mips(&self, other: &ReflectionCapture) -> bool; // description and own mips
}
impl LightingHandle {
    /// Replaces a placed baked capture with the same capture under other light terms; its
    /// generation and slot stay, and its slot is relit.
    pub fn set_reflection_capture_terms(&self, id: CaptureId, capture: Arc<ReflectionCapture>)
        -> Result<(), LightingError>;
}

// euc_lighting_bake
pub fn capture_scene<B: AsRef<[u8]>>(manifest: &WorldManifest<B>, content: &dyn BakeContent,
    desc: &CaptureDesc, settings: &CellBakeSettings) -> Result<BakeScene, BakeError>;
pub fn capture_payloads(world: AssetId, bake: &CellBake) -> Result<Vec<CellPayload>, BakeError>;

// euc_world_render::streamed_captures
pub fn streamed_capture_id(cell: CellId, index: u32) -> CaptureId; // top bit set
pub struct WorldCaptures; // Clone: the kind and the client's copy share it
impl WorldCaptures {
    pub fn new() -> Self;
    pub fn register<B>(&self, partition: &mut WorldPartition<B>) -> Result<(), WorldError>;
    /// Once a tick after the partition's update, with the view's position.
    pub fn sync<B>(&self, partition: &WorldPartition<B>, io: &mut dyn CellIo,
                   lighting: &LightingHandle, eye: WorldPos);
    pub fn counters(&self) -> StreamedCaptureCounters;
    pub fn placed(&self) -> Vec<CaptureId>;
    pub fn wanted(&self) -> Vec<CaptureId>;
    pub fn held_keys(&self, id: CaptureId) -> Option<Vec<usize>>;
    pub fn loaded_keys(&self, id: CaptureId) -> Option<Vec<usize>>;
    pub fn capture(&self, id: CaptureId) -> Option<Arc<ReflectionCapture>>;
}
```

**Steps.**
1. `streamed_captures.rs`: the index (version 1, magic and version first, little endian, one
   valid encoding, damage refused without panicking); split and assemble.
2. `cell.rs`: the gather of `cell_scene` shared with `capture_scene`; `CellBaker` bakes each
   capture over its scene.
3. `cell_payloads.rs`: per cell with baked captures an index and each capture's parts, asset
   ids derived from the world's (`reflection_captures/<cell>`,
   `reflection_capture/<cell>/<index>` and `.../<index>/<key>`), in capture then key order.
4. `set_reflection_capture_terms` and the relit map's terms generation.
5. `WorldCaptures`: the kind stages decoded indexes; `sync` ranks, wants, reads (at most
   `r.gi.capture_stream_reads` in flight), places, swaps terms and removes.
6. Settings, docs.

**Tests.**
- `euc_lighting` unit (`streamed_captures.rs`): `the_index_reads_back_and_refuses_damage`,
  `split_then_assemble_is_the_capture` (all keys: the same bytes),
  `the_pairs_terms_relight_as_every_term` (`relit` over the pair's keys equals `relit` over all
  of them for suns between keys).
- `euc_lighting_bake` (`tests/cell_bake.rs`): `a_capture_sees_the_neighbours_its_box_reaches`
  (a box reaching past the margin into the next cell: its scene holds the neighbour's
  triangles, the cell's scene does not); `a_rebake_traces_only_the_captures_an_edit_reaches`
  (two captures in one cell, an edit near one: the other's step is read from the cache).
  `tests/relit_captures.rs` (GPU): `swapped_terms_relight_the_slot` (a capture assembled from
  two keys, then swapped to the next pair with the sun between them: same slot, no upload, the
  slot within a half step of the twin of the new capture).
- `euc_world_render` (`tests/streamed_captures.rs`, a generated world of six 16 m leaf cells in
  a row, each with a capture whose box reaches its neighbours; baked at three keys through a
  scratch cache, written by `baked_cell_payloads` into a `ManifestBuilder` world, streamed
  through `ScriptedIo`): `the_cook_is_the_same_bytes_on_any_worker_count` (1 and 4 workers,
  every payload and the manifest byte for byte); `cook_to_runtime_round_trip` (each placed
  capture assembled from its parts relights as its bake's capture);
  `captures_follow_their_cells` (placed only while their cell is active, removed as it
  deactivates, reads cancelled); `a_walk_stays_within_the_slots` (slots 2, a source walked
  along the row: never more than two placed, always the nearest);
  `only_the_pairs_terms_are_read` (a sun sweep: each placed capture holds at most the pair's
  keys, three during a swap, and its terms swap without a new generation).

**Settings.** New, section "Global illumination" (beside `r.gi.capture_slots`), `live: true`: `r.gi.capture_stream_reads` (capture
parts read at once, 8), `r.gi.capture_stream_hysteresis_m` (metres a placed capture is favoured
by, 2).

**Done when.** `cargo test -p euc_lighting -p euc_lighting_bake -p euc_world_render`,
`cargo run -p xtask -- check-deps`, `check-server`, `check-settings`, `check-plan` and
`cargo run -p xtask -- ci` pass.

**Review.** The scene a capture and its effect on the cache (the capture steps of existing
bakes are keyed by new scenes, so a world baked before this traces its captures once again; no
step version changes); the payload layouts (`MRCI` version 1, parts as `MRCP`); the residency
rule and its two settings; `set_reflection_capture_terms`. No shader, pipeline layout, PSO or
material hash changes.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Reflections", "Baked
fallback").

**Built.** As above. `euc_lighting`: new `src/streamed_captures.rs` (`MRCI` v1,
`StreamedCaptures::check_part`, `split_capture`, `assemble_capture`); `src/captures.rs`
(`ReflectionCapture::without_terms`, `same_mips`, `PlacedCapture::terms_generation`);
`src/feature.rs` (`set_reflection_capture_terms`; the relit map keeps the terms generation a slot
was relit with); `src/settings.rs` (two keys). `euc_lighting_bake`: `src/cell.rs` (`gather`
shared by `cell_scene` and the new `capture_scene`; `CellBaker` bakes each capture over its own
scene); `src/cell_payloads.rs` (`capture_payloads`, `reflection_captures_asset`,
`capture_part_asset`; `baked_cell_payloads` appends them); `src/command.rs` (`--payloads`
writes `.mrci` and `.mrcp`). `euc_world_render`: new `src/streamed_captures.rs`
(`WorldCaptures`, `StreamedCapturesKind`, `streamed_capture_id`). Tests: 3 unit tests in
`streamed_captures.rs` and a fuzz target (`lighting_streamed_captures`) in `euc_lighting`; 2 in
`euc_lighting_bake/tests/cell_bake.rs` and the GPU test `swapped_terms_relight_the_slot` in
`tests/relit_captures.rs`; 5 in `euc_world_render/tests/streamed_captures.rs` (four need no
device; `only_the_pairs_terms_are_read` renders on lavapipe) and a unit test.

Provisional on: LGT-37 (`done`), whose deferred payload kinds, `baked_cell_payloads` and
streaming pattern this follows; through LGT-22's scenes and steps, LGT-31's terms and LGT-36's
pair rule (all `done`). LGT-25 is `done`.

Choices made here, each for the long term of an open-source engine used by small and huge games:

- **A scene a capture, not the cell's** (the decision above). A capture's step is keyed by the
  content within the margin of its own box, so a city cell with dozens of rooms retraces one
  room's capture when one room is edited, not all of them, and a street capture whose box spans
  three cells sees all three. On the test world an edit in a cell four cells away (inside the far
  capture's box) rebaked that capture only: the cell's probes, lightmaps and its other capture
  came from the cache. The cost: content beyond the margin of the box shows the sky, as content
  beyond a cell's margin already did for probes.
- **Parts split by key.** A 128² BC6H capture is 131,040 bytes with every mip; relit at eight
  keys it is twelve such images (1.5 MiB), of which the pair needs six (768 KiB); at thirteen
  keys, 2.1 MiB against 768 KiB. One `reflection_capture` kind for every part (each an `MRCP`, so
  no new texel layout; a base is `MRCP` v3 with no sun key, already a valid capture) and a small
  index read with the cell; the payload count is a capture's keys plus two, which the manifest
  carries at a record each.
- **The streamer decides residency, by distance**, because lighting keeps a CPU copy of every
  placed capture: placing every active cell's captures would hold all of them. The nearest
  `r.gi.capture_slots` (distance to the box, smaller box first on a tie, as LGT-17 orders a
  blend) are placed and the rest removed at once, so no more than the slots are ever placed and
  every placed capture can hold a slot; each view still picks its `r.gi.captures_per_view` among
  them by coverage (LGT-26). A placed capture is favoured by `r.gi.capture_stream_hysteresis_m`
  (2 m) so a view on a border does not swap two captures back and forth. A capture that falls
  out of the nearest goes before the one that replaces it is read, which leaves its region on
  the probes for the few ticks the read takes; holding it would break the bound.
- **Terms swapped in place.** A new placement of the same id would upload the bake's own mips to
  the slot and show the bake's light until the relight reaches it, one capture a frame: on a pair
  change every streamed capture swaps at once. `set_reflection_capture_terms` keeps the
  generation and slot and relights the slot with the new terms; it takes the capture the
  streamer built, so the two share one copy.
- **No sun, no keys.** With the sun below the horizon (or no sun yet) a relit capture is placed
  with its fixed terms only, which is exact: the sun terms' weights are zero.
- **Determinism**: the payloads are a pure function of the cached steps' bytes; the same on 1 and
  4 workers (`the_cook_is_the_same_bytes_on_any_worker_count`). **No cook step's version
  changes**; existing caches miss the capture steps once because the scenes they are keyed by
  are new. The index layout is version 1 (`STREAMED_CAPTURES_VERSION`), with one valid encoding.
- **Eviction is safe mid-frame**: removal goes through `set_reflection_capture(id, None)`, as
  before; the feature builds each view from its own copy of the placed set, and a freed slot is
  written for another capture only by a later queue write.
- **No shader, pipeline layout, PSO or material hash changes**, and no new crate edge
  (`euc_world_render → euc_lighting` is LGT-37's).

Still open:

- The ranking is by distance from one eye; a game with several views (split screen) passes the
  one it wants, or would need a ranking over several eyes.
- Every streamed capture in a handle has one face size and encoding (lighting's rule); a cell
  of another is refused and counted (`StreamedCaptureCounters::refused`). The cook does not
  check it across cells.
- A prefetch of captures just outside the nearest (to hide the read on a swap) is not built; the
  read budget goes nearest first.
- Data layers carry no captures (LGT-22 bakes base content only).
- Decided (delegated, Decision Maker, 2026-12-08), batch44-ruling-b.md B10.
- Decided (delegated, Decision Maker, 2026-12-08), batch44-ruling-b.md B10.
- Decided (delegated, Decision Maker, 2026-12-08), batch44-ruling-b.md B10.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-b.md` B10; record `reviews/done-sweep/LGT-27.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; streamed-capture tests at L5754, L6281, L16291, L16348; LGT-37 done in #952). Every dependency is `done`. Carried to VER-23 (batch44-ruling-b.md B10): capture quality where a box margin cuts off content.

### LGT-28 Roughness correction for captures read at the box wall

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | LGT-17, LGT-25 | done |

**Scope (outline, as filed).** A capture is prefiltered for a lobe seen from its position; a
rough lobe read for a point near the box wall subtends a wider cone of that wall from the
capture than from the point (or a narrower one when the point is farther away). Scale the mip by
the ratio of the distance from the point to where the ray leaves the box to the distance from
the capture to it (the usual distance-based correction, clamped), in `CAPTURE_WGSL` and its CPU
twin. A WGSL change: the materials whose modules include `FORWARD_LIGHT_WGSL` get new hashes,
listed in the PR; LGT-17's goldens are measured again. Filed by LGT-25 (the outline's third
part).

**Goal.** A rough surface reading a reflection capture gets a lobe as wide, on the box wall it
reflects, as its own lobe would be there: the roughness a capture is read at is corrected by the
ratio of the point's distance to the wall to the capture's, in the resolve, SSR's fallback and
the forward contract, with the CPU twin term for term; a live toggle turns it off. Mirrors and
points as far from the wall as the capture are unchanged.

**Read first.** Module spec: "Reflections", invariant 1. LGT-17's work package and Built
paragraph (the blend, the lookup, the twin and the goldens), LGT-25's (BC6H). Code:
`euc_renderer/src/captures.rs` (`GpuCapture::lookup_dir`, `CaptureBlock::specular`, the twin),
`euc_renderer/src/shaders.rs` (`CAPTURE_WGSL`, `fwd_specular_radiance`),
`euc_lighting/src/shaders.rs` (`ambient_specular`), `euc_lighting/src/captures.rs`
(`Prefilter`: mip `m` is GGX for roughness `m / (mips − 1)`, `α = roughness²`;
`capture_specular`), `src/feature.rs` (`view_captures`), `tests/captures.rs`.

**Change.**
- `euc_renderer`: `src/captures.rs`: `CaptureBlock::roughness_correction` (a flag, packed in
  `counts.y`, a word LGT-17 left 0, so the block stays 1,552 bytes); `GpuCapture::lookup`
  (the direction and the corrected mip in one); `capture_roughness` (the correction alone);
  `CaptureBlock::specular` uses them. `src/shaders.rs`: `CAPTURE_WGSL` gains `refl_capture_hit`
  (where the ray leaves the box, and how far along it), `refl_capture_lod`, and the flag
  `REFL_ROUGHNESS_CORRECTION`; `refl_capture_dir` is written on `refl_capture_hit` with the same
  terms; `fwd_specular_radiance` reads the mip from `refl_capture_lod`.
- `euc_lighting`: `src/shaders.rs`: `ambient_specular` reads the mip from `refl_capture_lod`.
  `src/settings.rs`: `r.gi.capture_roughness_correction`. `src/feature.rs`: the view's block
  carries the setting. `src/captures.rs`: `capture_specular` takes the flag.
- No binding, layout or block size change. **WGSL text changes**: `CAPTURE_WGSL` and so
  `FORWARD_LIGHT_WGSL`, so every pipeline whose module includes them gets a new shader (PSO
  cache keys change) and every material module that includes `FORWARD_LIGHT_WGSL` (the
  translucent and lit particle domains) gets a new hash; listed in the PR.

**API.**

```rust
// euc_renderer::captures
pub struct CaptureBlock { pub captures: Vec<GpuCapture>, pub roughness_correction: bool }
impl GpuCapture {
    /// The direction to read the capture in and the mip to read it at.
    pub fn lookup(&self, p: Vec3, d: Vec3, roughness: f32, correct: bool) -> (Vec3, f32);
}
/// `roughness` read from a capture `from_capture` metres from where the ray leaves its box,
/// for a point `from_point` metres from it: `roughness × √(from_point / from_capture)`,
/// clamped to 1.
pub fn capture_roughness(roughness: f32, from_point: f32, from_capture: f32) -> f32;
// euc_lighting::captures
pub fn capture_specular(captures: &[&ReflectionCapture], p: WorldPos, d: Vec3,
    roughness: f32, fallback: [f32; 3], roughness_correction: bool) -> [f32; 3];
```

**Steps.**
1. The correction. The prefilter's lobe at mip `m` is GGX of `α = r²`, `r = m / (mips − 1)`;
   a narrow GGX lobe's width is proportional to `α`. The footprint of the point's lobe on the
   wall is `α · t` wide, `t` the distance from the point to where the ray leaves the box; seen
   from the capture, `‖x − c‖` away, it is a lobe of `α · t / ‖x − c‖`. So the capture is read at
   `r' = min(r · √(t / ‖x − c‖), 1)`, `‖x − c‖` floored at 1 mm. `r = 0` stays 0 (a mirror
   reads mip 0 exactly); a point as far from the wall as the capture reads `r`.
2. WGSL and twin. `refl_capture_hit` returns `x − c` and `t`; `refl_capture_dir` is
   `x − c` (or `d` where it vanishes) as before; `refl_capture_lod` is `r · max_lod` when the
   flag is off (LGT-17's term exactly) and `r' · max_lod` when on. The Rust twin follows term
   for term.
3. Setting. `r.gi.capture_roughness_correction` (toggle, on; live) sets the block's flag.

**Tests.**
- `euc_renderer` unit: `roughness_correction_follows_the_distance_ratio` (the ratio at a
  quarter, one and four; clamped to 1; mirrors unchanged); `correction_off_is_lgt17s_lookup`
  (the flag off gives LGT-17's mip and direction); `block_packs_the_correction_flag`.
- `euc_lighting` GPU (`tests/captures.rs`): `captures_match_the_cpu_twin` and
  `bc6h_captures_match_the_cpu_twin` with the correction on (the twin's tolerances unchanged)
  and `captures_match_the_cpu_twin_uncorrected` with it off; the golden
  `ssr_falls_back_to_the_capture_offscreen` measured again (bound 0.093 kept); a new golden
  `rough_floor_reads_the_capture_corrected`: LGT-17's off-screen scene with a rough floor and
  the capture seen from near panel B, against the path-traced reference of that scene, FLIP
  with the correction on and off over the image and over the reflected panel's region (the
  correction no worse over the image and better over the region, by measured amounts stated);
  `translucent_surfaces_read_captures` (forward and resolve agree with the correction on).
- `euc_lighting` unit: settings parse and toggle the key.

**Settings.** Live: `r.gi.capture_roughness_correction` (toggle, on; scope Game, cost Gpu,
phase 4).

**Done when.** `cargo test -p euc_renderer -p euc_lighting -p euc_lighting_bake -p
euc_materials -p euc_vfx -p euc_env_render` and `cargo run -p xtask -- ci` pass.

**Review.** The WGSL change (shader and material hashes above) is listed in the PR. The bake is
unchanged (no bake bytes change; the correction is applied at read). With the setting off the
lookup is LGT-17's term for term.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Reflections").

**Built (review).** As above, with these results and choices:
- **The correction scales GGX's α, not the roughness.** The capture's mips are GGX lobes of
  `α = r²` (`Prefilter`), and a narrow lobe's width is about `α`, so the lobe the capture
  must be read at is `α · t / ‖x − c‖` and the roughness `r · √(t / ‖x − c‖)`. Scaling `r`
  linearly (a common shortcut) would over-correct; the measured golden is the check. Clamped
  to 1 (the roughest mip) and with `‖x − c‖` at least 1 mm, so a capture on its own wall reads
  its roughest mip there. No lower clamp: a point on the wall it reflects reads mip 0, which is
  right for the box's wall and limited by the capture's texels.
- **A toggle, not always on.** `r.gi.capture_roughness_correction` (on, every tier; scope Game,
  cost Gpu) lets a game or a person compare, and goes in a word of the block LGT-17 left 0
  (`counts.y`), so no binding, layout or block size changes; the cost is one more box exit and
  a square root per capture read. Off, `refl_capture_lod` is LGT-17's `roughness × max_lod`
  and the direction is the same terms, so the image is LGT-17's.
- **One exit, both uses.** `refl_capture_hit` returns where the ray leaves the box and how far
  along it, and both `refl_capture_dir` and `refl_capture_lod` are written on it; the twin
  (`GpuCapture::hit`, `lookup`, `capture_roughness`) follows term for term.
- **PSO and material hash changes (listed loudly).** `CAPTURE_WGSL` changes text, so
  `FORWARD_LIGHT_WGSL` does: every pipeline whose module includes either compiles a new module
  (the resolve, SSGI's and SSR's passes, translucency's default pipelines, materials'
  translucent and particle modules, VFX's lit particles, the environment's fog light pass, and
  anything built on the forward contract), and every material in the translucent and lit
  particle domains gets a new shader hash. No layout, binding, or block size change.
  `capture_specular` gains a `roughness_correction` argument and `CaptureBlock` a
  `roughness_correction` field (API changes inside the engine).
- **Results (lavapipe).** Twin, painted capture on a 0.35-rough floor (14,080 pixels): with the
  correction mean 0.14% and worst 4.1% (bound 6% kept), off 0.12% and 3.8% (LGT-17's), BC6H
  0.24% and 7.1% (LGT-25's bound 9% kept). LGT-17's golden
  (`ssr_falls_back_to_the_capture_offscreen`, a 0.05-rough floor) measures the same: FLIP
  0.0715, ROI 0.1052, bound 0.093 kept. New golden `rough_floor_reads_the_capture_corrected`:
  LGT-17's off-screen scene with a 0.3-rough metal floor, panel B narrowed to a 0.5 m strip and
  the capture (BC6H) seen from 3.5 m up, through the probes path, against the path-traced
  reference of that scene: full FLIP 0.1114 against 0.1393 uncorrected, over the strip's
  reflection and its blur (776 pixels) 0.0841 against 0.3522, the region's luminance error
  15.9% against 62.6%; noise floor 0.0451; bounds 0.145 and 0.110 by POST-03's rule.
- **Bake unchanged.** The correction is applied at read; no bake, format or cook-step version
  changes, and the bake bytes are LGT-25's.

Provisional on: LGT-17 (review) and LGT-25 (review), whose lookup, slots, twin and goldens this
builds on.

Still open:
- The correction assumes the reflected surface lies on the capture's box; a room whose walls
  are far from its box (or objects inside it) gets the ratio of the proxy's distances, as the
  parallax lookup does.
- The ratio uses the mirror direction's exit; a wide lobe spans exits at other distances (a
  corner), which one ratio does not follow.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P25. The PSO and material hash changes above, with the renderer owner.
- Person check (delegated, Decision Maker, 2026-11-28): approved, the real GPU run carried to VER-20, reviews/done-sweep/batch28-ruling.md P26. The new golden's bounds (0.145 full, 0.110 over the reflection) and the twin's
  measurements, on lavapipe only; a run on real GPU hardware.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch28-ruling.md P26. `r.gi.capture_roughness_correction` on at every tier (its cost is one box exit
  and a square root per capture read).
- The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-LGT-28.md`); P25 and P26 approved; carry: the golden on real GPU hardware to VER-20; record `reviews/done-sweep/LGT-28.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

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

### LGT-19 Impostors in lighting's shadow maps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-14, GEOM-26 | done |

**Goal.** Lighting's own shadow maps (the sun's cascades and the spot and point maps, culled on
the CPU) switch a GPU scene instance to its impostor at the distance and with the cross-fade the
instance cull uses everywhere else (GEOM-24 to GEOM-26): past its impostor distance, measured
from the view the maps belong to, an instance casts its impostor's shadow instead of its mesh's,
and inside the `geo.imposter_fade_m` band both cast, split by the same screen door. With no
impostors the maps are what they were, bit for bit.

**Evidence.** GEOM-26's Still open: "Lighting's own shadow maps (cascades, spot and point maps)
cull casters on the CPU and draw every caster's mesh; they never switch to impostors". In the
code: `euc_lighting::shadow::collect_casters` takes every visible casting instance's LOD 0 range
and `build_caster_draws` writes `slot` (LOD 0, no share) for each one in every map's frustum. The
renderer's shadow views (`View::shadow`, culled on the GPU by `euc_geometry::CullingFeature`)
hand far instances to the impostor feature, but nothing samples those views in a lit frame: the
resolve, the forward contract, the lighting volume (LGT-16) and the sun occlusion map's caller
(ENV-06) all read lighting's maps. So in play a far tree that the main view draws as its impostor
casts its full mesh's shadow (LOD 0 at any distance), and the impostor shadows GEOM-22 to GEOM-26
built reach no lit pixel.

**The choice: the same rule on the CPU, not lighting's maps on the GPU cull.** Lighting keeps its
CPU caster path and applies geometry's switch to it:
- The module specs already route lighting's shadows through geometry (lighting "Depends on:
  geometry"; geometry "Used by: lighting-gi (shadow views)"; "to geometry: `CullingPass` must
  accept arbitrary view frusta plus a page mask (VSM pages)"). That GPU path is virtual shadow
  maps' (LGT-06): page marking decides what each page draws, and geometry's cull then runs over
  page frusta. Moving today's cascades and cube faces onto the GPU cull would need the same
  arbitrary-frustum cull and the masked-material grouping (MAT-21) on the GPU, an L of its own,
  and VSM would replace it.
- Lighting already walks every caster on the CPU each frame (`collect_casters`) and tests it
  against every map. The switch is one distance per caster per view, not per map, so it changes
  no cost class; past the distance it removes LOD 0 mesh draws from every map.
- One rule, in one place: geometry gives lighting the switch (which slots have an impostor, from
  what distance, the band) as the culling feature last laid it out, and the impostor feature's
  own depth-only pipeline to draw it with. Lighting reimplements neither.
- Measured from the view the maps belong to, not the frame's first main view as the renderer's
  shadow views do (GEOM-24): lighting builds its maps per view, so with split screen each view's
  shadows match what that view draws.

**Read first.** Module spec: Phase 2 path (cascades, local shadows), Integration points
(geometry). Geometry module spec: Imposters. GEOM-22 to GEOM-26 in
`docs/game-engine/build/rendering/geometry.md` (their Built paragraphs). `euc_lighting`:
`shadow.rs` (`Caster`, `collect_casters`, `group_casters`, `build_caster_draws`), `feature.rs`
(`ShadowJob`, the shadow part of `build_view`, captures). `euc_geometry`: `impostor.rs`
(`Impostors`, the table, `IMPOSTOR_FETCH_SCENE_WGSL`, `fs_impostor_shadow`, `register`,
`prepare`), `instancing.rs` (`InstanceCullData::fade`, `InstanceCulling::slot_bytes`),
`culling.rs` (`CULL_MAIN_WGSL`'s hand-over in shadow views, `BAND_WGSL`). `euc_renderer`:
`draw_entry`, `ScenePipelines::shadow_fade`. MAT-01 and MAT-21 (masked casters).

**Change.**
- `engine/layers.ron`: the peer edge `("euc_lighting", "euc_geometry")`, which both module specs
  name. `euc_lighting/Cargo.toml`: the dependency.
- `euc_geometry/src/impostor.rs`: `CasterSwitch`, `CasterForm`, `ImpostorCasterKit`,
  `Impostors::caster_switch` and `Impostors::caster_kit`; the impostor feature publishes its kit
  each frame; `fs_impostor_shadow`'s bias in a perspective view's texels.
- `euc_geometry/src/instancing.rs`: the switching slots of an `InstanceCulling` table.
- `euc_geometry/src/culling.rs`: the culling feature tells the table its instance culling and
  band.
- `euc_lighting/src/shadow.rs`: casters split into meshes, fading meshes and impostors; the
  impostor draws per map.
- `euc_lighting/src/feature.rs`: `LightingFeature::with_impostors`, the fading pipelines and the
  impostor draws in `ShadowJob`, the counters, depth captures.
- `euc_lighting/tests/impostor_shadows.rs` (new).

**API.**

```rust
// euc_geometry::impostor
/// What a shadow map culled on the CPU draws a GPU scene caster as.
pub enum CasterForm { Mesh, Impostor(ImpostorId), Fading(ImpostorId, u32) }
/// The switch the culling feature last laid out: per slot, its impostor and distance.
#[derive(Clone, Default)]
pub struct CasterSwitch { .. }
impl CasterSwitch {
    pub fn is_empty(&self) -> bool;
    /// `geo.imposter_fade_m` as the culling feature last applied it.
    pub fn band_m(&self) -> f32;
    /// `slot` with its bounds' centre `distance` metres from the camera, with a band of `band_m`
    /// (0: the hard switch): the instance cull's shadow-view rule.
    pub fn form(&self, slot: u32, distance: f32, band_m: f32) -> CasterForm;
}
/// The impostor feature's depth-only pipeline over GPU scene slots, and each impostor's group 2.
#[derive(Clone)]
pub struct ImpostorCasterKit { .. }
impl ImpostorCasterKit {
    pub fn pipeline(&self) -> PipelineHandle;
    /// Group 2 for drawing `impostor` at the draw entries in `entries`.
    pub fn bind_group(&self, impostor: ImpostorId, entries: Buffer) -> Option<BindGroupDesc>;
}
impl Impostors {
    /// The switch the culling feature laid out for `frame`; empty if none prepared it.
    pub fn caster_switch(&self, scene: &GpuScene, frame: u64) -> CasterSwitch;
    /// The kit the impostor feature published for `frame`, if it draws impostor shadows.
    pub fn caster_kit(&self, frame: u64) -> Option<ImpostorCasterKit>;
}

// euc_lighting
impl LightingFeature { pub fn with_impostors(self, impostors: euc_geometry::Impostors) -> Self; }
pub struct LightingStats { /* + */ pub shadow_meshes: u32, pub shadow_impostors: u32,
    pub shadow_fading: u32 }
impl LightingHandle {
    /// One layer of a captured texture (array textures, depth included).
    pub fn read_capture_layer(&self, device: &Device, view: ViewId, name: &str, layer: u32)
        -> Result<TextureData, LightingError>;
}
```

**Steps.**
1. The switch. The culling feature (with instance culling and impostors) tells the `Impostors`
   table its `InstanceCulling`, band and frame in `prepare`; a frame it did not prepare gets an
   empty switch. `caster_switch` builds, only when the
   scene's slots or geometries, the cull table or the geometry map changed, a per-slot list of
   (impostor distance, impostor) for instances whose geometry has an impostor, exactly the
   instances `slot_bytes` gives a non-zero distance. `geo.imposters` off, no culling feature, or
   no switching instance give an empty switch. `form` is the cull's shadow-view rule: at or past
   the distance the impostor, with `band_share`'s share inside the band (none for a slot past
   2^24 - 1), else the mesh; no draw distance test, as shadow views have none.
2. The kit. The impostor feature, in `prepare`, publishes its scene-fetch depth-only pipeline,
   its layout, its sampler and every uploaded impostor's parameters and atlases, stamped with
   the frame; it publishes none while `geo.imposters` or `geo.imposter_shadows` is off. A kit of
   another frame is not used.
3. Lighting, per view with a perspective projection: each caster's distance from the view's
   camera to its bounds' centre gives its form. Solid casters take the band; masked casters
   (MAT-01) take the hard switch, since the materials' alpha-tested shadow stage does not drop an
   impostor's texels. A mesh caster draws as before; a fading one draws with the entry
   `draw_entry(slot, 0, fade)` with `ScenePipelines::shadow_fade`; past the distance it draws no
   mesh. Orthographic views draw meshes, as the cull's orthographic main views do.
4. Impostor casters are culled against each map's frustum by their bounds, as meshes are, and
   written per map and impostor as runs of draw entries into one storage buffer; each run is one
   non-instanced draw of six vertices a caster with the kit's pipeline, after the map's meshes.
   With no kit (no impostor feature, or its shadows off) past the distance casts nothing, as in
   the renderer's shadow views.
5. `fs_impostor_shadow`'s bias is in the view's texels at the surface's distance in a
   perspective view (a spot or cube face), where `jitter.z` is pixels per metre at one metre;
   orthographic views are unchanged.
6. Captures of depth textures (the shadow arrays gain `COPY_SRC`), and `read_capture_layer`.

**Tests** (`tests/impostor_shadows.rs`, lavapipe; numbers, no goldens).
- `cascades_switch_casters_at_the_impostor_distance`: a row of slabs under a sun, one cascade
  over all of them: the counts of meshes, fading meshes and impostors in the map are exactly the
  CPU twin's (`InstanceCullData::draws_impostor` and `fade` from the main view's camera), with the
  band and at band 0.
- `a_far_casters_impostor_shadow_covers_its_mesh_shadow`: one slab past its distance, its
  cascade texels against the same slab cast as a mesh (impostors off): coverage IoU and mean
  depth difference within GEOM-22's bounds (a texel, a few centimetres).
- `local_maps_switch_too`: a spot light over the row: the spot map's counts as the twin's.
- `the_band_splits_the_shadow`: one slab inside the band: every texel its mesh alone or its
  impostor alone covers is covered, and the mesh keeps about `1 - fade / 16` of the texels where
  the two differ.
- `a_far_casters_impostor_shadow_in_a_spot_map`: the same comparison in a perspective map, in
  that map's texels at the slab.
- `without_impostors_the_maps_are_unchanged`: the cascade and local depth bit for bit equal with
  and without `with_impostors` while no instance has a distance, and with `geo.imposters` off.
- `an_orthographic_view_casts_meshes`.
- Unit (`euc_geometry`): `form` against `InstanceCullData::draws_impostor` and `fade` over a
  sweep of distances and bands. Unit (`euc_lighting`): the split into meshes, fading meshes and
  impostors, masked groups switching hard, and the runs per map. The switch is built once over
  frames that change nothing (in the cascade test).

**Settings.** None new. `geo.imposters`, `geo.imposter_shadows` and `geo.imposter_fade_m` now
also govern lighting's maps.

**Done when.** `cargo test -p euc_lighting -p euc_geometry`; `cargo test -p euc_terrain_render -p
euc_world_render -p euc_env_render -p euc_vfx`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- ci`.

**Review.** The switch is geometry's rule, not a copy: lighting calls `CasterSwitch::form`. No
per-map work per caster beyond the frustum test that was there; no per-frame work when no
instance switches. Maps without impostors are unchanged bit for bit. No material module's text
changes. The lighting volume (LGT-16) and the sun occlusion map (ENV-06) read the same maps.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (Phase 2 path, Integration
points); [geometry.md](../../modules/rendering/geometry.md) (Imposters).

**Built (review).** As the Steps above. Measured on lavapipe:
- A row of 24 turned, scaled slabs switching at 30 m, under a sun with two cascades: 19 meshes
  (3 fading) and 15 impostors with an 8 m band, 16 meshes and 15 impostors at band 0, each
  exactly the CPU twin's count over the cascades lighting fits; a spot map over the row 12
  meshes (3 fading) and 15 impostors, a point light's six faces 15 (6) and 18, each as its twin.
- One slab 40 m out, 3.7 cm cascade texels: its impostor's shadow against its mesh's has
  coverage IoU 0.988, lies 7.7 cm (2.06 texels) further from the sun on average and nearer by
  over a texel on 3.3% of the texels both cover (GEOM-22 measured 0.97 to 0.99, 5 to 8 cm and
  1.3 to 3.8% in a shadow view). In a spot map at about 3.4 cm texels: IoU 0.982, 1.8 texels
  behind, nearer on 12.5%; before step 5 the impostor sat 3.7 texels in front of its mesh and
  nearer on 30%.
- One slab 1, 4 and 7 m into the band (fade 2, 8 and 14): no gap on any texel both shadows alone
  cover, every texel holds exactly the mesh's or the impostor's depth, and the mesh keeps 0.874,
  0.497 and 0.134 of the 365 texels where they differ (0.875, 0.500 and 0.125 wanted).
- Without impostors, with impostors and no instance that switches, and with `geo.imposters` off,
  both cascades and the spot map are the same bit for bit.

Provisional on: GEOM-26 (done), and through it GEOM-22 to GEOM-25 (done). LGT-14 is done.
Choices made here, for a person to confirm:
- **The same rule on the CPU, not lighting's maps on the GPU cull** (the reasons under "The
  choice" above). The GPU path for lighting's shadows comes with virtual shadow maps (LGT-06),
  whose pages geometry's cull will take as frusta.
- **A peer edge, `euc_lighting` → `euc_geometry`**, which both module specs already name.
  `layers.ron` is protected: the architect approves the edge.
- **Geometry owns the rule and the drawing.** The culling feature tells the `Impostors` table its
  instance culling and band each frame (stamped with the frame, so a culling feature that was
  turned off leaves no stale switch); `Impostors::caster_switch` builds a per-slot table only
  when the scene's slots or geometries, the cull table or the geometry map changed (8 bytes a
  slot, only while some instance switches); `CasterSwitch::form` is the instance cull's
  shadow-view rule, and `band_share` its share, checked against `InstanceCullData`'s twins. The
  impostor feature publishes its scene-fetch depth-only pipeline and each impostor's group 2 as
  an `ImpostorCasterKit` stamped with the frame, so a kit from a frame the feature did not
  prepare is never used. Lighting copies neither the rule nor the shader.
- **Measured from the view the maps belong to**, not from the frame's first main view as the
  renderer's shadow views are (GEOM-24): lighting fits its maps per view, so with split screen
  each view's shadows switch where that view's meshes do.
- **Masked casters switch hard.** The materials' alpha-tested shadow stage does not drop an
  impostor's texels; giving it the drop changes every masked material's module text and hash,
  which is the materials owner's call. So a masked caster draws its masked mesh before its
  impostor distance and its impostor from it; solid casters fade.
- **Past the distance with no kit, nothing is cast**, as in the renderer's shadow views: no
  impostor feature, or `geo.imposter_shadows` off. `geo.imposters` off gives an empty switch,
  so every caster is its mesh, as the cull then hands nothing over.
- **The impostor's shadow bias in a perspective view's texels** (step 5). `jitter.z` is pixels
  per metre at one metre there, so the bias was a tiny fraction of a texel at the slab and its
  shadow sat in front of its mesh. Only lighting's spot and cube maps are perspective shadow
  views; the renderer's are orthographic and unchanged.
- **Depth captures.** Lighting's captures skipped depth; `Depth32Float` is now copied (the
  shadow arrays gain `COPY_SRC`) and `read_capture_layer` reads any layer. Depth with a stencil
  is still skipped.
- **No material module changes and no storage buffer is added**: the fading meshes use the
  renderer's `shadow_fade` pipelines (GEOM-26), and the impostors geometry's existing pipeline.

Still open:
- Impostor placement groups (HLOD proxies' impostors, `Impostors::set_group`) still cast only in
  the renderer's shadow views, not in lighting's maps, so a far HLOD cell drawn as impostors casts
  no shadow in play. Their CPU path could draw through the same kit with the CPU fetch; the GPU
  pool needs its cull per map. Filed and built as WPART-31 (done): groups and HLOD proxy meshes
  cast through geometry's `MapCasters` hook, culled per map on the CPU.
- Masked casters cross-fading: one `mesh_faded_out` test in the materials' shadow stage
  (`euc_materials`, changes every masked material's hash). Unfiled; the materials owner's call.
- Lighting still walks every caster on the CPU each frame. At foliage volume (millions of
  instances) that is the cost to remove, with VSM's GPU caster cull (LGT-06).
- The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check:
- (Delegated, Decision Maker, 2026-11-29: met, the architect sign-off below, reviews/done-sweep/batch31-ruling.md Q2.) `engine/layers.ron` gains the peer edge `("euc_lighting", "euc_geometry")` (protected file).
- (Delegated, Decision Maker, 2026-11-29: carried to VER-23, reviews/done-sweep/batch31-ruling.md P1.) A run of `tests/impostor_shadows.rs` on real GPU hardware; no golden is added.
- (Delegated, Decision Maker, 2026-11-29: carried to VER-23, reviews/done-sweep/batch31-ruling.md P1.) Look at a far tree's impostor shadow in the sun's cascades and under a spot light against its
  mesh's, on real content, with TAA and shadow filtering (the band's screen door is in shadow
  texels, so PCF blurs it into a partial shadow).

Architect sign-off (delegated, Decision Maker, 2026-11-29, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `engine/layers.ron` `("euc_lighting", "euc_geometry")` (22ca5c6e, #658), approved, reviews/done-sweep/retro-b31-prs.md

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 10; its choices decided as built (P7); carry: the real-GPU run and the look to VER-23 (P1); record `reviews/done-sweep/LGT-19.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### LGT-20 Lightmap UVs and the lightmap bake

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | LGT-07 | done |

**Goal.** Static geometry gets lightmaps baked by `euc_lighting_bake`, as cook steps with
LGT-07's determinism: the same inputs give the same bytes on every machine and worker count.
Two steps. `euc.lighting.lightmap_uvs` lays out a mesh's lightmap UVs when it has none of its
own (its second UV set, MAT-02, is used where the author made one): charts grown over the
mesh, flattened without overlap and packed with padding, own code, no new crate. And
`euc.lighting.lightmap_bake` packs a cell's lightmapped instances into one atlas at a texel
density, traces every covered texel's irradiance through LGT-07's tracer, with a directional
term for normal maps and a shadow mask for the first four static lights (which LGT-21's
`baked` shadow method reads), fills the padding, and stores the atlas as BC6H and BC7 cooked
textures (data formats, baked GI), which the renderer already uploads. Filed by LGT-07 (the
outline's second part).

**Read first.** Module spec: What to build 15, "Baked fallback", "Data formats and schemas"
(baked GI), Task slicing step 6, invariant 1, Known traps (fudge factors). LGT-07's work
package and Built paragraph in this spec, `euc_lighting_bake` (`src/lib.rs`, `src/scene.rs`,
`src/trace.rs`, `tests/goldens.rs`, `tests/cook.rs`). Asset-pipeline spec: "Cook graph and cache
keys", "Determinism rules"; `euc_ddc/src/step.rs`. The materials spec on the second UV set
(MAT-02: `MeshData::uv1`, a mesh without one copies the first) and the renderer's static vertex
(56 bytes, the second UV set at the end). `euc_asset_format::CookedTexture` (`MTEX`, BC6H and
BC7) and `euc_asset_pipeline::{bc6h_encode_block, bc7_encode_block}` (APIPE-21's texture cook).

**Change.** `euc_lighting_bake` only: new `src/uv.rs` (charting and packing, `LightmapMesh`,
`UvSettings`, `LightmapUvs`, their encodings and `LightmapUvStep`), new `src/lightmap.rs` (the
receivers, the settings, the atlas, the texel bake, the padding fill, the `MLMP` format,
`LightmapBakeStep`, `LightmapBaker`), `src/trace.rs` (a texel's irradiance estimate beside the
probe's radiance estimate, sharing its path loop; the probe bake's bytes do not change),
`src/lib.rs` (exports), `Cargo.toml` (dependencies `euc_asset_format` and `euc_asset_pipeline`
without default features, both lower layers, so no new edge in `layers.ron`), new
`tests/lightmaps.rs`. Settings: `r.gi.lightmap_texels_per_m` and `r.gi.lightmap_max_size` in
`lighting-gi.settings.ron`, not live. Docs: the module spec's Implementation status, this build
spec, `progress.md`. No mesh, material or shader format changes: nothing in the renderer or the
materials is touched and no PSO or mesh re-cooks. Applying generated UVs to a mesh (writing its
second UV set and splitting vertices at chart seams) is LGT-21's, and re-cooks the meshes that
are lightmapped then.

**API.**

```rust
pub const LIGHTMAP_UV_STEP: &str = "euc.lighting.lightmap_uvs";      // version 1
pub const LIGHTMAP_BAKE_STEP: &str = "euc.lighting.lightmap_bake";   // version 1
pub const MAX_LIGHTMAP_SIZE: u32 = 8192;
pub const SHADOW_MASK_LIGHTS: usize = 4;

pub struct LightmapMesh {                  // "MLMM" v1: mesh-local metres
    pub positions: Vec<[f32; 3]>, pub indices: Vec<u32>,
    pub uvs: Option<Vec<[f32; 2]>>,        // lightmap UVs in [0, 1], authored or generated
    pub uv_resolution: u32,                // the side they were laid out for; 0 when authored
}
pub struct UvSettings { pub texels_per_m: f32, pub padding: u32, pub max_resolution: u32 } // "MLUS"
pub struct LightmapUvs {                   // "MLUV" v1
    pub resolution: u32, pub charts: u32,
    pub remap: Vec<u32>,                   // new vertex -> source vertex
    pub indices: Vec<u32>, pub uvs: Vec<[f32; 2]>,
}
pub fn generate_lightmap_uvs(mesh: &LightmapMesh, settings: &UvSettings)
    -> Result<LightmapUvs, BakeError>;
impl LightmapUvs { pub fn apply(&self, mesh: &LightmapMesh) -> LightmapMesh; encode; decode }

pub struct LightmapInstance { pub mesh: u32, pub transform: [[f32; 4]; 3] } // rows, scene-relative
pub struct LightmapReceivers { pub meshes: Vec<LightmapMesh>, pub instances: Vec<LightmapInstance> }
impl LightmapReceivers {                   // "MLMR" v1
    pub fn add_to_scene(&self, scene: &mut BakeScene, materials: &[u32]);
    pub fn check(&self) -> Result<(), BakeError>; encode; decode
}
pub struct LightmapSettings {              // "MLMS" v1
    pub texels_per_m: f32, pub min_size: u32, pub max_size: u32, pub padding: u32,
    pub samples_per_texel: u32, pub max_bounces: u32, pub buried_fraction: f32, pub seed: u32,
}
pub struct BakedLightmap {                 // full precision, before compression
    pub width: u32, pub height: u32, pub rects: Vec<[u32; 3]>,      // x, y, side per instance
    pub shadow_sun: bool, pub shadow_points: u32,
    pub irradiance: Vec<[f32; 3]>, pub direction: Vec<[f32; 4]>, pub shadow: Vec<[f32; 4]>,
    pub state: Vec<TexelState>,            // Empty, Baked, Buried, Filled
}
impl BakedLightmap { pub fn to_lightmap(&self) -> Lightmap; pub fn encode(&self) -> Vec<u8>; }
pub struct Lightmap {                      // "MLMP" v1, the step's output
    pub width: u32, pub height: u32, pub rects: Vec<[u32; 3]>,
    pub shadow_sun: bool, pub shadow_points: u32,
    pub irradiance: CookedTexture,         // BC6H: irradiance in lux on the face normal
    pub direction: CookedTexture,          // BC7: q * 0.5 + 0.5, and 0.5 + 0.5 n·q
    pub shadow: CookedTexture,             // BC7: visibility of the sun, then point lights
}
impl Lightmap { pub fn scale_offset(&self, instance: usize) -> [f32; 4]; encode; decode }
pub fn bake_lightmap(scene: &BakeScene, receivers: &LightmapReceivers,
    settings: &LightmapSettings) -> Result<BakedLightmap, BakeError>;
pub struct LightmapUvStep;                 // inputs "mesh", "uvs"
pub struct LightmapBakeStep;               // inputs "scene", "receivers", "lightmap"
pub struct LightmapBaker<'a> { pub runner: &'a StepRunner }
impl LightmapBaker<'_> {
    pub fn uvs(&self, mesh: &LightmapMesh, settings: &UvSettings) -> Result<LightmapUvCook, BakeError>;
    pub fn bake(&self, scene: &BakeScene, receivers: &LightmapReceivers,
        settings: &LightmapSettings) -> Result<LightmapCook, BakeError>;
}
```

**Steps.**
1. Charts. Weld corners by their exact position bits, so faces that touch are neighbours.
   Grow a chart from the first unassigned triangle (index order) across shared edges,
   breadth first, taking a neighbour whose face normal is within about 37° of the seed's
   (cosine 0.8, so projection stretches area by at most 1.25) and whose flattened triangle does
   not overlap the chart's (a separating-axis test against the chart's triangles near it, found
   through a grid), so a chart never folds onto itself. Flatten each chart onto the plane at
   right angles to its seed normal (a basis built without trigonometry), turn it to its
   smallest bounding box over the convex hull's edge directions, lay it wider than tall.
   Degenerate triangles share one chart of no size.
2. Packing. Charts sorted by height, width, index; a skyline packer places them bottom-left in
   a square of `resolution` texels, `padding` texels clear round each. The scale (texels per
   metre of the mesh) starts from the charts' area and is searched down until all fit and then
   up by bisection, so the charts fill the square. `resolution` is the density times the side of
   the mesh's area, rounded to a multiple of 4 and clamped to 16 and `max_resolution`.
   UVs in [0, 1]; a vertex used by two charts becomes two (`remap`).
3. The atlas. Each instance gets a square rect of side `texels_per_m` × √(world area ÷ UV
   area), rounded up to a multiple of 4, never under `min_size` or under half its mesh's
   `uv_resolution` (so padding stays at least a texel), never over `max_size`. Rects are sorted
   by side then index and packed by the same skyline into the smallest power-of-two square from
   64 that holds them, up to `max_size`; more is refused with the area that would be needed.
4. Texels. Each instance's triangles are rasterised into its rect (instance and triangle order,
   first writer wins): a texel whose centre is inside a triangle is covered by it, then a texel
   within half a diagonal of a triangle it does not have its centre in takes the nearest point
   (conservative coverage, so chart edges are lit). Each of `samples_per_texel` samples jitters
   the point across the texel, clamped into the triangle, starts just off the front face and
   estimates the irradiance about the face normal with LGT-07's estimator: one emissive
   triangle by a shadow ray weighted against the cosine bounce that would find it (power
   heuristic), then the cosine bounce's path, with sky, bounces and Russian roulette. Like a
   probe, a texel holds everything but the direct sun and point lights. The directional term
   is `q`, the luminance-weighted mean of the sample directions (|q| ≤ 1); a shading normal `n`
   then sees `E × (0.5 + 0.5 n·q) ÷ (0.5 + 0.5 n_face·q)`, the second factor stored in the
   direction texture's alpha. The shadow mask holds the share of samples that see the sun and
   the first point lights (four channels). A texel is buried when more than `buried_fraction`
   of its first hits are the back of a one-sided surface (a floor running under a wall).
   Random numbers per (texel, sample, seed); texels through `CookCtx::par_map`.
5. Padding. `padding` passes, inside each instance's rect only: an empty or buried texel with
   valid neighbours takes their mean (fixed neighbour order), so bilinear filtering at a chart's
   edge reads its own light, never another chart's or instance's.
6. Output. `MLMP`: the atlas size, the rects, the shadow channels, then the three textures as
   `MTEX`: irradiance BC6H (unsigned, lux), direction and shadow BC7 linear; one level each
   (mips would mix charts). `Lightmap::scale_offset` maps an instance's UVs into the atlas.
7. `LightmapBaker::uvs` and `bake` run the steps on a cook's `StepRunner` through the
   derived-data cache, like `ProbeBaker`; `generate_lightmap_uvs` and `bake_lightmap` are the
   same work on the calling thread, bit for bit.

**Tests.** `tests/lightmaps.rs`:
`lightmapped_floor_and_wall_match_the_reference` (a sunlit, sky-lit floor and wall; texel
irradiance against the reference's cosine-weighted cube map at the texel within 3% of the
brightest, and the BC6H texels within 1% of the bake's on average and 5% at worst);
`seams_between_instances_and_charts_are_within_one_texel` (a floor in two instances, and a
bent mesh with a chart seam: bilinear lookups either side of a seam differ by no more than the
largest step between neighbouring texels inside the charts);
`the_directional_term_leans_toward_the_light`; `the_shadow_mask_holds_each_lights_visibility`;
`texels_buried_under_a_wall_are_filled_from_their_neighbours`;
`the_cooked_lightmap_is_the_bake_on_any_worker_count` (keys change with every input);
`the_lightmap_bytes_are_pinned`; `formats_round_trip_and_damage_never_panics`;
`bad_receivers_and_settings_are_refused_with_a_reason`; `authored_uvs_are_used_as_they_are`.
Unit tests in `uv.rs`: charts of a cube, a cylinder, a sphere and a triangle soup never overlap
(every pair of triangles from different charts, and inside each chart) and keep padding between
chart boxes; charts keep the mesh's texel density within the projection's stretch; the same
mesh gives the same UVs; a flat grid is one chart.

**Settings.** `r.gi.lightmap_texels_per_m` (Float 0.25 to 64, default 4, m⁻¹) and
`r.gi.lightmap_max_size` (Int 256 to 8192, default 4096, px), scope Game, phase 4, spec
"Baked fallback", not live: the cook entry that reads them into `LightmapSettings` comes with
LGT-22. Their defaults are `LightmapSettings::new`'s.

**Done when.** `cargo test -p euc_lighting_bake`, `cargo run -p xtask -- check-deps`,
`check-server`, `check-settings`, `check-plan` and `cargo run -p xtask -- ci` pass.

**Review.** No `sin`, `cos`, `atan2`, `exp`, `log` or `powf` in the charting, packing or tracing;
no map with a default hasher; the steps read nothing but their inputs. The probe bake's pinned
bytes do not change. Tolerances are not tuned by fudge factors. Nothing outside the bake crate
changes, so no mesh or material hash changes.

**Built (review).** As above. Provisional on: LGT-07 (`review`, merged to main), whose tracer,
scene and step pattern this reuses; its person checks carry forward (run the pinned-bytes tests,
LGT-07's and these, on another platform). Choices made here (the owner delegated design
decisions; no Open section is marked Decided):
- **Own charting and packing, no new crate.** xatlas-style tools are C++ or bring licences and
  floating-point behaviour the cook cannot pin; the layout here is a few hundred lines of
  correctly rounded arithmetic (charts by normal cone and an overlap test, a hull-based rotation
  with no trigonometry, a skyline packer, scale by halving then bisection), so the step is
  `Strict` and the pinned UV bytes hold in debug and release.
- **Per-mesh UVs, per-instance rects (scale and offset).** As Unity's and Unreal's lightmaps do,
  a mesh is laid out once in [0, 1] (cached per mesh by the UV step) and each instance gets its
  own square of the cell's atlas sized by its world area, so instanced meshes share one vertex
  stream. Padding is laid out at the mesh's own resolution, so a rect is never under half of it.
- **Generated UVs are an output, not a mesh change.** `LightmapUvs` carries the vertex split
  (`remap`) and the UVs; writing them into a mesh's second UV set (MAT-02's `uv1`) is LGT-21's,
  when something reads them. **No mesh, material or shader format changes, no PSO or mesh
  re-cook in this WP.** LGT-21 will re-cook lightmapped meshes whose UVs it generates.
- **Directional term as a luminance-weighted mean direction with a stored rebalance.** One extra
  BC7 texture: `q` and `0.5 + 0.5 n_face·q`, evaluated as a half-Lambert ratio (Unity's
  "directional" mode), which never goes negative and is exact on the face normal. L1 SH per
  channel would triple the memory for little gain on diffuse light.
- **A shadow mask of four static lights in this bake.** LGT-21's `baked` shadow method needs
  per-light visibility rather than baked direct light, so specular and normal maps still see the
  light: the sun first, then the scene's first point lights. More than four static lights need
  LGT-21 to choose which (Still open).
- **Irradiance about the face normal, texels buried by back faces.** The hemisphere is the
  triangle's own, so rays never start below the surface; the directional term carries smooth and
  normal-mapped shading. Buried texels (a floor running under a solid wall) are filled from lit
  neighbours rather than leaking, and padding is filled the same way within the instance's rect.
- **BC6H and BC7 through the texture cook's encoders.** `euc_asset_pipeline` (L1) and
  `euc_asset_format` (L0) are lower layers, so no edge is added to `layers.ron`; the atlas is the
  cooked texture format the renderer already uploads. One level: mips would mix charts.
- **Settings.** `r.gi.lightmap_texels_per_m` (4) and `r.gi.lightmap_max_size` (4096) are declared,
  not live: `LightmapSettings::new` uses the same defaults, and the cook entry that reads them
  comes with LGT-22.

Still open:
- Lightmaps at run time, applying generated UVs to meshes and `r.shadow.method = baked`: LGT-21.
- Bake scenes and receivers from cooked cells, and `light.bake`: LGT-22.
- One atlas page per bake; a cell whose surfaces need more than `max_size` at the density is
  refused with the area it needs (pages, or density lowered per instance, are a later choice).
- Authored UVs that touch the edge of [0, 1] can bleed into a neighbouring instance's rect under
  bilinear filtering; laid-out UVs keep padding inside the square.
- Shadow-mask lights beyond the first four, and spot and area lights in bake scenes (LGT-22).
- No benchmark of bake time yet: it is CPU-bound and scales with workers (LGT-22's budget row).
- cargo-deny and Miri are not installed in this container; the `eucalyptus` MCP server did not
  connect, so the board was not updated.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P10. The golden tolerances: 3% of the brightest irradiance against the reference, and BC6H within
  1% mean and 5% worst of the bake.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch28-ruling.md P11. Run `the_lightmap_bytes_are_pinned` (and LGT-07's `the_bake_bytes_are_pinned`) on another
  platform (Windows or macOS, another CPU) to confirm the bytes are the same there.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-LGT-20.md`); the tolerances approved (P10); carry: the pinned bytes on ARM and Windows to VER-23 (P11); record `reviews/done-sweep/LGT-20.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### LGT-21 Runtime lightmaps and the baked shadow method

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | LGT-20 | done |

**Goal.** A static instance baked by LGT-20 is lit from its lightmap at run time: the resolve
takes its indirect light from the atlas (irradiance turned by the directional term toward the
G-buffer's shading normal) when `r.gi.method = baked`, and with `r.shadow.method = baked` its
shadows from static lights come from the atlas's shadow mask, so the sun's cascades and the
lamps' maps draw only casters that were not baked and low-end hardware renders far fewer
shadow casters. Generated lightmap UVs are written into a mesh's second UV set by a cook step,
**which re-cooks every lightmapped mesh whose UVs were generated**. `r.shadow.method` goes live
(`cascaded` and `baked`; the phase 4 and 5 options run as cascades until VSM and ray-traced
shadows exist), with the tier mapping and the competitive rule checked. Probes (or the sky)
stay the indirect light of everything without a lightmap. Filed by LGT-07 (the outline's
third part).

**Read first.** Module spec: "Shadows", "Baked fallback", "Phase 2 path" (the resolve and the
names it publishes), What to build 15 and 18, Task slicing step 6, invariant 1. LGT-20's work
package and Built paragraph in this spec (`Lightmap`, `MLMP`, `LightmapUvs::remap`, the
directional term `E (0.5 + 0.5 n·q) / (0.5 + 0.5 n_face·q)`, the shadow mask's channels: the sun,
then the bake scene's first point lights). `euc_lighting`: `src/feature.rs` (prepare, the
shadow casters and their per-map culling, the resolve and its bind groups), `src/shaders.rs`
(`RESOLVE_WGSL`, `SHADOW_LOOKUP_WGSL`), `src/settings.rs`. Renderer spec: thin G-buffer (Data
formats: `gbuffer.normal`, `gbuffer.ids` = slot + 1), the static vertex (56 bytes, the second UV
set at byte 48), `upload_cooked_texture` (BC6H decodes to RGBA16F without BC support), the
forward-lighting contract (group 2; ENV-26's sun occlusion at binding 16). Asset pipeline:
`MeshIr`, `encode_cooked_mesh`, `decode_cooked_mesh_with_meshlets` (`MSH2`).

**Change.** `euc_lighting`: new `src/lightmap.rs` (the runtime half of LGT-20's format, moved
here so a game can read it: `Lightmap` and `MLMP` with the same bytes; `LightmapId`,
`LightmapReceiver`, the CPU twins of the lightmap pass); `src/feature.rs` (lightmaps uploaded
in prepare, the receivers, baked casters left out of masked lights' maps, the lightmap pass,
the resolve's new bindings); `src/shaders.rs` (`LIGHTMAP_WGSL`, the resolve reads the lightmap
target); `src/settings.rs` (`ShadowMethod`, `r.shadow.method`); `Cargo.toml` (`euc_asset_format`,
L0, already below lighting). `euc_lighting_bake`: `Lightmap` re-exported from `euc_lighting`,
new `src/mesh.rs` (`LightmapUvs::apply_to_mesh`, `LightmapMesh::from_mesh`, the
`euc.lighting.lightmap_mesh` step and `LightmapBaker::mesh`), new `tests/runtime.rs` (GPU
goldens; dev-dependencies `euc_renderer`, `euc_rhi`). Settings: `r.shadow.method` live.
Docs: the module spec's Implementation status, this build spec, `progress.md`.
**Not changed: the G-buffer, mesh formats, materials and their hashes, and the renderer's
pipelines.** Lighting's own resolve PSO changes (one more texture in group 1, one more storage
buffer in group 2), and one new lighting PSO, `lighting.lightmap`, is added.

**API.**

```rust
// euc_lighting::lightmap
pub struct Lightmap { /* LGT-20's MLMP, unchanged bytes */ }
pub struct LightmapId(pub u32);
pub struct LightmapReceiver {            // component, like EmissiveMeshLight
    pub instance: InstanceId, pub lightmap: LightmapId,
    pub rect: Option<u32>,               // None: baked as a caster only, lit by probes
}
pub fn lightmap_irradiance(e: [f32; 3], direction: [f32; 4], n: [f32; 3]) -> [f32; 3];
impl LightingHandle {
    pub fn add_lightmap(&self, lightmap: Lightmap, points: &[LightKey])
        -> Result<LightmapId, LightingError>;   // points: the mask's point-light channels
    pub fn remove_lightmap(&self, id: LightmapId);
    pub fn set_receiver(&self, key: u64, receiver: LightmapReceiver);
    pub fn remove_receiver(&self, key: u64);
}
pub enum ShadowMethod { Cascaded, Baked }      // r.shadow.method; LightingSettings::shadow_method
// euc_lighting_bake
pub const LIGHTMAP_MESH_STEP: &str = "euc.lighting.lightmap_mesh"; // version 1
impl LightmapMesh { pub fn from_mesh(mesh: &MeshIr) -> LightmapMesh; }
impl LightmapUvs { pub fn apply_to_mesh(&self, mesh: &MeshIr) -> Result<MeshIr, BakeError>; }
pub struct LightmapMeshStep;              // inputs "mesh" (MSH2), "uvs" (MLUV) -> MSH2
impl LightmapBaker<'_> { pub fn mesh(&self, mesh: &[u8], uvs: &LightmapUvs) -> Result<Vec<u8>, BakeError>; }
```

**Steps.**
1. Move `Lightmap` (`MLMP`) into `euc_lighting::lightmap` with `LightingError::BadLightmap`;
   the bake crate re-exports it and maps the error, so its pinned bytes do not change.
2. `apply_to_mesh`: every vertex stream (normals, tangents, both UV sets, colours, skin, morph
   offsets) is copied through `remap`, the indices replaced, `uv1` set to the laid-out UVs;
   submesh ranges hold because the triangles keep their order. The step decodes `MSH2`, applies,
   and encodes with meshlets rebuilt when the source had them. `Strict`.
3. Lightmaps upload in prepare through `upload_cooked_texture`: BC6H irradiance and BC7
   direction and mask, or RGBA16F and RGBA8 on adapters without BC. A receiver whose instance,
   lightmap or rect is missing, whose mesh is skinned, or whose rect is past the atlas's is
   skipped and counted (`lightmap_skipped`).
4. The lightmap pass (`lighting.lightmap`, at `Lighting`, before the resolve, only while some
   receiver is visible and either method is `baked`): each receiver is drawn from the static
   vertex buffer (position and the second UV set) with the GPU scene's transform, tested
   against `gbuffer.depth` read-only (reverse-Z, greater or equal, with a small depth bias
   toward the eye), and a fragment whose `gbuffer.ids` slot is not its own is dropped, so only
   the surface the G-buffer holds is written. It samples the atlas bilinearly at
   `uv1 × scale + offset`, turns the irradiance by the directional term toward the G-buffer's
   normal (`lightmap_irradiance`), and writes `lighting.lightmap` (Rgba32Uint: the irradiance as
   three f16, the lightmap's index + 1, the mask as four unorm8), cleared to 0 (no lightmap).
5. Resolve. With `r.gi.method = baked` a pixel with a lightmap takes its irradiance in place of
   the probes or the sky (AO still multiplies it). With `r.shadow.method = baked` the pixel's
   lightmap names, per mask channel, the light it holds (a storage buffer of four words per
   lightmap: 0 none, `u32::MAX` the shadowed sun, `slot + 1` a local light); a light with a
   channel multiplies its shadow by the mask, and its map, if it has one, holds only casters
   that were not baked into a lightmap. A pixel without a lightmap is shaded as before.
6. Casters. With `r.shadow.method = baked`, an instance named by any receiver (with or without
   a rect) is a baked caster; it is left out of the cascades when some lightmap's mask holds
   the sun, and out of a local light's maps when some lightmap's mask holds that light. Every
   other caster, impostors and other features' casters draw as before.
7. `r.shadow.method` parses `cascaded` and `baked`; `vsm`, `vsm_rt_sun` and `ray_traced` run as
   `cascaded` until they exist, as `r.gi.method`'s unbuilt methods run as `screen`. Tiers stay
   the file's (Low is `vsm`, What to build 18), and competitive modes force `vsm`, so a mask
   never decides a competitive player's shadow.

**Tests.** `euc_lighting_bake/tests/runtime.rs` (GPU; skipped without an adapter):
`gpu_lightmap_irradiance_matches_the_cpu_bake` (a sunlit, sky-lit floor and wall baked by
LGT-20, rendered with `r.gi.method = baked`: the resolve's irradiance debug view against the
bake's texels, decoded on the CPU and sampled bilinearly at each pixel's lightmap UV, within 2%
mean and 6% at worst of the brightest, edge pixels left out; LGT-20's goldens hold the bake
against the reference, LGT-03, within 3%), `gpu_shadow_mask_matches_the_cpu_bake` (the sun
visibility debug view with `r.shadow.method = baked` against the mask the same way),
`baked_casters_leave_the_cascades_and_dynamic_ones_stay` (the shadow caster counters; a
dynamic block still shadows the lightmapped floor), `shadow_method_toggles_with_no_change_on_unlit_content`
(no receivers: `cascaded` and `baked` give the same bytes), `normal_mapped_pixels_turn_with_the_directional_term`.
Bake crate: `uvs_written_into_a_mesh_keep_its_triangles_and_streams`,
`the_lightmap_mesh_step_is_cached_and_strict`. Lighting unit tests: `MLMP` round trip and damage,
the settings parse, the twin of the directional term, receivers that are refused.

**Settings.** `r.shadow.method` gets `live: true` on the setting and on `cascaded` and `baked`.
No new setting.

**Done when.** `cargo test -p euc_lighting -p euc_lighting_bake`, `cargo run -p xtask -- check-deps`,
`check-server`, `check-settings`, `check-plan` and `cargo run -p xtask -- ci` pass.

**Review.** The G-buffer, mesh and material formats and the renderer's pipelines are unchanged;
only lighting's resolve and its new lightmap pipeline change. With no receiver the frame is
the frame before this WP, bit for bit, under either shadow method. Tolerances are not tuned by
fudge factors. Nothing in a crate a game links depends on `euc_lighting_bake`.

**Built (review).** As above. Provisional on: LGT-20 (`review`, merged to main), whose atlas,
format and bake this reads, and LGT-07 under it; their person checks carry forward. Choices made
here (the owner delegated design decisions; no Open section is marked Decided):
- **A lightmap pass after the G-buffer, not a G-buffer channel.** The thin G-buffer has no room
  for a second UV set and an atlas id, and widening it would change every material's G-buffer
  pipeline, its hashes and the visibility buffer's resolve. Instead lighting redraws only the
  visible receivers (position and the second UV set) against the G-buffer's depth, keeping only
  fragments whose `gbuffer.ids` slot is the receiver's, and writes one Rgba32Uint target the
  resolve reads. **The G-buffer, mesh formats, materials, their hashes and the renderer's
  pipelines do not change.** Lighting's own PSOs do: the resolve has one more texture (group 1,
  binding 7) and one more storage buffer (group 2, binding 7), and `lighting.lightmap` is new.
  The pass costs one depth-tested draw per visible receiver and runs only while a method is
  `baked` and a receiver is in view, so the frame without lightmaps is unchanged.
- **The directional term in the pass, the mask beside it.** The pass has the G-buffer's normal,
  so it writes the irradiance already turned toward it (the resolve stays one texel load); the
  mask travels with the lightmap's index, and a small storage buffer says which light each
  channel holds for that lightmap, so cells baked with different lamps can share a frame.
- **Lightmap irradiance replaces probes only under `r.gi.method = baked`; the mask applies only
  under `r.shadow.method = baked`.** The two are independent, as What to build 18 keeps GI and
  shadow methods apart; screen-space GI keeps its own indirect light on lightmapped surfaces.
- **Baked casters leave only the maps of the lights a lightmap holds.** A caster baked into a
  lightmap whose mask holds the sun leaves the cascades; one whose mask holds a lamp leaves that
  lamp's maps; every other light keeps it. Receivers and caster-only instances
  (`LightmapReceiver::caster`) both count. The mask applies to the shadowed directional light and
  to the named lamps whatever their `LightMobility`: whoever adds the lightmap says which lights
  it baked.
- **The format moves into `euc_lighting`.** `Lightmap` and `MLMP` (same bytes, so LGT-20's pinned
  bytes hold) are run-time data; the bake crate is tool-only, so it re-exports the type and a game
  never links it.
- **Generated UVs written as a cook step on the cooked mesh.** `euc.lighting.lightmap_mesh` takes
  the `MSH2` bytes and the `MLUV` layout made for them, copies every stream through the vertex
  split, sets `uv1` and rebuilds the meshlets (`euc_asset_pipeline`'s `mesh` feature, on in
  every tool that links the bake crate already). **Every mesh whose lightmap UVs are generated is
  re-cooked**: its vertex count, streams and meshlets change; its triangle order, submeshes and
  materials do not. Meshes with authored second UV sets are untouched.
- **Tiers unchanged.** Low stays `vsm` (What to build 18: "VSM only"), which runs as cascades;
  `baked` is the opt-in for the lowest hardware. Competitive modes force `vsm`, so a mask never
  decides a competitive player's shadow; `competitive_rules_cap_the_screen_space_passes` now
  checks the rule on `r.shadow.method` too.

Still open:
- Under `r.shadow.method = baked`, receivers without a lightmap (characters, dynamic props) and
  translucent surfaces see only dynamic casters in the sun's and the masked lamps' maps, so a
  character under a static roof is sunlit. Baked occlusion for them (a visibility term in the
  probes, read by the resolve and the forward-lighting contract) is LGT-23.
- The pass draws receivers at LOD 0; where geometry's cull draws a farther LOD the slot test
  still passes but a pixel the coarser LOD covers and LOD 0 does not gets probes (LGT-23).
- One atlas page per lightmap and up to 65,535 lightmaps a frame (the index's 16 bits).
- Area and spot lights in the mask, and which four lights a cell's mask holds: LGT-22, when bake
  scenes come from levels.
- The `eucalyptus` MCP server did not connect, so the board was not updated; cargo-deny and Miri
  are not installed in this container.
- Carried to LGT-38 (delegated review, Decision Maker, 2026-11-28): `reviews/done-sweep/retro-LGT-21.md` S1, no test runs the lightmap mesh step through the cook runner.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P12. Lighting's resolve PSO changed (group 1 binding 7, group 2 binding 7) and `lighting.lightmap` is
  a new PSO; no material, G-buffer or renderer PSO changed. Lightmapped meshes whose UVs are
  generated re-cook through `euc.lighting.lightmap_mesh`.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P13. `euc_lighting_bake` turns on `euc_asset_pipeline`'s `mesh` feature (meshlets rebuilt after the
  vertex split); `euc_lighting` gains `euc_asset_format` (L0). No new edge in `layers.ron`.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P14. The golden tolerances: irradiance within 1% mean and 4% worst of the brightest, the mask within
  1% mean and 5% worst, against the CPU bake (lavapipe agrees to about 0.05%).
- Person check (delegated, Decision Maker, 2026-11-28): met by LGT-23, reviews/done-sweep/batch28-ruling.md P15. The known gap above (dynamic receivers under `baked`) before a game ships `baked` on a tier.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed (`reviews/done-sweep/retro-LGT-21.md`, no B; S1 filed as LGT-38); P12 to P14 approved, P15 met by LGT-23; carry: LGT-38; record `reviews/done-sweep/LGT-21.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### LGT-22 Bake scenes from cooked content

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-07 | done |

**Goal.** A game's world bakes its lighting from what its cook already made, with no scene
built by hand. For each leaf cell of a cooked world, the bake reads the cell's cooked static
meshes and those of its neighbours within a margin, their cooked meshes and their materials, and
the level's static lights and reflection captures, and builds a `BakeScene` in the cell's frame.
It then bakes, through the cook steps LGT-07, LGT-20, LGT-17 and LGT-31 already have, one probe
volume per time-of-day key (placed over the cell at 2 to 8 m, adaptively), one lightmap atlas
per key for the cell's lightmapped instances, and the cell's captures. Every bake is keyed by
the bytes of the scene it traced, so a rebake after an edit traces only the cells whose scene
the edit changed, and the bytes are the same on every machine and worker count. A
`eucalyptus-cook light bake` command runs it on a cooked world through the project's cache.

Filed by LGT-07. The agent tool `light.bake` is split out as LGT-35, which waits for the MCP
crate.

**Read first.** Module spec: "Baked fallback", "Data formats and schemas" (light components in
cooked cells, baked GI per cell and time key), "Integration points" (world partition), Agent
surface (`light.bake`), invariant 1. In this spec: LGT-07's, LGT-20's, LGT-21's, LGT-23's,
LGT-17's, LGT-31's and LGT-30's work packages and Built paragraphs (the steps and their inputs,
`MPRB`, the mask's channels: the sun, then the scene's first point lights; a lightmapped mesh is
one whose cooked bytes carry `uv1`, written by `euc.lighting.lightmap_mesh`; `SunKeys`;
`config/lighting-gi.ron`), and LGT-27's outline (it places and streams the captures this bakes).
`euc_lighting_bake`: `src/lib.rs`, `src/scene.rs`, `src/lightmap.rs` (`LightmapBaker`,
`LightmapReceivers`, `LightmapInstance`), `src/capture.rs` (`CaptureBaker`, `SunKeys`),
`src/mesh.rs` (`LightmapMesh::from_mesh`), `src/mesh_cook.rs` (`MeshGiSettings::load`).
`euc_lighting`: `src/components.rs` (`LightCommon`, `PointLight`, `AreaLight`), `src/units.rs`,
`src/captures.rs` (`CaptureDesc`). World partition: `euc_world` `src/manifest.rs`
(`WorldManifest`, `CellRecord::content_bounds`, `PayloadRecord`, `payload_kind_hash`),
`src/static_mesh.rs` (`MSTM`), `src/grid.rs`, `src/entities.rs` (`MCEL`); `euc_world_cook`
`src/manifest.rs` (`ManifestBuilder`), `src/hlod.rs` (`HlodMeshes`, the pattern for reading
cooked meshes), `src/world_command.rs` and `bin/eucalyptus-cook-world.rs` (the pattern for a
cook command). Asset pipeline: `decode_cooked_mesh`, `bin/eucalyptus-cook.rs` (how
`eucalyptus-cook <other>` finds `eucalyptus-cook-<other>`). The reference world (PROC-11,
`euc_procgen_bake::reference`) for what a generated world's cells hold today.

**Where the lights come from.** The module spec has light components travel in cooked cells as
reflected values, but no cooked cell carries a light today: world partition's entity payload
(`MCEL`) holds reflected components, and an entity's pose (`euc_physics::WorldTransform`) is
registered with a serde codec, not reflected, so a cooked entity has no position a reader could
use. Rather than invent a pose convention for another module, the bake reads a payload of its
own: `static_lighting` (`MSLG`), a cell's static lights (points, and rectangle and disc area
lights, in the components' own units) and its authored reflection captures, written by the level
cook beside the cell's entities with `StaticLighting::new`. When cooked entities carry a
reflected pose, the bake can read light entities from `entities` payloads instead, and the
payload stays for captures (LGT-27). Spot lights are not baked yet: the tracer has no cone, and
a spot baked as a point would light the wrong side of a room. The level cook leaves them out and
the run time lights with them as it does today.

**Change.** `euc_lighting_bake`: new `src/cell.rs` (the content trait, the cell scene, the
settings, the cell baker, the world bake) and `src/lighting_payload.rs` (`MSLG`), new
`src/bin/eucalyptus-cook-light.rs`, exports in `src/lib.rs`; `Cargo.toml` gains `euc_world`
(and `euc_world_cook` as a dev-dependency) and the `serde` the command's bake file reads with.
New `tests/cell_bake.rs` and `tests/light_command.rs`. `engine/layers.ron`: the peer edge
`("euc_lighting_bake", "euc_world")` (same layer, L3; a Person check). The settings in
`lighting-gi.settings.ron`. No change to any step: their versions and bytes stay.

**API.**

```rust
// lighting_payload.rs
pub const STATIC_LIGHTING_NAME: &str = "static_lighting";
pub const STATIC_LIGHTING_KIND: u64; // payload_kind_hash("static_lighting")
pub enum StaticLightShape { Point, Rect { width: f32, height: f32 }, Disc { radius: f32 } }
pub struct StaticLight {
    pub position: WorldPos, pub rotation: Quat, // the light's local -Z is where it shines
    pub color: [f32; 3],  // linear, luminance 1 (LightCommon::linear_color)
    pub intensity: f32,   // lumens for a point, nits for an area light
    pub shape: StaticLightShape, pub two_sided: bool,
}
impl StaticLight {
    pub fn point(position: WorldPos, common: &LightCommon, light: &PointLight) -> Self;
    pub fn area(position: WorldPos, rotation: Quat, common: &LightCommon, light: &AreaLight) -> Self;
}
pub struct StaticLighting { pub lights: Vec<StaticLight>, pub captures: Vec<CaptureDesc> }
impl StaticLighting {
    pub fn new(lights: Vec<StaticLight>, captures: Vec<CaptureDesc>) -> Self; // canonical order
    pub fn encode(&self) -> Vec<u8>;
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError>;
}

// cell.rs
pub trait BakeContent: Sync {
    fn payload(&self, asset: AssetId) -> Result<Vec<u8>, String>;     // a cell payload's bytes
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String>;  // MSH2
    fn material(&self, material: AssetId) -> Result<BakeMaterial, String>; // NONE: default
}
pub struct TimeKey { pub sun: Option<BakeSun>, pub sky_upper: [f32; 3], pub sky_lower: [f32; 3] }
pub struct CellBakeSettings {
    pub keys: Vec<TimeKey>,           // 1 to 8
    pub min_spacing_m: f32, pub max_spacing_m: f32, pub max_probes: u32,
    pub rays_per_probe: u32, pub margin_m: f32,
    pub lightmap: Option<LightmapSettings>, // None: no lightmaps
    pub capture_samples: u32,          // 0: no captures
    pub seed: u32,
}
impl CellBakeSettings {
    pub fn new(keys: Vec<TimeKey>) -> Self;
    pub fn from_values(keys: Vec<TimeKey>, values: &Values) -> Self;
    pub fn load(keys: Vec<TimeKey>, project_root: &Path) -> Result<Self, BakeError>;
}
pub struct CellScene {
    pub cell: CellId, pub scene: BakeScene,   // lit by key 0
    pub probes: ProbeBakeSettings,            // the cell's grid, adaptively spaced
    pub receivers: LightmapReceivers,
    pub receiver_instances: Vec<u32>,         // each receiver's index in the cell's MSTM list
    pub captures: Vec<CaptureDesc>,
}
pub fn cell_scene(manifest: &WorldManifest<impl AsRef<[u8]>>, content: &dyn BakeContent,
                  cell: CellId, settings: &CellBakeSettings) -> Result<CellScene, BakeError>;
pub struct CellBaker<'a> { pub runner: &'a StepRunner, pub content: &'a dyn BakeContent }
impl CellBaker<'_> {
    pub fn bake_cell(&self, manifest, cell, settings) -> Result<CellBake, BakeError>;
    pub fn bake_world(&self, manifest, settings) -> Result<Vec<CellBake>, BakeError>;
}
pub struct CellBake {
    pub cell: CellId,
    pub probes: Vec<ProbeBakeCook>,     // one per key
    pub lightmaps: Vec<LightmapCook>,   // one per key, none without receivers
    pub receiver_instances: Vec<u32>,
    pub captures: Vec<CaptureBakeCook>,
}
impl CellBake { pub fn steps(&self) -> usize; pub fn cache_hits(&self) -> usize; }
```

**Steps.**

1. `MSLG`: `StaticLighting` with one valid encoding (lights ordered brightest first, then by
   their bytes, so the shadow-mask channels go to the brightest lights; captures in the order
   given), refusing damaged bytes without panicking.
2. The cell scene. The scene's origin is the cell's centre. Its triangles are every static mesh
   (`MSTM`, base layer) of every manifest cell, at any level, whose bounds come within
   `margin_m` of the cell, transformed with plain `f32` arithmetic (no library rotation, so no
   platform differences), mirrored instances rewound, and each triangle kept only when its box
   reaches the cell's box grown by the margin. Each mesh's bytes are hashed into nothing: the
   scene's bytes are the key, so a changed mesh changes exactly the scenes that hold it.
   Materials come from `BakeContent::material`; a mesh takes its instance's material for every
   submesh, as `MSTM` holds one. Point lights become `BakePoint`s (`lm / 4π` candela times the
   colour); area lights become emissive triangles (a rectangle two, a disc sixteen from a table
   of exact corner directions), and a one-sided area light gets a black, non-emissive twin a
   millimetre behind it, so its back is dark as the run time's is. Lights and captures come from
   the `static_lighting` payloads of the same cells, lights within the margin.
3. Probe placement: over the cell's footprint and its content's height range
   (`CellRecord::content_bounds`) grown by a spacing, at `min_spacing_m`, doubled while the
   probes would be more than `max_probes`, up to `max_spacing_m`; a cell without triangles of
   its own uses `max_spacing_m`. Probes are centred in their grid cells.
4. Receivers: the cell's own instances whose cooked mesh has `uv1` (a lightmapped mesh), each
   mesh once, with its transform relative to the scene's origin.
5. The bake: per key, the scene with the key's sun and sky, through `ProbeBaker` and (with
   receivers and lightmap settings) `LightmapBaker`; then each capture through `CaptureBaker`
   on the first key's scene, relit at every key's sun direction (LGT-31) when a key has a sun.
   `bake_world` bakes every leaf cell of the manifest in cell order.
6. Settings: the new keys below, read from `config/lighting-gi.ron` as LGT-30's are; the
   lightmap density and size keys are read too.
7. `eucalyptus-cook light bake --world DIR --bake FILE [--project DIR] [--cell L/X/Y/S]...
   [--out DIR]`: the world directory holds `manifest.mwm` (`<world>.manifest` since LGT-66)
   and every payload and cooked mesh as
   `<asset id, 32 hex>.<anything>`; the bake file (RON) lists the time keys and the materials'
   bake values by asset id. It bakes through the project's cache (`Cooker::step_runner`),
   prints a line per cell with how many of its steps came from the cache, and with `--out`
   writes each result as `<cell bits, 16 hex>.<key>.probes`, `.lightmap` and `.<n>.capture`.

**Tests.** `tests/cell_bake.rs`, over a generated world of three 16 m leaf cells in a row (ground
tiles, a lightmapped wall that crosses into the next cell, a box placed at level 1, a lamp, a
one-sided area light and a capture), built with `ManifestBuilder`:
`the_payload_reads_back_and_refuses_damage`, `the_scene_holds_the_neighbours_within_the_margin`,
`a_one_sided_area_light_is_dark_behind`, `probe_spacing_adapts_to_the_budget`,
`receivers_are_the_cells_lightmapped_instances`,
`a_world_bake_is_the_same_bytes_on_any_worker_count` (1 and 4 workers, the double-cook sample at
100%), `a_rebake_after_an_edit_traces_only_the_cells_it_touches` (the far cell's every step is a
cache hit), `each_time_key_bakes_its_own_volume`, `settings_read_from_the_project`.
`tests/light_command.rs` runs the binary on a world written to a scratch directory, twice, and
checks the second run reads every step from the cache and the files it writes are the same.
Every bake uses a few rays a probe and texel, so the file runs in seconds.

**Settings.** New in `lighting-gi.settings.ron`, section "Baked lighting", all `live: true`:
`r.gi.bake_probe_min_spacing_m` (2), `r.gi.bake_probe_max_spacing_m` (8),
`r.gi.bake_max_probes_per_cell` (32768), `r.gi.bake_rays_per_probe` (1024),
`r.gi.bake_margin_m` (16). `r.gi.lightmap_texels_per_m` and `r.gi.lightmap_max_size` become
`live: true`.

**Done when.** `cargo test -p euc_lighting_bake`, `cargo run -p xtask -- check-deps`,
`check-settings`, `check-plan` and `cargo run -p xtask -- ci` pass.

**Review.** No step's version or bytes changed. No map with a default hasher, no wall clock;
the scene is built in manifest and payload order, so its bytes do not depend on the order the
content answers in. A bake never panics on damaged payloads or meshes. The bake reads only
cooked bytes: no source asset, no ECS world. Nothing links the bake into a game.

**Built (review).** As above. `euc_lighting_bake`: `src/cell.rs`, `src/lighting_payload.rs`,
`src/command.rs`, `src/bin/eucalyptus-cook-light.rs`; `LightmapInstance::corners` became
`pub(crate)` so a scene's triangles and its receivers' are the same arithmetic. Tests:
`tests/cell_bake.rs` (9) and `tests/light_command.rs` (2), about 4 s together. The
`eucalyptus-cook` usage lists `light bake`.

Provisional on: LGT-07, and the steps it bakes through, LGT-20, LGT-21, LGT-17, LGT-25 and
LGT-31 (all `review`).

Choices made here, each for the long term of an open-source engine used by small and huge
games:

- **Lights come from a payload of lighting's own** (`static_lighting`, `MSLG`), not from the
  cell's `entities` payload: a cooked entity has no reflected pose (`WorldTransform` is
  registered with a serde codec), and inventing one for physics' component from lighting would
  be the wrong module deciding it. The payload is in the components' own units, so a level cook
  writes it from the components with `StaticLight::point` and `StaticLight::area`, and it keeps
  one valid encoding (brightest first, so the mask's channels go to the brightest lights).
  Captures ride in it because LGT-27 needs them authored per cell.
- **The scene's bytes are the cache key**, not a hash of the cell's inputs: a mesh, material,
  light or neighbour that changes a scene changes exactly the bakes that trace it, and one that
  does not (a neighbour's triangle beyond the margin) costs nothing. Building a scene is cheap
  next to tracing it, so it is not a step of its own.
- **Neighbours at every level within a margin**, triangles culled to the cell's box grown by the
  margin; the cell's own lightmapped instances are kept whole.
- **Adaptive placement is a per-cell spacing**, the finest of 2, 4, 8 m that fits the budget, the
  widest for a cell with no geometry of its own; a `ProbeVolume` is a regular grid, and a
  per-cell spacing needs no format change.
- **Area lights are emissive triangles**, which the tracer already samples; a one-sided light has
  a black twin a millimetre behind it so its back is dark (the test: the back gets under 0.1% of
  the front, and the front is unchanged within the noise).
- **Materials come through `BakeContent::material`**, which a cook answers from its cooked
  materials; the command takes them from the bake file. No edge to `euc_materials`.
- **The cook command reads a world directory** (`manifest.mwm`, `<world>.manifest` since LGT-66, and files
  named by asset id):
  the form `eucalyptus-cook world hlod --out` writes, and what a packaged world unpacks to.

Still open:

- Run-time blending between a cell's time keys, and streaming the baked volumes and lightmaps
  as cell payloads with the receivers' `LightmapReceiver`s (a runtime work package; captures
  are LGT-27's).
- Spot lights in bake scenes (a cone in the tracer), and lights read from `entities` payloads
  once cooked entities carry a reflected pose.
- Alpha-tested casters bake as opaque (the material summary has no coverage), and an
  emissive-mesh light is baked as its material's emission; per-submesh materials wait for
  `MSTM` to carry more than one.
- Data layers: only base content is baked; a leaf cell covered only by a higher-level object is
  not baked.
- A cooked mesh does not record the resolution its generated UVs were laid out for, so receivers
  carry `uv_resolution` 0 (rects are not floored at half of it).
- No bench row for bake time yet: it is CPU-bound and scales with the cook's workers; the
  reference world (PROC-11) holds terrain and foliage but no static meshes, so it waits for a
  generated world with buildings.
- Person check (delegated, Decision Maker, 2026-11-29): met, the architect sign-off below, reviews/done-sweep/batch31-ruling.md Q2. The new peer edge `("euc_lighting_bake", "euc_world")` in `engine/layers.ron`
  (protected), named in both module specs.
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch31-ruling.md P7. The new cell payload kind `static_lighting` (`MSLG`) and its layout; a client
  that does not register it skips it (`unknown_kind_payloads`), and a ship cook may want to
  leave it out.
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch31-ruling.md P7. The defaults of the five `r.gi.bake_*` settings (2 m, 8 m, 32,768 probes,
  1,024 rays, 16 m).

Architect sign-off (delegated, Decision Maker, 2026-11-29, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `engine/layers.ron` `("euc_lighting_bake", "euc_world")` (18512cba, #782), approved, reviews/done-sweep/retro-b31-prs.md

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 4; the `MSLG` payload kind and the five `r.gi.bake_*` defaults decided as built (P7); record `reviews/done-sweep/LGT-22.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### LGT-35 The `light.bake` agent tool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | LGT-22 | done |

**Scope (outline).** The agent surface's `light.bake` (`{cells: [CellId], quality}` to a job
id, `asset.write`): starts LGT-22's cell bake of the session's cooked world in the cook farm,
with quality presets that set `r.gi.bake_rays_per_probe`, the lightmap samples and the capture
samples, and reports per cell how many steps came from the cache. Split from LGT-22, whose
cook side (the cell scene, the bake and `eucalyptus-cook light bake`) is done without it. It
touches the MCP crate's registration and job plumbing, which other work is changing, so it
waits for that work to land. Gate: a `light.bake` of one cell of a generated world gives the
bytes `eucalyptus-cook light bake` gives.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (Agent surface,
`light.bake`).

**Built.** `euc_lighting`: `LightBaker`, `light_bake_input` and `LightSurface::with_baker`, which offers `light_bake` (`asset.write`) beside the `light_*` tools (one namespace, so the bake comes from the crate above through a trait, as terrain's GPU capture does). `euc_lighting_bake` (`tools` feature): `ProjectBaker` over a project root, and `BakeQuality` with `cook_light_bake_at`, which `cook_light_bake` calls with `Project`, so the command's bytes are unchanged. `euc_engine_mcp` depends on `euc_lighting_bake` with `tools` (layer 3 below 6; no new edge in `layers.ron`) and registers the light surface with the baker. Input: `{world, bake, cells?, quality?, out?, payloads?}`, every path relative to the project and refused when it leaves it; output per cell its probe volumes, lightmaps, captures, steps, cache hits and double-cook mismatches, and the totals. Tests (`tests/light_command.rs`, `light_bake_tool`, with `--features tools`): `one_cell_gives_the_bytes_the_command_gives` (the gate: the command in one project and the tool in another, two caches, the same two files; a second tool run reads both steps from the cache), `a_quality_preset_sets_rays_and_samples`, `light_bake_needs_asset_write_and_stays_in_the_project`.

Deviations from the outline, for the reviewer:
- **No job id and no cook farm.** The engine server has no job queue and the asset pipeline no cook farm (asset-pipeline "Still to do"), so `light_bake` bakes to the end and returns the report. A bake of many cells at `high` can take minutes; the job form waits for job plumbing.
- **The world is a cooked folder in the project, not "the session's cooked world":** a session holds no cooked world. The tool takes the same `world` and `bake` inputs the command takes.
- **Presets** (rays a probe, samples a lightmap texel, samples a capture texel): `preview` 128/16/8, `standard` 1,024/256/64 (the bake's defaults), `high` 4,096/1,024/256, and `project` (the default) which changes nothing. Each preset is a different cache key, as any settings change is.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 6: MARK; built in #992 (`cbff1f76`); retro read, its code-pin rows and verify files approved in this ruling; the job form noted in APIPE-10; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

### LGT-36 Run-time blending between baked time keys

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-22, LGT-21, LGT-23, LGT-31 | done |

**Goal.** A game that bakes its cells at several times of day sees its baked lighting follow the
sun: the probes and the lightmaps the renderer reads are the two baked keys nearest the sun's
direction, blended by LGT-31's rule, so they agree with the relit reflection captures, which
already blend their sun terms that way. Only the two keys in use are on the GPU; a bake with one
key renders exactly as today. Filed by LGT-22 ("Still open": run-time blending between a cell's
time keys).

**Read first.** Module spec: "Baked fallback", "Global illumination", "Data formats and schemas"
(baked GI per cell and time key), Implementation status (LGT-21, LGT-22, LGT-23, LGT-31). In this
spec: the Built paragraphs of LGT-07 (`ProbeVolume`, `MPRB`), LGT-20 (the atlas: BC6H irradiance,
BC7 direction and mask), LGT-21 (the lightmap pass, `LightmapStore`, `LightmapFrame`), LGT-22
(`TimeKey`, `CellBake`: a probe volume and a lightmap per key), LGT-23 (the probes' shadow
channels) and LGT-31 (`sun_key_shares`, `CaptureLight`, the relight's scheduling). Time and
weather's Implementation status (`celestial`: the sun's direction at any game time, below the
horizon too). Code: `euc_lighting` `src/probes.rs`, `src/lightmap.rs`, `src/lightmap_pass.rs`,
`src/feature.rs` (`set_baked_probes`, `add_lightmap`, the probe upload in `prepare`,
`relight_captures`), `src/shaders.rs` (`LIGHTMAP_WGSL`), `src/captures.rs` (`sun_key_shares`),
`src/runtime_captures.rs` (the pattern for a compute pass); `euc_lighting_bake/src/cell.rs`
(`TimeKey`) and `tests/runtime.rs` (the lightmap rig).

**Decision: probes blended by a pass, lightmaps in the shader.** The two halves of baked GI have
different readers and different data, so they blend in different places:
- **Probes: a compute pass into the one probe buffer.** The probe buffer is read by the resolve,
  SSGI's fallback, forward surfaces, the lighting volume and run-time capture faces; blending
  where it is read would change every one of those shaders and their PSOs, and make each read
  pay twice. SH coefficients and the shadow channels' visibilities are linear, so a blend of the
  coefficients is exactly the blend of what any reader computes from them. The pass,
  `lighting.probe_blend`, writes `a·(1−w) + b·w` into `lighting.probes` from the two resident
  keys' buffers when the pair changes or the weight moves by `r.gi.probe_blend_step`: its cost
  is a read of two volumes and a write of one, once in a while, not per pixel.
- **Lightmaps: in the lightmap pass, from two bound keys.** The pass is their only reader. Its
  directional term (`E (0.5 + 0.5 n·q) / a`) is not linear in the texels, so a blend of texels
  is not the blend of the lighting; the shader evaluates each key and blends the results. The
  atlases stay BC6H and BC7: a blended resident texture would have to be uncompressed (8 + 4 + 4
  bytes a texel against 3; there is no GPU BC7 encoder), five times the memory, for a pass that
  costs a few texture reads a lightmapped pixel. A weight of 0 or 1 reads one key only, so the
  end keys and a single-key bake are the bake bit for bit, and cost what they cost today.
- **Keys and weight.** Each key is named by the unit direction toward the sun at the time it
  was baked (the sun's direction from the game's celestial model, below the horizon for a night
  key). The pair is the two nearest keys by angle and the weight is LGT-31's share
  (`sun_key_shares`), so probes, lightmaps and relit captures blend the same keys by the same
  weight. A held pair is kept until the best pair's farther key is nearer than the held pair's by
  `r.gi.time_key_hysteresis_deg`, so a sun that hovers over a key does not swap uploads each
  frame. The sun the blend follows is the one set with `set_key_sun`, else the first directional
  light; a game whose night light is the moon sets it from its clock.

**Change.** `euc_lighting`: new `src/time_keys.rs` (the pair rule, the keyed sets, the CPU
twins); `src/feature.rs` (the handle's calls, the probe keys' residency and the blend pass);
`src/lightmap_pass.rs` (keyed atlases: two resident keys an atlas, the second key's textures and
the weight per receiver); `src/shaders.rs` (`PROBE_BLEND_WGSL`; `LIGHTMAP_WGSL` reads a second
key); `src/settings.rs`; exports in `src/lib.rs`. New tests in `euc_lighting_bake/tests/
time_keys.rs` (the rig of `tests/runtime.rs`, two keys baked under two suns). Settings in
`lighting-gi.settings.ron`. No change to the bake, its steps or any cooked format.

**API.**

```rust
// euc_lighting::time_keys
pub const MAX_TIME_KEYS: usize = 8;
/// The two baked keys lighting a sun and the second's weight: `first·(1−w) + second·w`,
/// `first < second`; one key is `first == second`, weight 0.
pub struct KeyBlend { pub first: usize, pub second: usize, pub weight: f32 }
impl KeyBlend {
    pub fn single(key: usize) -> Self; pub fn keys(&self) -> [usize; 2];
    pub fn nearest(&self) -> Self;     // blending off: the key with the larger share
    pub fn reads(&self) -> Vec<usize>; // the keys a weight of 0 or 1 reads: one
}
/// LGT-31's rule over the keys `present` says are loaded.
pub fn key_blend(keys: &[Vec3], present: &[bool], to_sun: Vec3) -> Option<KeyBlend>;
/// The same, keeping `held` within `hysteresis_deg`.
pub fn held_key_blend(held: Option<KeyBlend>, keys: &[Vec3], present: &[bool], to_sun: Vec3,
                      hysteresis_deg: f32) -> Option<KeyBlend>;
/// The CPU twins: the probe pass's blend of two volumes' GPU entries, and the lightmap
/// pass's blend of two keys' texels for a shading normal.
pub fn blend_probe_entries(a: &[[f32; 4]], b: &[[f32; 4]], weight: f32) -> Vec<[f32; 4]>;
pub fn blend_lightmap_texel(a: LightmapSample, b: LightmapSample, weight: f32, n: [f32; 3])
    -> ([f32; 3], [f32; 4]);
pub struct LightmapSample { pub irradiance: [f32; 3], pub direction: [f32; 4], pub mask: [f32; 4] }
pub struct TimeKeyStats { pub probe_keys: Option<KeyBlend>, pub probe_blends: u64,
                          pub lightmap_keys: Vec<(LightmapId, KeyBlend)>,
                          pub key_uploads: u64, pub resident_keys: u32 }

impl LightingHandle {
    /// A baked probe volume per key (one cell's, all with the same grid, validity and shadow
    /// channels); one key is `set_baked_probes`.
    pub fn set_keyed_probes(&self, keys: &[Vec3], volumes: Vec<ProbeVolume>, points: &[LightKey])
        -> Result<(), LightingError>;
    /// A lightmap atlas per key (same size, rects and mask channels); one key is `add_lightmap`.
    pub fn add_keyed_lightmap(&self, keys: &[Vec3], lightmaps: Vec<Lightmap>, points: &[LightKey])
        -> Result<LightmapId, LightingError>;
    /// The direction toward the sun the blend follows; `None`: the first directional light's.
    pub fn set_key_sun(&self, to_sun: Option<Vec3>);
    pub fn time_key_stats(&self) -> TimeKeyStats;
}
```

**Steps.**
1. `time_keys.rs`: the pair and weight (from `sun_key_shares`), hysteresis, the twins.
2. Probes: the keyed set in the handle (key 0 is the volume the resolve's grid and channels
   come from), two resident key buffers, `lighting.probe_blend` (a compute pass before depth,
   once a frame) when the pair or the weight moves; a new key's buffer uploaded only when the pair
   takes it, the other freed.
3. Lightmaps: keyed atlases in `LightmapStore`, two keys' textures resident an atlas, uploaded
   when the pair changes; the lightmap pass binds the second key's three textures and reads the
   receiver's weight (its spare word); a plain atlas binds its own textures twice, weight 0.
4. Settings, the stats, docs.

**Tests.**
- `euc_lighting` unit (`time_keys.rs`): `blend_follows_lgt31_shares` (every direction of a
  sweep: the pair and weight are `sun_key_shares`' two keys and the second's share; on a key, one
  key; one key, always it); `absent_keys_are_skipped`; `hysteresis_holds_the_pair_near_a_key`
  (and at 0 is the plain rule); `probe_twin_end_keys_are_exact_and_the_midpoint_halves`;
  `lightmap_twin_blends_the_lit_values` (end keys exact, midpoint the mean of the two lit
  values, not the lit value of mean texels); settings parse.
- GPU (`euc_lighting_bake/tests/time_keys.rs`, the floor and box of `tests/runtime.rs` baked
  under two suns): `end_keys_reproduce_each_bake` (the lightmap target and the resolve's
  indirect light, which reads the probe buffer, at each end key bit for bit the single-key
  render of that bake);
  `midpoint_matches_the_cpu_twin` (lightmap texels against the twin of the two keys' texels,
  within LGT-21's bounds; the indirect light of the blended probes within one `f32` rounding of
  a render of the volume the CPU twin blends);
  `weight_follows_the_sun_like_relit_captures` (the stats' pair and weight for suns along the
  arc against `sun_key_shares`); `one_key_is_a_no_op` (a one-key set renders bit for bit as
  `set_baked_probes` and `add_lightmap`, and runs no blend pass); `only_two_keys_are_resident`
  (a sweep across four keys uploads each pair once and never holds more than two);
  `blend_off_takes_the_nearest_key`. Measured cost (the blend pass, the lightmap pass with and
  without a second key) printed and stated in the Built paragraph.

**Settings.** New, section "Global illumination", `live: true`: `r.gi.time_key_blend` (toggle,
on: off takes the nearest key alone), `r.gi.time_key_hysteresis_deg` (1°),
`r.gi.probe_blend_step` (1/256 of the weight).

**Done when.** `cargo test -p euc_lighting -p euc_lighting_bake`, `cargo run -p xtask --
check-settings`, `check-plan` and `cargo run -p xtask -- ci` pass.

**Review.** The decision above (where each half blends); `lighting.probe_blend` (a new compute
pipeline) and the change to `lighting.lightmap`'s layout and shader (a changed PSO, no material
hash); no change to any baked byte; a single-key set is bit for bit today's image.

**Later, streaming (LGT-37).** The blend asks only for the keys its pair names: `key_blend` and
`held_key_blend` take which keys are loaded, so when baked volumes and lightmaps arrive as cell
payloads the streamer loads the pair's keys (and may prefetch the next key along the arc), the
blend picks among loaded keys meanwhile, and a key's bytes on the CPU can be dropped once its GPU
copy is made.

**Built (review).** As above. `euc_lighting`: `src/time_keys.rs` (the pair rule, the twins,
`TimeKeyStats`), `src/probe_keys.rs` (the keyed probes' residency and `lighting.probe_blend`),
`src/lightmap_pass.rs` (keyed atlases), `src/shaders.rs` (`PROBE_BLEND_WGSL`, `LIGHTMAP_WGSL`),
`src/feature.rs` (`set_keyed_probes`, `add_keyed_lightmap`, `set_key_sun`, `time_key_stats`),
`src/settings.rs`. Tests: 5 unit tests in `time_keys.rs` and one in `settings.rs`; 6 GPU tests
and the ignored `measure_time_key_costs` in `euc_lighting_bake/tests/time_keys.rs`, about 8 s
in release on lavapipe. No bake, cooked format or cache key changed.

Provisional on: LGT-22, LGT-21, LGT-23 and LGT-31 (all `review`): the keys LGT-22 bakes, the
lightmap pass and atlas LGT-21 reads, the probes' shadow channels of LGT-23 and LGT-31's
`sun_key_shares`.

Choices made here, each for the long term of an open-source engine used by small and huge
games:

- **Probes blend in a pass, lightmaps in their shader** (the decision above). Measured on
  lavapipe (llvmpipe, Mesa 25.2.8; a software rasteriser on a shared CPU, not a budget figure):
  `lighting.probe_blend` over a 32,768-probe volume (LGT-22's most a cell) 1.41 ms, run only
  when the pair or the weight moves by `r.gi.probe_blend_step`; the lightmap pass over a 96²
  view 2.24 ms with one key read and 4.75 ms with two, which on lavapipe is the cost of decoding
  BC6H and BC7 in software twice. On a GPU the blend is a read of 9.4 MB and a write of 4.7 MB
  and the second key three filtered reads a lightmapped pixel; the alternative, blending
  lightmaps into resident uncompressed atlases, would hold 16 bytes a texel against 3 and still
  blend the directional term wrongly. A weight of 0 or 1 reads one key, so a sun on a key and a
  set with one key cost what they cost before.
- **The pair rule is LGT-31's**, over the keys a set has (`key_blend` calls `sun_key_shares`),
  so probes, lightmaps and relit captures pick the same keys at the same weight for the same sun.
  The pair is ordered by key index (`first < second`), so it does not swap roles at the
  midpoint. Beyond the end keys the two nearest still blend, as LGT-31 has it.
- **Keys are named by the direction toward the sun at their time**, not by an hour: the blend
  then needs no time-of-day model in lighting, works for any day arc, season or planet, and is
  the rule the captures use. The sun it follows is `set_key_sun`'s, else the first directional
  light's, so a game whose night light is a moon passes the sun's direction from its clock
  (`euc_weather::celestial` gives it below the horizon too).
- **Hysteresis on the pair, not the weight**: the held pair is kept until the best pair's farther
  key is nearer by `r.gi.time_key_hysteresis_deg` (1°), its weight still following the sun
  between its two keys; a sun hovering over a key does not upload keys back and forth. The probe
  buffer is blended again when the weight moves by `r.gi.probe_blend_step` (1/256) or reaches a
  key; lightmaps follow the weight every frame (it is a word in the receiver record, which held a
  spare zero).
- **Residency**: every key stays on the CPU (as `ProbeVolume`s and `Lightmap`s, as loaded); the
  GPU holds the pair's keys only, uploaded when the pair takes them and freed when it leaves
  them. A sweep across four keys uploads each key once a set and never holds more than two.
- **A keyed set must agree**: the same grid, validity and shadow channels for probes; the same
  size, rects and mask channels for atlases (LGT-22 bakes one cell's keys over one scene, so
  they do). A set that does not is refused.

Results on lavapipe: at each end key the lightmap target and the indirect light are the plain
single-key render bit for bit; at the midpoint (weight 0.5000001) the lightmap texels are the
twin of the decoded atlases within irradiance mean 0.0096%, worst 0.037% of the brightest, and
sun mask mean 0.00016, worst 0.0045 (LGT-21's bounds are 1% and 4%); the blended probes' image
is the render of the CPU twin's volume bit for bit (the bound allows one rounding).

Still open:

- Streaming the keys as cell payloads (LGT-37, filed). The pair rule already takes which keys
  are loaded, so a streamer loads the pair (and may prefetch the next key along the arc), and
  the CPU copy of a key can be dropped once it is on the GPU.
- The run time holds one probe volume, so one cell's keyed probes at a time; a volume per cell
  is LGT-37's.
- A key baked without a sun (`TimeKey::sun: None`, a night key) has no sun channel in its mask
  and probes, so a set that mixes it with sunlit keys is refused. A night key that bakes the
  moon as its sun keeps the channel; otherwise the bake would need to keep a sun channel in
  sunless keys of a set that has one (a change to LGT-22's bake).
- Between keys the sunlit patches cross-fade rather than move, as LGT-31's captures do; denser
  keys narrow it.
- No budget row: the probe blend runs only when the sun moves, and the second key's cost is in
  the lightmap pass, which has no row of its own yet.
- Person check (delegated, Decision Maker, 2026-11-29): approved, reviews/done-sweep/batch33-ruling.md P8; a project with a cooked PSO cache warms `lighting.lightmap` again, for the release note. **PSO changes (listed loudly)**. One new compute pipeline,
  `lighting.probe_blend` (a uniform record, two read-only storage buffers and the read-write
  probe buffer), made when a keyed volume first blends; **`lighting.lightmap`'s group 2 gains
  three textures (bindings 7 to 9) and its fragment shader reads a second key**, so that PSO
  changes. No material, G-buffer, resolve or forward shader changes, so **no material hash
  changes and no re-cook**.
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch33-ruling.md P8. The defaults of `r.gi.time_key_blend` (on), `r.gi.time_key_hysteresis_deg` (1°)
  and `r.gi.probe_blend_step` (1/256).
- Person check (delegated, Decision Maker, 2026-11-29): the run Carried to VER-23 (reviews/done-sweep/batch33-ruling.md P1); the costs Carried to VER-20 (reviews/done-sweep/batch33-ruling.md P2). The goldens and costs were measured on lavapipe only.
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 3, with `reviews/done-sweep/retro-b33-prs.md`; the PSO change and the defaults decided (P8); carries: the real-GPU run to VER-23 (P1), the costs to VER-20 (P2); record `reviews/done-sweep/LGT-36.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### LGT-37 Baked probe volumes and lightmaps streamed from cooked cells

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-22, LGT-36 | done |

**Goal.** A game whose world is baked by LGT-22 streams its baked lighting with its cells: as a
cell activates, its probe volumes and lightmap atlases come up with it, its lightmapped static
instances are placed in its atlas, and they go when it deactivates. Many cells are lit at once,
each by its own probes, found by position, with no visible seam where two cells meet. Only the
time keys LGT-36's pair names are read from disk and held. A game with one hand-placed volume,
one key or no streaming renders exactly as today. Filed by LGT-36 (LGT-22's other "Still open"
item; captures are LGT-27's).

**Read first.** Module spec: "Baked fallback", "Global illumination", "Data formats and schemas"
(baked GI per cell and time key), Integration points (world partition), Implementation status
(LGT-21, LGT-22, LGT-23, LGT-36). In this spec: the Built paragraphs of LGT-07 (`ProbeVolume`,
`MPRB`), LGT-21 (`Lightmap`, `MLMP`, `LightmapReceiver`, the lightmap pass), LGT-22 (`CellBake`,
`CellScene::receiver_instances`, the probe grid: probe centres half a spacing inside the cell's
footprint), LGT-23 (the probes' shadow channels and the lights they name) and LGT-36 (keys named
by the direction toward the sun, `held_key_blend` over the keys `present` says are loaded,
`lighting.probe_blend`, keyed atlases). World partition: `CellPayloadKind` (WPART-02),
`CellStreamer`'s reads (WPART-03: every payload of a cell is read before it activates),
`CellIo` and `PayloadRequest`, `HlodRuntime`'s own reads of proxy payloads (WPART-09, WPART-32:
a subsystem reading payloads the cell does not), `ManifestBuilder::add_payload` and
`HlodBuild::add_to_manifest` (the pattern for a bake adding payloads). Renderer:
`euc_world_render::statics` (`WorldStatics`, the pattern for a payload kind that stages and a
`sync` that applies), `forward_light` (`ForwardProbeGrid`, the twin `probe_sh`) and
`FORWARD_LIGHT_WGSL` (`fwd_probe_sh`, `fwd_probe_sun`). Code: `euc_lighting` `src/probes.rs`,
`src/probe_keys.rs`, `src/lightmap_pass.rs`, `src/feature.rs` (the probe upload, the uniform),
`src/shaders.rs` (`probe_sh`, `probe_shadow`).

**The readers.** LGT-36 counted five readers of the probe buffer: the resolve, SSGI's fallback,
the lighting volume and run-time capture faces (all through lighting's `probe_sh` and
`probe_shadow`), and forward surfaces (the renderer's `fwd_probe_sh` and `fwd_probe_sun`, which
the fog, VFX, translucent and character shaders include). Two WGSL functions in each crate and
the renderer's CPU twin are the whole read side.

**Decision: a volume per cell, paged in one buffer, found by a table at its head.** Three
layouts were weighed:
- **One volume over the union of active cells** (what the readers read today), resampled to the
  finest spacing. Memory grows with the box around the active cells, not with the cells: a
  512 m × 512 m × 64 m active area at 2 m is 2.1 M probes, 302 MB, most of it air or cells
  baked at 8 m. Rejected for large worlds.
- **A buffer or texture per cell.** Every reader would bind a variable number of resources:
  a pipeline layout change in five readers across four crates, bounded by binding limits (and
  WebGPU has no bindless). Rejected.
- **Paged (chosen).** Each cell keeps its own grid and spacing and is placed in a page of the
  one probe buffer the readers already bind. The buffer's head is a table over the leaf-cell
  grid of the active area; each table entry names its cell's page, and each page starts with a
  three-entry header (origin, spacing, dims, the shadow channels' lights). A reader finds the
  page by position (one read), reads its header (three reads) and samples its grid as today.
  Memory is the active cells' probes plus 16 bytes a table entry and 48 a page; no pipeline
  layout changes (same bindings, a flag in the existing uniform words), only shader text. A
  single volume keeps today's flat layout bit for bit.

**Seams.** A cell's probe centres sit half a spacing inside its footprint (LGT-22), so a point
in the border band is outside its own grid's interpolation range. In the paged layout a point
up to half a spacing outside its page's grid along x or z blends its page's clamped sample with
the neighbouring page's clamped sample, by the distance from the border (half and half on it);
a missing neighbour gives its weight back. Both sides compute the same mixture at the border,
so the lighting is continuous across it; the cost is up to four page samples only in the band.
Vertically, a page clamps within half a spacing of its grid and gives no probes beyond, as the
flat volume does. The shadow channels blend the neighbour's visibility of the same light (1
where the neighbour has no channel for it), in the channels of the point's own page.

**Decision: payloads.** Two cell payload kinds, both written by the bake beside the cell's other
payloads:
- `baked_lighting` (`MBLC`), one per baked cell, small, read with the cell: the cell's key
  directions, its probe grid (origin, spacing, dims, shadow channels), its atlas layout (size,
  rects, mask channels), its receivers (each lightmapped instance's index in the cell's
  `static_meshes` payload and its rect) and casters (the cell's other static instances), the
  static lights its channels name (cell and index in that cell's `static_lighting`, and
  position), and per key the asset of that key's payload.
- `baked_lighting_key` (`MBLK`), one per cell and key: that key's `MPRB` volume and `MLMP` atlas.
  World partition does not read it with the cell: a new `WorldPartition::defer_payload_kind`
  names kinds whose payloads their reader requests itself through the game's `CellIo`, as the
  HLOD runtime reads its proxies. The streamer requests only the keys the pair names.

One key payload holds both halves because the pair rule is shared: the probes and the atlas of a
key are always wanted together, so one read serves both.

**Decision: where it runs.** The streaming runtime is `euc_world_render::baked_lighting`, beside
`WorldStatics` (it needs the statics' instance ids to place receivers, world partition's API and
lighting's handle): a new peer edge `("euc_world_render", "euc_lighting")` (a Person check).
The payloads' codecs are in `euc_lighting` (`baked_cells.rs`), which the bake already depends
on; `euc_lighting` gains no dependency.

**Residency.** Per active cell: the index always; on the CPU the keys of the pair the sun names
(over every key) and, while the new pair loads, the keys the blend still reads; the blend picks
among loaded keys (`present`), so it never reads a key that is not there. On the GPU lighting
keeps at most the pair (LGT-36). A key leaves the CPU once neither the wanted pair nor the
blend names it. A deactivating cell's page, atlas, receivers and outstanding reads go in the
same sync; GPU buffers are freed through the device, which keeps them until the frames that
read them finish, and a page freed this frame is written for another cell only by a later
write, which the queue orders after the passes already submitted.

**Change.**
- `euc_lighting`: new `src/baked_cells.rs` (the two payloads); new `src/probe_pages.rs` (the
  paged layout, its CPU twin, the page allocator, each page's keys); `src/feature.rs` (cell
  probe sets in the handle, the paged upload, the uniform flag, per-page blends);
  `src/probe_keys.rs` (a blend writes at a page's offset); `src/lightmap_pass.rs` (a keyed atlas
  whose keys load and unload); `src/shaders.rs` (`probe_sh` and `probe_shadow` read pages;
  `PROBE_BLEND_WGSL` takes the offset); `src/lib.rs`.
- `euc_renderer`: `forward_light.rs` (`ForwardProbeGrid::paged`, the flag, the twin reads pages);
  `shaders.rs` (`fwd_probe_sh`, `fwd_probe_sun` read pages).
- `euc_world`: `WorldPartition::defer_payload_kind`; the streamer skips deferred kinds.
- `euc_world_render`: new `src/baked_lighting.rs`; `WorldStatics::instance` (an instance by its
  payload index); `Cargo.toml` gains `euc_lighting`.
- `euc_lighting_bake`: new `src/cell_payloads.rs` (`baked_cell_payloads`); `CellScene` and
  `CellBake` keep the channel lights' sources; `eucalyptus-cook light bake --payloads` writes the
  payloads into the world directory; the bake file's keys take `to_sun`.
- `engine/layers.ron`: the peer edge above. Settings in `lighting-gi.settings.ron`.

**API.**

```rust
// euc_lighting::baked_cells
pub const BAKED_LIGHTING_NAME: &str = "baked_lighting";
pub const BAKED_LIGHTING_KEY_NAME: &str = "baked_lighting_key";
pub struct BakedChannelLight { pub cell: u64, pub index: u32, pub position: WorldPos }
pub struct BakedReceiver { pub instance: u32, pub rect: u32 }
pub struct BakedCellLighting {
    pub keys: Vec<Vec3>,                    // toward the sun at each key's time
    pub key_assets: Vec<u128>,              // each key's `baked_lighting_key` payload
    pub probes: Option<BakedProbeGrid>,     // origin, spacing, dims, validity, channels
    pub lightmap: Option<BakedAtlasLayout>, // size, rects, mask channels
    pub receivers: Vec<BakedReceiver>, pub casters: Vec<u32>,
    pub channel_lights: Vec<BakedChannelLight>,
}
pub struct BakedKeyLighting { pub probes: Option<ProbeVolume>, pub lightmap: Option<Lightmap> }
// encode/decode on both; decode checks a key against its cell (`BakedCellLighting::check_key`).

// euc_lighting::LightingHandle
pub fn set_probe_cell(&self, cell: u64, desc: ProbeCellDesc) -> Result<(), LightingError>;
pub fn set_probe_cell_key(&self, cell: u64, key: usize, volume: Option<ProbeVolume>)
    -> Result<(), LightingError>;
pub fn remove_probe_cell(&self, cell: u64);
pub fn add_streamed_lightmap(&self, keys: &[Vec3], layout: Lightmap, points: &[LightKey])
    -> Result<LightmapId, LightingError>;    // no key loaded yet
pub fn set_lightmap_key(&self, id: LightmapId, key: usize, lightmap: Option<Lightmap>)
    -> Result<(), LightingError>;
pub fn probe_page_stats(&self) -> ProbePageStats;
pub fn probe_cell_keys(&self, cell: u64) -> Option<Vec<bool>>;
pub fn probe_cell_volume(&self, cell: u64, key: usize) -> Option<ProbeVolume>;
// TimeKeyStats gains `to_sun`, the direction the keys followed last frame.
// euc_lighting::probe_pages: PageTable, PagedCell, PagedProbes (the layout built at once and
// its CPU read, through the renderer's twin); Lightmap::layout (an atlas without texels).
pub struct ProbeCellDesc {
    pub footprint_min: WorldPos, pub footprint_max: WorldPos, // the leaf cell on x and z
    pub keys: Vec<Vec3>, pub points: Vec<LightKey>,
}

// euc_renderer::forward_light
pub struct ForwardProbeGrid { pub origin: Vec3, pub spacing_m: f32, pub dims: [u32; 3],
                              pub paged: bool }

// euc_world
impl WorldPartition<B> { pub fn defer_payload_kind(&mut self, name: &str); }

// euc_world_render::baked_lighting
pub struct WorldBakedLighting; // Clone: the kind and the client's copy share it
impl WorldBakedLighting {
    pub fn new() -> Self;
    /// Registers the index kind and defers the key kind.
    pub fn register<B>(&self, partition: &mut WorldPartition<B>) -> Result<(), WorldError>;
    /// Once a tick after the partition's update and `WorldStatics::sync`: reads and drops keys,
    /// places and removes pages, atlases and receivers.
    pub fn sync<B>(&self, partition: &WorldPartition<B>, io: &mut dyn CellIo,
                   lighting: &LightingHandle, statics: &WorldStatics,
                   lights: &mut dyn FnMut(&BakedChannelLight) -> Option<LightKey>);
    pub fn counters(&self) -> BakedLightingCounters;
}
pub fn receiver_key(cell: CellId, instance: u32) -> u64; // top bit set: the streamer's keys
impl WorldStatics {
    /// The instance of payload mesh `index` once spawned, and the set's generation.
    pub fn instance(&self, cell: CellId, layer: Option<DataLayerId>, index: u32)
        -> Option<(InstanceId, u64)>;
}

// euc_lighting_bake::cell_payloads
pub struct CellPayload { pub cell: CellId, pub record: PayloadRecord, pub bytes: Vec<u8> }
pub fn baked_cell_payloads(world: AssetId, bake: &CellBake, keys: &[Vec3])
    -> Result<Vec<CellPayload>, BakeError>;
pub fn key_directions(keys: &[TimeKey], to_sun: &[Option<Vec3>]) -> Result<Vec<Vec3>, BakeError>;
// CellScene gains caster_instances and point_sources; CellBake caster_instances and
// channel_lights.
```

**Steps.**
1. `baked_cells.rs`: both layouts (version 1, magic and version first, little endian), one
   valid encoding, damaged bytes refused without panicking; `check_key` refuses a key whose grid,
   validity, channels, size or rects differ from the cell's.
2. `cell_payloads.rs`: per baked cell an index and a key payload per key, asset ids derived from
   the world's (`baked_lighting/<cell>` and `baked_lighting/<cell>/<key>`), in cell then key
   order; `light bake --payloads` writes them as `<asset id>.mblc` and `.mblk`.
3. `defer_payload_kind`: the streamer never requests a deferred kind's payloads; the HLOD
   runtime's content counts ignore them as they ignore proxies.
4. `probe_pages.rs`: the table over the leaf grid of the cells' footprints (all the same size,
   on one lattice; refused otherwise), first-fit pages in the probe buffer, the buffer grown (and
   the pages packed again) when a page does not fit; the CPU twin `ProbePages::sample` and
   `sample_shadow` as the shaders read; per page the keys loaded, the held pair and a blend at
   the page's offset (`lighting.probe_blend`, one dispatch a page that moved).
5. Shaders and the renderer's twin: the paged branch of `probe_sh`, `probe_shadow` (returning
   the page's lights), `fwd_probe_sh`, `fwd_probe_sun`, behind a new flag; the flat branch is
   the old text.
6. Keyed atlases whose keys load and unload: the pair over every key for residency, the blend
   over loaded keys; an atlas with no key loaded draws nothing (probes light its receivers).
7. `baked_lighting.rs`: the kind stages decoded indexes; `sync` places a page (`set_probe_cell`)
   and an atlas (`add_streamed_lightmap`) per active cell, requests the wanted keys through the
   `CellIo` (at most `r.gi.stream_key_reads` outstanding), hands each loaded key to both, places
   receivers once the statics' instances exist (`set_receiver`, keys from the cell and index),
   and takes all of it out as the cell deactivates (cancelling its reads).
8. Settings, stats, docs.

**Tests.**
- `euc_lighting` unit: `baked_cells.rs` (`payloads_read_back_and_refuse_damage`,
  `a_key_must_match_its_cell`); `probe_pages.rs` (`table_finds_each_cells_page`,
  `a_single_page_samples_as_its_volume` (the twin against `ProbeVolume::sample` inside the
  grid), `the_border_is_continuous` (both sides of a border and a four-cell corner agree at the
  border; without the band blend they differ by the step), `pages_pack_and_free`,
  `shadow_channels_follow_the_pages_lights`). The twin is the renderer's
  `forward_light::twin` (`probe_sh`, `probe_sun`, `paged_visibility`), which `PagedProbes` reads
  through.
- GPU (`euc_lighting/tests/probe_pages.rs`, a reader that runs `fwd_probe_sh` and `fwd_probe_sun`
  at given points through the forward contract): `the_paged_reader_matches_its_twin` (three
  cells at three spacings, seams on and off, the sun channel live under baked casters, against
  `PagedProbes` of the same volumes), `cells_come_go_and_blend_their_keys` (no key, one key each,
  a blend at the midpoint against `blend_probe_entries`, blending off, a cell removed and placed
  again in the freed room, twelve more cells forcing a repack, and back to the flat volume),
  `a_key_must_match_its_cell`. `euc_lighting/tests/forward.rs`:
  `paged_probes_match_between_resolve_and_forward` (the pane over four pages at two spacings
  drawn translucent matches its opaque twin, so the resolve's `probe_sh` reads pages as forward
  does); the flat tests unchanged.
- `euc_world` (`tests/activation.rs`): `a_deferred_kind_is_not_read_with_its_cell`.
- `euc_world_render` (`tests/baked_lighting.rs`, a generated world of four 16 m leaf cells in a
  row: ground tiles, a lightmapped wall crossing a border, a lamp; baked at three keys by
  `CellBaker` through a scratch cache and written by `baked_cell_payloads` into a
  `ManifestBuilder` world, streamed through `ScriptedIo`):
  `cook_to_runtime_round_trip` (every active cell's page samples as its bake's volume for the
  pair's key; its atlas and receivers are placed); `cells_load_and_unload_their_keys` (a source
  walked along the row: active cells hold pages and atlases, inactive ones nothing; the reads
  are only of active cells' pair keys); `a_sun_sweep_keeps_two_keys_resident` (never more than
  two keys on the GPU a cell, at most three on the CPU during a swap, every key read once a
  sweep); `eviction_mid_read_and_mid_blend_is_safe` (the sun jumps, the source leaves while the
  reads are in flight: they are cancelled and the cells' lighting removed; back again, the cells
  blend their new pair); `lookup_at_cell_borders` (the twin over the baked cells is continuous
  across each border, and the step without the blend is printed);
  `the_cook_is_the_same_bytes_on_any_worker_count` (1 and 4 workers, every payload and the
  manifest byte for byte).
- `euc_lighting_bake` (`tests/light_command.rs`): `--payloads` writes the payloads, twice the
  same bytes.
- `measure_probe_pages` (ignored, `bench::exclusive()`): memory against the union volume, and
  the resolve's time flat against paged over the same probes, printed for the Built paragraph.

**Settings.** New, section "Baked lighting", `live: true`: `r.gi.stream_key_reads` (outstanding
key reads, 8), `r.gi.probe_page_seams` (toggle, on: blend across cell borders).

**Done when.** `cargo test -p euc_lighting -p euc_lighting_bake -p euc_renderer -p euc_world
-p euc_world_render`, `cargo run -p xtask -- check-deps`, `check-server`, `check-settings`,
`check-plan` and `cargo run -p xtask -- ci` pass.

**Review.** The storage decision and its numbers; **the shader changes** (`probe_sh`,
`probe_shadow`, `fwd_probe_sh`, `fwd_probe_sun`, `PROBE_BLEND_WGSL`): no pipeline layout
changes, but every PSO that includes them recompiles, and modules that include
`FORWARD_LIGHT_WGSL` change hash; the payload layouts (version 1); no bake step's version or
bytes change; the new peer edge; a flat volume and a one-key set are bit for bit today's.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Baked fallback", "Data
formats and schemas").

**Built.** As above. `euc_lighting`: new `src/baked_cells.rs` (`MBLC`, `MBLK`) and
`src/probe_pages.rs` (the table, `PagedProbes`, the run-time `ProbePages`: allocator, per-page
keys and blends); `src/feature.rs` (`set_probe_cell`, `set_probe_cell_key`, `remove_probe_cell`,
`probe_cell_keys`, `probe_cell_volume`, `probe_page_stats`, `add_streamed_lightmap`,
`set_lightmap_key`; the paged upload and uniform), `src/lightmap_pass.rs` (keys that load and
unload), `src/lightmap.rs` (`Lightmap::layout`), `src/time_keys.rs` (`TimeKeyStats::to_sun`),
`src/shaders.rs`, `src/settings.rs`. `euc_renderer`: `forward_light.rs` (`ForwardProbeGrid::paged`,
`FORWARD_FLAG_PROBES_PAGED`, the page constants, the twin's paged reads) and `shaders.rs`.
`euc_world`: `WorldPartition::defer_payload_kind`, `CellStreamer::defer_kind`. `euc_world_render`:
new `src/baked_lighting.rs`, `WorldStatics::instance`. `euc_lighting_bake`: new
`src/cell_payloads.rs`, `CellScene`/`CellBake` keep casters and the channel lights' sources,
`light bake --payloads` and the bake file's `world` and per-key `to_sun`. Tests: 7 new unit tests
in `euc_lighting` (`baked_cells.rs` 2, `probe_pages.rs` 5), 3 GPU tests in
`euc_lighting/tests/probe_pages.rs` and the ignored `measure_probe_pages`, 1 in
`tests/forward.rs`, 1 in `euc_world/tests/activation.rs`, 6 in
`euc_world_render/tests/baked_lighting.rs` and a unit test in `baked_lighting.rs`, 1 in
`euc_lighting_bake/tests/light_command.rs`.

Provisional on: LGT-22 and LGT-36 (both `review`): the cell bake whose results are written, and
the keyed blend the pages and atlases follow; through them LGT-07, LGT-20, LGT-21, LGT-23 and
LGT-31 (`review`).

Choices made here, each for the long term of an open-source engine used by small and huge games:

- **A volume per cell, paged in the one probe buffer, found by a table at its head** (the
  decision above). Measured: 25 cells of 128 m with 32 m of content height, the middle nine at
  2 m (LGT-22's budget, 32,768 probes a cell) and the rest at 8 m, take 45.4 MB paged against
  250.7 MB for one volume over their union at 2 m (and the union grows with the box around the
  active cells, not the cells). The table is 16 bytes a leaf cell of the active area and a page's
  header 48 bytes. The lookup is one table read and three header reads before the corners a flat
  volume reads; on lavapipe (llvmpipe, a software rasteriser on a shared CPU: a comparison, not a
  budget figure) `lighting.resolve` over a 256² view of ground lit by one 16 m cell took a median
  1.95 ms flat and 3.59 ms paged (before a single-page fast path 2.03 and 4.39 ms). A small
  single-level game that places one volume with `set_probes` keeps the flat layout and its
  shaders' flat branch, bit for bit as before.
- **Seams: the neighbour blended within half a spacing of a border.** A cell's probe centres
  sit half a spacing inside its footprint, so without the blend each cell holds its edge probes
  and the light steps at the border; with it both sides read the same mixture there. On the
  test world (16 rays a probe, cells at 4 m and 8 m) the largest step in irradiance across a
  border is 65.2% of the light without the blend and 0.033% with it (the residue is the 1 mm the
  test steps across). `r.gi.probe_page_seams` turns it off. Shadow channels blend the
  neighbour's visibility of the same light (1 where it has no channel for it), in the channels
  of the point's own page, since cells name different lights in their channels.
- **Two payload kinds**, an index read with the cell and a payload a key read only when wanted,
  not a kind for probes and another for lightmaps: the pair rule is shared, so a key's probes
  and atlas are always wanted together and one read serves both; the index (a few hundred bytes)
  says which keys exist and how they are named before any key is read.
- **Deferred kinds in world partition** (`defer_payload_kind`), a generic mechanism rather than
  lighting reading files of its own: the key payloads stay manifest payloads (counted, packaged,
  addressed by asset like every other), and the streamer reads them through the game's `CellIo`
  as the HLOD runtime reads its proxies. Module rule 5 holds: `euc_world` names no lighting type.
- **The streamer lives in `euc_world_render`**, beside `WorldStatics`, whose instances it places
  as receivers (`WorldStatics::instance` maps a payload index to its instance and generation, so
  receivers follow a respawned set). A new peer edge, `euc_world_render → euc_lighting`;
  `euc_lighting` gains no dependency and knows no cell type (cells are its caller's `u64` keys).
- **Residency**: the CPU holds the pair the sun names over every key and, while a key of a new
  pair is being read, the keys it has, so lighting's blend (over loaded keys, LGT-36's `present`)
  never reads a key that is gone; once the pair is in, the rest go. On the sweep test a cell
  never held more than three keys on the CPU or two on the GPU, and read each key once. Lighting
  writes a page that sits on one key straight from the CPU (no GPU key buffers), so between
  blends a cell holds nothing on the GPU beyond its page. A deactivating cell's reads are
  cancelled and its page, atlas and receivers removed in the same sync; GPU buffers go through
  the device, and a freed page is written for another cell only by a later queue write.
- **Receivers under keys with the top bit set** (`receiver_key`: a mix of the cell and the
  instance index), in the handle's caller-keyed receiver map; a game's own keys keep the top
  bit clear.
- **Channel lights are named by their source** (the cell and index in its `static_lighting`
  payload, and the position), and the game maps them to its run-time lights in `sync`'s
  callback; an unknown light gets a key no light has, so its channel shadows nothing and the
  light keeps its dynamic shadow.
- **Determinism**: the payloads are a pure function of the bake's results, which the cache keys
  and the double-cook checks; no cook step was added, and **no cook step's version or bytes
  changed** (`euc.lighting.probe_bake`, `lightmap_bake`, `capture_bake` as before). The two
  layouts are version 1 (`BAKED_CELLS_VERSION`), with one valid encoding each. The manifest
  format is unchanged; a client that registers no baked lighting reads the key payloads as
  unknown kinds (as before for any unregistered kind).

Still open:

- The table is over the ground plane; vertical slabs (WPART-18) would need a table layer a
  slab. Data layers carry no baked lighting (LGT-22 bakes base content only).
- A real-GPU number for the paged lookup; on lavapipe it is 1.8× the flat read over a page.
- The prefetch of the next key along the arc (the outline's "may"): the streamer loads the pair
  only, and a new pair blends in once read (a few ticks of the old pair).
- No budget row: the cost is in the resolve's existing time and the key reads.
- The CPU copy of a key could be dropped once its page is written (LGT-36's note); kept, so a
  pair that comes back needs no read.
- Person check (delegated, Decision Maker, 2026-12-08): approved, reviews/done-sweep/batch39-ruling-a.md Q4. Person check: **PSO changes (listed loudly)**. The shader text of every pipeline that
  includes lighting's `probe_sh`/`probe_shadow` (the resolve, SSGI, the lighting volume, run-time
  capture faces) or the renderer's `FORWARD_LIGHT_WGSL` (translucent surfaces, fog, VFX,
  characters' translucent pass and forward material modules) changes, and
  `lighting.probe_blend`'s shader reads an offset word; **no pipeline layout or binding
  changes**. **Material hashes: Translucent and Particle material modules include `FORWARD_LIGHT_WGSL`, so their hashes change and their cooked PSO payloads must be cooked again; opaque Surface and Decal modules do not change (`other_modules_hash_as_before` passes).**
- architect approval (delegated, Decision Maker, 2026-12-08) of the `layers.ron` peer edge `("euc_world_render", "euc_lighting")`: given, reviews/done-sweep/batch39-ruling-a.md Q2b. Person check: the new peer edge `("euc_world_render", "euc_lighting")` in `engine/layers.ron`
  (protected), named in the lighting spec's Integration points.
- Person check (delegated, Decision Maker, 2026-12-08): approved, reviews/done-sweep/batch39-ruling-a.md Q3. Person check: the new payload kinds `baked_lighting` (`MBLC`) and `baked_lighting_key`
  (`MBLK`) and their layouts; `WorldPartition::defer_payload_kind` in world partition's API.
- Person check (delegated, Decision Maker, 2026-12-08): decided, reviews/done-sweep/batch39-ruling-a.md P5. Person check: the defaults of `r.gi.probe_page_seams` (on) and `r.gi.stream_key_reads` (8).
- (Carried to VER-20, batch39-ruling-a.md P2, and VER-23, batch39-ruling-a.md P1.) Person check: the costs were measured on lavapipe only.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The agent board was not updated: the `eucalyptus` MCP server does not connect here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-a.md` row 5; record `reviews/done-sweep/LGT-37.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`. Carried to VER-20 and VER-23: see its Person-check lines.

### LGT-23 Baked shadows for every receiver

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-21, LGT-20 | done |

**Goal.** Under `r.shadow.method = baked` every surface keeps its static shadows, not only the
lightmapped ones. LGT-21 leaves baked casters out of the sun's cascades and the masked lamps'
maps, so today a surface without a lightmap (a character, a dynamic prop, a caster-only
instance, a translucent pane, a lightmapped mesh drawn at a coarser LOD) sees only dynamic
casters: a character under a baked roof stands in sunlight. The probe bake now bakes, beside
each probe's light, the visibility of the same static lights a lightmap's mask holds (the sun,
then the first point lights; four channels), point-sampled at the probe by LGT-07's tracer. The
resolve multiplies a light's shadow by the probes' visibility on pixels without a lightmap, the
forward-lighting contract gives translucent surfaces the sun's, the lighting volume (LGT-16)
gives its cells the same, and the lightmap pass draws a receiver at every LOD whose second UV
set holds the atlas layout, keeping the fragments whose `gbuffer.ids` names that slot and LOD.
Filed by LGT-21.

**Read first.** Module spec: "Shadows", "Baked fallback", "Phase 2 path" (the resolve, light
probes, the names it publishes), What to build 15 and 18, invariant 1. LGT-07's, LGT-20's and
LGT-21's work packages and Built paragraphs in this spec (the probe step and its pinned bytes,
the mask's channels: the sun, then the bake scene's first point lights; the lightmap pass, the
channel table, baked casters leaving only the maps of the lights a lightmap holds). LGT-16's
Built paragraph (the volume's sun share). `euc_lighting`: `src/probes.rs` (`ProbeVolume`,
`MPRB`, `gpu_coefficients`, `sample`), `src/lightmap_pass.rs`, `src/lightmap.rs`,
`src/feature.rs` (prepare, the uniform, the forward publication), `src/shaders.rs`
(`COMMON_WGSL`'s `Lighting`, `AMBIENT_WGSL`'s `probe_sh`, `VOLUME_WGSL`, `RESOLVE_WGSL`,
`LIGHTMAP_WGSL`). `euc_lighting_bake`: `src/lib.rs` (`bake_probe`, `assemble`),
`src/lightmap.rs` (the mask's channels), `tests/cook.rs`, `tests/goldens.rs`,
`tests/runtime.rs`. Renderer: `forward_light.rs` (`FORWARD_PROBES`' layout, `ForwardViewLight`,
the flags, `twin`), `shaders.rs` (`fwd_direct`, `fwd_probe_sh`, `gbuffer_pixel`'s
`ids = slot + 1 | lod << 28`), `mesh.rs` (`Geometry::lods`, `lod_range`). Asset pipeline:
`simplify_mesh` (kept vertices keep every stream, so a LOD simplified from a lightmapped mesh
keeps its `uv1`).

**Change.** `euc_lighting`: `src/probes.rs` (the shadow channels on `ProbeVolume`, `MPRB`
version 2, `sample_shadow`, the channels in the GPU coefficients' `w`); `src/lightmap.rs`
(`LightmapReceiver::lods`, `with_lods`); `src/lightmap_pass.rs` (a draw per LOD, the frame's
masked lights, the probe channel table); `src/feature.rs` (`set_baked_probes`, the uniform's
`probe_lights`, `FLAG_PROBE_SHADOW`, the forward flag); `src/shaders.rs` (`probe_shadow`, the
resolve and the volume read it, the lightmap pass tests the LOD). `euc_lighting_bake`:
`src/lib.rs` (the channels baked per probe, `PROBE_BAKE_STEP_VERSION` 2), new
`tests/baked_shadows.rs` (GPU), `tests/cook.rs` (repinned), `tests/goldens.rs` (visibility
against the reference). `euc_renderer`: `forward_light.rs` (`ForwardViewLight::probe_sun_shadow`,
`FORWARD_FLAG_PROBE_SUN_SHADOW`, `FORWARD_PROBES`' documented layout, `twin::probe_sun`),
`shaders.rs` (`fwd_probe_sun`, read by `fwd_direct`). Docs: the module spec's Implementation
status and "Phase 2 path", this build spec, `progress.md`. No new setting, crate or
`layers.ron` edge.

**PSO and format changes (loud).**
- **Every forward pipeline's shader changes**: `FORWARD_LIGHT_WGSL` gains `fwd_probe_sun` and
  `fwd_direct` calls it, so the PSO hash of every translucent material, particle and other
  forward pass that includes it changes (one source rebuild each; no binding or layout change,
  the probe buffer is the one already bound at group 2 binding 7).
- **Every lighting PSO's shader changes**: the `Lighting` uniform grows by one `vec4<u32>`
  (`probe_lights`, 848 to 864 bytes) and the resolve, the volume and the lightmap pass read new
  code. No bind group layout changes.
- **The probe bake's bytes change** for scenes with a sun or point lights: `MPRB` version 2
  carries the channels, `PROBE_BAKE_STEP_VERSION` goes to 2 and every cooked probe volume
  re-bakes once. A volume with no channels (no static lights, or `bake_probes`, the editor's
  preview) still writes version 1, byte for byte as before; version 1 still loads.
- The G-buffer, mesh and material formats, the material and G-buffer pipelines and the
  lightmap format (`MLMP`) do not change.

**API.**

```rust
// euc_lighting::probes
pub const PROBE_VERSION: u32 = 2;           // written only when a volume has shadow channels
pub const PROBE_SHADOW_LIGHTS: usize = 4;   // = lightmap::SHADOW_MASK_LIGHTS
pub struct ProbeVolume {
    /* origin, spacing_m, dims, probes, valid as before */
    pub shadow_sun: bool,                   // channel 0 is the sun
    pub shadow_points: u32,                 // point lights in the channels after the sun
    pub shadow: Vec<[f32; 4]>,              // per probe, 0..=1; empty without channels
}
impl ProbeVolume {
    pub fn shadow_channels(&self) -> usize;
    pub fn sample_shadow(&self, p: WorldPos) -> Option<[f32; 4]>; // the twin of probe_shadow
}
// euc_lighting
impl LightingHandle {
    /// A volume and the lights its point channels hold; refused when `points` does not match.
    pub fn set_baked_probes(&self, probes: ProbeVolume, points: &[LightKey])
        -> Result<(), LightingError>;
}
pub struct LightmapReceiver { pub instance, pub lightmap, pub rect,
    pub lods: u32 }                         // LODs, finest first, whose uv1 holds the layout
impl LightmapReceiver { pub fn with_lods(self, lods: u32) -> Self; }  // new/caster: u32::MAX
// euc_renderer::forward_light
pub const FORWARD_FLAG_PROBE_SUN_SHADOW: u32 = 16;
pub struct ForwardViewLight { /* ... */ pub probe_sun_shadow: bool }
pub mod twin { pub fn probe_sun(view: &ForwardViewLight, probes: &[[f32; 4]], p: Vec3) -> f32; }
```

**Steps.**
1. Format. `ProbeVolume` gains the channels, in the lightmap mask's order. `to_bytes` writes
   version 1 when there are none, else version 2: version 1's bytes, then a byte for the sun
   channel, a byte for the point channels and four unorm bytes a probe (round to nearest).
   `from_bytes` reads both, refuses more than four channels, and never panics.
2. GPU. `gpu_coefficients` puts channel `k` in the `w` of coefficient `k + 1` (coefficient 0's
   `w` stays validity; with no channels every other `w` is still 0). `probe_shadow(p)` in
   `AMBIENT_WGSL` blends those `w`s with `probe_sh`'s weights over the valid probes, and
   `sample_shadow` is its CPU twin.
3. Bake. `bake_probe` traces one shadow ray a channel from the probe's position (the sun, then
   the first `4 − sun` point lights, as the lightmap bake picks them) through the same BVH; a
   probe holds 0 or 1 a channel, and the trilinear blend gives the shadow's edge the probes'
   resolution. Bytes stay strict; `PROBE_BAKE_STEP_VERSION` 2, repinned.
4. Which lights. In prepare, the lights whose maps leave baked casters out this frame (the sun
   when a receiver's lightmap holds it, the lamps likewise) are the masked lights. The probe
   channel table (`Lighting.probe_lights`: 0, `LIGHTMAP_SUN` or `slot + 1`) names a channel's
   light only when the volume holds it and it is masked, so a light whose maps keep every
   caster is never shadowed twice, and with no receiver the frame is unchanged bit for bit.
   `set_probes` keeps the sun channel; `set_baked_probes` also names the point channels.
5. Resolve. With `FLAG_PROBE_SHADOW`, a pixel without a lightmap takes `probe_lights` and
   `probe_shadow(p)` where LGT-21 takes its lightmap's table and mask; outside the volume the
   probes give 1. The volume's cells multiply the sun's share and each lamp's shadow the same
   way.
6. Forward. While the probe table holds the sun in channel 0, lighting sets
   `ForwardViewLight::probe_sun_shadow`, and `fwd_direct` multiplies light 0 by
   `fwd_probe_sun(p)`, the blend of coefficient 1's `w` (1 outside the volume).
7. LODs. Each receiver is drawn at every LOD of its geometry up to `lods` (static ones), with its
   LOD in the receiver record; the fragment test compares the whole `gbuffer.ids` word
   (`slot + 1 | lod << 28`), so exactly the pixels the G-buffer holds at that LOD are written,
   whatever LOD the cull chose. A pixel at a LOD past `lods` takes the probes (step 5).

**Tests.** `euc_lighting_bake/tests/baked_shadows.rs` (GPU, skipped without an adapter; a floor
lightmapped and a roof baked as a caster only, the probes baked from the same scene):
`a_box_under_a_baked_roof_is_shadowed_as_under_cascades` (the gate: a character-sized dynamic
box under the roof; its sun visibility under `baked` with the probes against `cascaded`, pixels
farther than the probe spacing from the shadow's edge; without probes the box is sunlit, which
is the gap), `translucent_surfaces_take_the_probes_sun_shadow` (a translucent pane under the
roof darkens under `baked` as under `cascaded`), `coarser_lods_keep_their_lightmap` (a receiver
whose geometry is drawn at LOD 1 by geometry's cull with a LOD bias: its pixels carry the
lightmap; with `with_lods(1)` they take the probes), `no_receivers_no_change` (with baked probes
and no receiver, `cascaded` and `baked` give the same bytes). `tests/goldens.rs`:
`probe_shadow_channels_match_the_reference` (every probe's channels against shadow rays through
the reference's BVH). `tests/cook.rs`: the repinned bytes. `euc_lighting` unit tests: `MPRB` v2
round trip and damage, v1 bytes unchanged for a volume without channels, `sample_shadow`
against a hand blend, the probe table names only masked lights, a draw per LOD up to `lods`.
`euc_renderer`: `twin::probe_sun`, and the flag packed.

**Settings.** None: the probes' visibility follows `r.shadow.method` (live since LGT-21).

**Done when.** `cargo test -p euc_lighting -p euc_lighting_bake -p euc_renderer`,
`cargo run -p xtask -- check-deps`, `check-server`, `check-settings`, `check-plan` and
`cargo run -p xtask -- ci` pass.

**Review.** The PSO and format changes above and no others; the G-buffer, mesh and material
formats unchanged. With no receiver the frame is unchanged under either method. The probe bake
stays strict (no transcendental functions, the bytes pinned). Tolerances are not tuned by
fudge factors. Nothing a game links depends on `euc_lighting_bake`.

**Built (review).** As above, with the tests named (`baked_shadows.rs` has five: the gate, the
translucent pane, the lighting volume, coarse LODs, and no change without receivers).
Provisional on: LGT-21 (`review`, merged to main), whose lightmap pass, channel table and baked
casters this extends, and LGT-07 and LGT-20 under it; their person checks carry forward.
Choices made here (the owner delegated design decisions; no Open section is marked Decided):
- **Visibility in the probes, not a second shadow map.** The outline's choice, kept: the probe
  bake already traces the static scene, so one shadow ray a light a probe gives the static
  lights' visibility at no real cost, in the same grid the receivers already read for indirect
  light, with the same validity. A cached static-caster map per light (the VSM design's static
  layer) would be sharper but is VSM's work (Shadows, "Caching"); the probes are the low-end
  tier's answer, sharp to the probe spacing (1 per 2–8 m in a cell's bake, finer where a game
  places it).
- **Point samples, blended trilinearly.** A probe holds 0 or 1 a light (one ray from its
  position); the run time's trilinear blend over valid probes is the shadow's edge. Jittering
  rays over the probe's cell would blur twice and put samples inside walls. Buried probes are
  skipped as they are for light.
- **Channels in the coefficients' spare `w`.** Coefficients 1 to 4 of every probe had a `w` of
  0, so the channels ride in the buffer the resolve, the volume and forward passes already bind:
  no new binding, storage buffer (the visbuffer cull is at its limit) or layout. The format
  keeps version 1's bytes for a volume without channels, so `bake_probes` (the editor preview)
  and old volumes load and write as before; only volumes with static lights are version 2.
- **Only lights whose maps leave casters out.** The probe table (`Lighting.probe_lights`) names
  a channel's light only while some receiver's lightmap holds it, so a light whose maps keep
  every caster is never shadowed by its static casters twice, and the frame without receivers
  is unchanged bit for bit (tested). The table is in the lighting uniform (848 → 864 bytes), so
  the resolve and the lighting volume read the same one.
- **Half a spacing past the grid.** A probe stands for a cell one spacing wide, so the shadow
  term takes the nearest probes up to half a spacing outside the grid: the ground under a grid
  whose lowest layer is half a spacing up (the usual placement) keeps its shadow. Probe
  irradiance (`probe_sh`) keeps its old bounds, so no lighting golden moves.
- **Every LOD that holds the layout, matched by `gbuffer.ids`.** The G-buffer already writes the
  LOD beside the slot, so the pass draws each of a receiver's LODs and keeps exactly the pixels
  the G-buffer holds at that LOD, whatever geometry's cull chose, with no CPU copy of the LOD
  rule. `LightmapReceiver::lods` (all by default) stops at the LODs whose `uv1` holds the
  layout; coarser ones take the probes. The pass draws at most every LOD of a visible receiver,
  each culled by the cull's choice through the slot and LOD test.
- **The sun only, on forward surfaces.** Forward surfaces have no local-light shadow maps yet
  (module spec, Still to do), so the contract carries the sun's channel only; the lighting
  volume, which shadows local lights from their maps, takes the lamps' channels too.

**PSO and format changes, as built.** Every pipeline that includes the renderer's
`FORWARD_LIGHT_WGSL` (translucent materials, lit particles, other forward passes) changes its
hash; every lighting pipeline changes its hash (the `Lighting` uniform's new `probe_lights`, the
resolve, the volume, the lightmap pass's LOD test). No bind group layout changes. The probe
bake's bytes change for scenes with a sun or point lights (`PROBE_BAKE_STEP_VERSION` 2, pinned
bytes repinned; they hold in debug and release here), so cooked probe volumes re-bake once. No
G-buffer, mesh, material or lightmap format changes.

Still open:
- Shadows from the probes are as sharp as the probe spacing and leak where a probe above a thin
  roof blends with one below it; a denser grid where it matters (LGT-22's adaptive placement) or
  VSM's cached static pages are the fixes.
- Spot and area lights in the channels, and which four lights a cell's channels hold, come with
  LGT-22's bake scenes, as for the lightmap's mask.
- Local lights' static shadows on forward surfaces wait for forward local-light shadows.
- `LightmapReceiver::lods` is the caller's word that coarse LODs keep the layout; the cook that
  makes LODs from lightmapped meshes (LGT-22 or geometry's LOD build) should set it.
- The `eucalyptus` MCP server did not connect, so the board was not updated; cargo-deny and Miri
  are not installed in this container.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P16. **PSO hashes change** for every forward pipeline (translucent materials, lit particles) and
  every lighting pipeline; **probe volumes re-bake** (step version 2, `MPRB` v2 when they hold
  channels). No layout, G-buffer, mesh or material format changes.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P17. `euc_lighting_bake` gains the dev-dependency `euc_geometry` (tests only; `layers.ron` does not
  check dev-dependencies and is not changed).
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch28-ruling.md P18. The tolerances: the gate's mean sun visibility within 0.03 of the cascades' on the boxes, the
  pane's luminance within 1%, the volume's cells within 0.05 (lavapipe gives 0, 0 and 0.003);
  channels equal to the reference's shadow rays exactly.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch28-ruling.md row 7. Run `the_bake_bytes_are_pinned` on another platform, as for LGT-07.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Shadows", "Baked fallback").

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch28-ruling.md`, with its PR retro-reviewed and clear (`reviews/done-sweep/retro-LGT-23.md`); P16 to P18 approved; carry: the pinned bytes on ARM and Windows to VER-23; record `reviews/done-sweep/LGT-23.md`, on the full ci at 3430f9d8 (`ci-logs/done-sweep/main-ci-3430f9d8.log`, "ci ok"; the commits since touch none of its crates, per the ruling). Every dependency is `done`.

### LGT-29 Surface card placement

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-08 | done |

**Goal.** The surface cache of LGT-09 and later (module spec, "Global illumination" item 3)
stores material attributes and radiance on cards: axis-aligned boxes around a mesh, each
captured by an orthographic view along one axis. This WP places them offline. A cooked format
the runtime reads (`MeshCards`, `MCRD` v1, in `euc_lighting` beside `MeshSdf`) holds up to six
cards a mesh, `{card_count u8, cards: [{obb, axis, resolution_log2}]}` as the spec names it, and
the share of the surface the cards see. A `Strict` cook step in `euc_lighting_bake`,
`euc.lighting.surface_cards`, makes it from a cooked mesh: a card per axis around the triangles
facing that axis, a resolution from its projected size, and a coverage validator that measures,
by area-weighted samples and a ray toward each card, how much of the surface some card sees. A
mesh under `min_coverage` (80%) is flagged for SDF hit lighting (the spec's risk: card coverage
on odd topology). The same bytes on every machine and worker count. Running the step for every
static mesh is LGT-30.

**Read first.** Module spec: "Global illumination" items 2 and 3 (SDF trace, surface cache),
"Data formats and schemas" (surface cards), Task slicing step 8, Risks (card coverage on odd
topology). Asset-pipeline spec: "Cook graph and cache keys", "Determinism rules"; APIPE-09's
Decisions (`CookStep`, `CookCtx::par_map`, `StepRunner`, `Determinism::Strict`). LGT-08's Goal,
API and Built paragraph (the step this one mirrors). `euc_lighting_bake/src/sdf.rs` (the step,
the baker, the settings encoding), `src/trace.rs` (the BVH's ray query, `Rng`, `area`,
`normal`); `euc_lighting/src/mesh_sdf.rs` (`to_bytes`, `from_bytes`);
`euc_geometry_format::ClusterMesh` (cluster LODs).

**Change.** `euc_lighting`: new `src/mesh_cards.rs` (the format), exported from `lib.rs`, and
`LightingError::BadMeshCards`. `euc_lighting_bake`: new `src/cards.rs` (settings, the placement,
the validator, the step, the baker), exported from `lib.rs`; `tests/surface_cards.rs`. The BVH,
the tracer and every other step are unchanged, so no other bake's bytes change. No new crate,
no new dependency, no layer edge, no shader, PSO, material hash, binding or storage buffer
change (the visbuffer cull's 17 storage buffers are untouched). Docs: the module spec's
Implementation status, this build spec, `progress.md`.

**API.**

```rust
// euc_lighting::mesh_cards
pub const MAX_MESH_CARDS: usize = 6;               // one a signed axis
pub const MAX_CARD_RESOLUTION_LOG2: u8 = 12;       // 4096 texels a side
pub enum CardAxis { PosX, NegX, PosY, NegY, PosZ, NegZ }  // the way the card faces, outward
impl CardAxis { pub const ALL: [CardAxis; 6]; pub fn index(self) -> usize;
    pub fn from_index(i: u8) -> Option<Self>; pub fn dir(self) -> [f32; 3];
    pub fn uv_axes(self) -> (usize, usize); }      // (k+1)%3, (k+2)%3 of the axis k
pub struct MeshCard {
    pub axis: CardAxis,
    pub obb_min: [f32; 3], pub obb_max: [f32; 3],   // the box, mesh space (axis-aligned there;
                                                    // an instance's transform orients it)
    pub resolution_log2: [u8; 2],                   // texels along uv_axes, as powers of two
}
pub struct MeshCards {
    pub mesh_min: [f32; 3], pub mesh_max: [f32; 3],
    pub coverage: f32,                              // share of the surface some card sees
    pub sdf_fallback: bool,                         // coverage under the step's min_coverage
    pub cards: Vec<MeshCard>,                       // at most six, axes in CardAxis order
}
impl MeshCards {
    pub fn card(&self, axis: CardAxis) -> Option<&MeshCard>;
    pub fn texels(&self) -> u64;                    // atlas texels at full resolution
    pub fn to_bytes(&self) -> Vec<u8>;              // "MCRD" v1
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LightingError>;   // never panics
}

// euc_lighting_bake
pub const SURFACE_CARD_STEP: &str = "euc.lighting.surface_cards";
pub const SURFACE_CARD_STEP_VERSION: u32 = 1;
pub const MAX_COVERAGE_SAMPLES: u32 = 1 << 20;
pub struct SurfaceCardSettings { pub texels_per_m: f32, pub min_resolution_log2: u8,
    pub max_resolution_log2: u8, pub min_card_area: f32, pub min_facing: f32,
    pub two_sided: bool, pub coverage_samples: u32, pub min_coverage: f32 }
impl SurfaceCardSettings { pub fn check(&self) -> Result<(), BakeError>;
    pub fn encode(&self) -> Vec<u8>; pub fn decode(b: &[u8]) -> Result<Self, BakeError> } // "MCDS" v1
pub fn place_surface_cards(positions: &[[f32; 3]], indices: &[u32],
    settings: &SurfaceCardSettings) -> Result<MeshCards, BakeError>;
pub struct SurfaceCardStep;                    // CookStep: inputs "mesh" (MSH2), "cards"
pub struct SurfaceCardBaker<'a> { pub runner: &'a StepRunner }
impl SurfaceCardBaker<'_> {
    pub fn bake(&self, mesh: &[u8], s: &SurfaceCardSettings) -> Result<SurfaceCardCook, BakeError>;
    pub fn key(&self, mesh: &[u8], s: &SurfaceCardSettings) -> CacheKey;
}
pub struct SurfaceCardCook { pub cards: MeshCards, pub bytes: Vec<u8>, pub key: CacheKey,
    pub cache_hit: bool, pub verified: Option<bool> }
```

**Steps.**
1. Assignment. Each triangle with area goes to the signed axis its normal is nearest (the
   largest of `n·axis`, ties to the lower axis in `CardAxis` order); a `two_sided` mesh's
   triangle also goes to the opposite axis, since its back is a surface too. An axis whose
   triangles hold less than `min_card_area` of the surface gets no card, so a sliver of area does
   not cost an atlas slot.
2. Cards. A card's box is the tight box of its triangles' corners: the capture is an
   orthographic view along the axis, toward the box's inner face, over the box's two other
   sides. Its resolution along each of those sides is `ceil(side × texels_per_m)` rounded up to
   a power of two and clamped to `[min_resolution_log2, max_resolution_log2]`, worked out by
   doubling integers (no `log2`).
3. Coverage. `coverage_samples` points on the surface, area-weighted and stratified: sample `i`
   sits at `(i + 0.5) / n` of the running sum of triangle areas (its triangle found by a binary
   search) and at a barycentric point from the tracer's `Rng` (item `i`, the step's fixed seed).
   A sample is seen by a card when its face looks toward the card (`n·axis > min_facing`, either
   face for `two_sided`), it lies within the card's box, and a ray from it along the axis leaves
   the box without hitting any triangle (the bake's BVH). Every triangle occludes, front or back,
   so coverage is never overstated for an open mesh. `coverage` is the seen share; under
   `min_coverage` the result sets `sdf_fallback` and the step warns.
4. Determinism. As LGT-07 and LGT-08: `f32` add, subtract, multiply, divide, square root, min,
   max, `ceil` and comparisons only; samples through `CookCtx::par_map` in fixed chunks joined in
   order, the count an integer; `place_surface_cards` is the same placement on the calling
   thread, bit for bit.
5. The step. `SurfaceCardStep` decodes `mesh` (a cooked `MSH2`; positions and indices only) and
   `cards` and returns `MeshCards::to_bytes`. A mesh with no triangles or no area is refused with
   a reason. `SurfaceCardBaker` runs it on a cook's `StepRunner`.

**Tests.** `tests/surface_cards.rs`: `a_box_gets_six_full_cards` (six cards on the faces' boxes,
resolutions from their sides, coverage 1), `a_sphere_is_fully_covered` (an icosphere: six cards,
coverage 1), `stacked_slabs_hide_their_inner_faces` (two slabs one above the other: the faces
between them are hidden, coverage within the sampling error of the analytic 18/28, flagged for
the SDF), `a_cup_measures_its_hidden_inside` (a hollow box open at the top: its floor is seen,
its inner walls are not; coverage against the analytic share), `an_open_box_and_a_two_sided_quad`
(an open box is fully covered by its five cards; a lone quad gets one card one-sided and two
two-sided), `slivers_get_no_card`, `the_cooked_cards_are_the_placement_on_any_worker_count`
(four workers double-cooked, three in another cache, one a hit; equal to
`place_surface_cards`; every input changes the key; normals and UVs do not change the bytes),
`the_card_bytes_are_pinned`, `cards_and_settings_round_trip_and_damage_never_panics`,
`bad_meshes_and_settings_are_refused`, `cards_stay_within_the_size_budget` (the bytes are at
most a header and six cards, and under 2% of any cooked mesh of 200 triangles or more). Unit
tests in `euc_lighting`: the format's round trip, damage, and refusals (an axis twice or out of
order, a box inside out, a resolution over the cap).

**Settings.** None. Placement quality is the step's input (`SurfaceCardSettings`), part of its
key, as LGT-08's field quality is. Per-project defaults for the mesh cook come with LGT-30; the
runtime card atlas and its budget (`r.gi.surface_cache_budget`) with LGT-09.

**Done when.** `cargo test -p euc_lighting_bake --test surface_cards`, `cargo test -p
euc_lighting_bake --lib`, `cargo test -p euc_lighting --lib mesh_cards`, `cargo run -p xtask --
check-deps`, `check-server` and `cargo run -p xtask -- ci` pass.

**Review.** No `sin`, `cos`, `exp`, `log`, `log2` or `powf` in the placement or the validator;
no map with a default hasher; the step reads nothing but its inputs. `from_bytes` refuses
truncated, damaged and trailing bytes, an axis out of order or repeated, a box that is not
finite or inside out, a resolution over the cap and more than six cards, without panicking.
The validator is not tuned per test: goldens are checked against analytic shares.

**Built (review).** As above: `euc_lighting::mesh_cards` (`MeshCards`, `MeshCard`, `CardAxis`,
`MCRD` v1, `LightingError::BadMeshCards`) and `euc_lighting_bake`'s `euc.lighting.surface_cards`
step (`SurfaceCardSettings` as `MCDS` v1, `place_surface_cards`, `SurfaceCardStep`,
`SurfaceCardBaker`). The checked triangle list LGT-08's step built inline is now
`trace::triangle_list`, shared by both steps; its refusals and the field's bytes are unchanged
(the field's pin holds). **No shader, PSO, material hash, binding or storage buffer changes**
(the visbuffer cull keeps its 17); no new crate, dependency or layer edge. Provisional on:
LGT-08 (done). Choices made here (the owner delegated design decisions; no Open section is
marked Decided):
- **One card a signed axis, from the nearest axis of each triangle's normal.** The spec's "up to
  6 axis-aligned cards", in the simplest placement that is exact for convex meshes (every point
  of a convex surface is seen by the card of its normal's nearest axis, tested on a box and a
  sphere). Concave meshes lose the surfaces that face each other (a cup's inner walls, the faces
  between stacked slabs); the validator measures that rather than hiding it. Lumen-style card
  clustering (more cards a mesh, placed by surface clusters) would raise coverage, at a format
  and atlas cost; it is a later WP if LGT-30's corpus shows too many meshes flagged.
- **Cards for the mesh, not for each cluster LOD.** A `ClusterMesh` has continuous LODs, and a
  coarser cut stays within its cluster error of the source surface, so one card set captured from
  level 0 serves every cut. Discrete LOD meshes, if a game cooks any, are each an `MSH2` and get
  their own cards through LGT-30.
- **The box is in mesh space; "obb" is the instance's transform of it.** The cooked box is
  axis-aligned in the mesh's space (the spec's `obb` once an instance places it), so the format
  needs no rotation and a card's capture direction is its axis.
- **A resolution a side.** `resolution_log2` is two powers of two (along `uv_axes`), not one, so
  a long, thin card (a plank, a kerb) does not take a square slot. 16 texels a metre in 4..128 by
  default; the atlas and its texel budget (`r.gi.surface_cache_budget`) come with LGT-09.
- **Coverage by samples and rays, conservative.** 4,096 stratified, area-weighted samples; a
  sample is seen when its face looks toward a card (cosine over 0.25), it lies in the card's box
  and a ray along the card's axis leaves the box unhit. Every triangle occludes, front or back,
  so an open mesh's coverage is never overstated. Goldens are analytic: two stacked slabs at
  1 − 2/5.6 and a cup at 1 − 2.88/8.88, each within 1%.
- **Flag, warn, do not refuse.** The spec's risk says the validator "rejects" meshes under 80%;
  here a mesh under `min_coverage` still cooks, with `sdf_fallback` set and a cook warning, so
  the runtime lights its hits from the distance field. Refusing would fail the asset cook on odd
  generated topology, which is exactly the content the fallback is for.
- **Slivers get no card.** An axis holding under 0.5% of the surface gets none (its area counts
  as unseen), so a stray face does not cost an atlas slot.
- **Determinism as LGT-07 and LGT-08:** correctly rounded `f32` arithmetic, `ceil` and integer
  doubling for resolutions (no `log2`), samples in chunks of 256 through `CookCtx::par_map`
  counted as integers. `the_card_bytes_are_pinned` passed in debug and release builds here.
- **No settings.** Placement quality is the step's input and part of its key; per-project
  defaults come with LGT-30.

Measured here: a card set is a 36-byte header and 27 bytes a card, at most 198 bytes; 0.73% of
a cooked 1,280-triangle sphere, but more than 2% of one under about 450 triangles (2.9% of a
320-triangle sphere). At the
defaults a 2 m sphere's six cards are 6,144 texels.

Still open:
- Running the step for every static mesh, with per-asset settings and per-project defaults
  (LGT-30), and the card atlas, its capture and the hit lighting that reads it (LGT-09).
- Coverage of real content: how many meshes the one-card-an-axis placement flags. If too many,
  a placement with more cards a mesh (a new step version and `MCRD` version).
- The `eucalyptus` MCP server did not connect, so the board was not updated.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch30-ruling.md P1. Run `the_card_bytes_are_pinned` on another platform (Windows or macOS, another
  CPU) to confirm the cards' bytes are the same there.
- Person check (delegated, Decision Maker, 2026-11-28): the WP's reading stands, reviews/done-sweep/batch30-ruling.md P7: it flags coverage under 80% for distance-field hit lighting and still cooks the mesh, the Risks entry's own fallback; the Risks text itself is left for a person. The spec's Risks entry says the validator rejects meshes under 80%; this WP flags
  them for the SDF fallback instead and cooks them (see above). Whether that reading stands is a
  person's call.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch30-ruling.md P1. Carried from LGT-08, run its `the_field_bytes_are_pinned` on another platform.

**Spec.** Task slicing step 8; "Global illumination" item 3; "Data formats and schemas"; Risks
(card coverage on odd topology). LGT-08's Built paragraph.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 20; the flag-not-refuse reading stands (P7); carry: the card and field bytes on another platform to VER-23 (P1); record `reviews/done-sweep/LGT-29.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### LGT-30 Mesh SDFs and cards in the mesh cook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-08, LGT-29 | done |

**Goal.** Every static mesh the asset cook makes carries its distance field (LGT-08) and its
surface cards (LGT-29), as sub-assets beside it in the same package, so LGT-09's tracer finds a
field and cards for any mesh a cell places without a separate bake. The cook stays
deterministic and cached: the field and cards of a mesh are cook steps on the cook's step
runner, so a mesh whose bytes and settings are unchanged is a cache hit even when its scene
recooks for another reason. A project turns the whole thing off or sets its density in the
lighting settings; an asset opts out, asks for two-sided fields or sets its own density in its
importer settings; skinned and morphing meshes get none. A budget row records the size of fields
and cards against their cooked meshes over a corpus of representative engine-made meshes, so the
spec's "≤ 2% of mesh cooked size on average" is measured, not assumed.

**Read first.** Module spec: "Global illumination" items 2 and 3, "Data formats and schemas"
(surface cards, mesh distance fields), "Performance budgets", Task slicing step 8, Risks (card
coverage on odd topology). LGT-08's and LGT-29's Built paragraphs (the steps this one runs,
their size findings). Asset-pipeline spec: "Cook graph and cache keys", "Determinism rules",
"Processor plugins", and the Done paragraphs of APIPE-09 (`StepRunner`), APIPE-15 (the collider
step, the built-in per-mesh sub-asset this mirrors) and PROC-22 (`SourceGenerator`, the one
hook a higher layer has into the cook today). `euc_asset_pipeline/src/cook.rs` (`Ctx`,
`source_key`, `cook_job`, `process_scene`, `sub_paths`), `src/collider_cook.rs`,
`src/generate.rs`; `euc_lighting_bake/src/sdf.rs` and `src/cards.rs` (the bakers);
`euc_verify::budgets` (how a budget row becomes a baseline) and
`euc_verify_harness::bench::record`.

**Why a new hook, not `SourceGenerator`.** `euc_asset_pipeline` is L1 and `euc_lighting_bake`
L3, so the pipeline cannot call the bakers; a higher layer has to plug into the cook. PROC-22's
`SourceGenerator` is the one hook today, but it runs before import and writes *source* files
into the content folder, recorded in the asset database: a field and cards are derived data of a
cooked mesh, and writing them as sources would put cook output in the content folder, version it
as an authored file and run the bake before the mesh is even imported. So this WP adds the
narrowest form of the spec's processor registry ("Processor plugins": a higher-layer module
registers a processor over `MeshIr`): a `MeshProcessor`, run by the scene cook after each mesh
is cooked, whose outputs are sub-assets beside the mesh. It is not the reflected `Processor`
registry; that stays the spec's design for later.

**Change.** `euc_asset_pipeline`: new `src/mesh_processor.rs` (the trait, its input and output,
the checks), exported from `lib.rs`; `src/cook.rs` (`Cooker::add_mesh_processor`, the
processors in `Ctx`, their keys in `source_key` for scenes only and only when one is registered,
their outputs in `process_scene`); hook tests in `src/cook_tests.rs`. `euc_lighting`: the asset
type ids of the two outputs (`MESH_SDF_TYPE`, `MESH_CARDS_TYPE`) beside their formats.
`euc_lighting_bake`: new `src/mesh_cook.rs` (`MeshGiSettings`, `MeshGiAssetSettings`,
`MeshGiProcessor`), exported from `lib.rs`; `tests/mesh_gi_cook.rs` (the cook, the corpus and
its `bench_mesh_gi_size`). The bakers' steps, settings encodings and bytes are unchanged, so
LGT-08's and LGT-29's pins hold. Settings: four `r.gi.mesh_*` keys in
`lighting-gi.settings.ron`. Budgets: one row in the module spec's "Performance budgets" and its
baseline in `verify/baselines/reference/euc_lighting.json`. No new crate, dependency or layer
edge (`euc_lighting_bake` already depends on `euc_asset_pipeline`); no shader, PSO, material
hash, binding or storage buffer change. Docs: the module spec's Implementation status, the
asset-pipeline spec's Implementation status and "Processor plugins" table, this build spec,
`progress.md`.

**API.**

```rust
// euc_asset_pipeline::mesh_processor
pub trait MeshProcessor: Send + Sync {
    /// A short name for reports and errors: `lighting.mesh_gi`.
    fn name(&self) -> &str;
    /// What its outputs depend on beyond the mesh and the scene's importer settings: its
    /// version, its steps' versions, the project settings it reads. Joins every scene's key.
    fn key(&self) -> Vec<u8>;
    /// The sub-assets made from one cooked mesh; none for a mesh it skips.
    fn process(&self, ctx: &MeshProcessorCtx<'_>, mesh: &MeshProcessorInput<'_>)
        -> Result<Vec<MeshProcessorOutput>, String>;
}
pub struct MeshProcessorCtx<'a> { /* the cook's runner */ }
impl MeshProcessorCtx<'_> { pub fn runner(&self) -> &StepRunner; }
pub struct MeshProcessorInput<'a> {
    pub mesh: &'a MeshIr,           // as imported: joints, weights and morph targets intact
    pub cooked: &'a [u8],           // the mesh's cooked `MSH2` bytes, as its artifact holds them
    pub importer: &'a ImporterMeta, // the scene's importer and its settings
}
pub struct MeshProcessorOutput {
    pub kind: &'static str,         // the output is the sub-asset `<kind>/<mesh name>`
    pub type_id: &'static str,
    pub bytes: Vec<u8>,
    pub warnings: Vec<String>,
}
impl Cooker { pub fn add_mesh_processor(&mut self, processor: Box<dyn MeshProcessor>); }

// euc_lighting
pub const MESH_SDF_TYPE: &str = "euc.mesh_sdf";      // euc_lighting::mesh_sdf
pub const MESH_CARDS_TYPE: &str = "euc.mesh_cards";  // euc_lighting::mesh_cards

// euc_lighting_bake::mesh_cook
pub const MESH_GI_PROCESSOR: &str = "lighting.mesh_gi";
pub const MESH_GI_PROCESSOR_VERSION: u32 = 1;
pub const SDF_KIND: &str = "sdf";  pub const CARDS_KIND: &str = "cards";
pub struct MeshGiSettings {               // the project's r.gi.mesh_* values
    pub enabled: bool, pub sdf_voxels_per_m: f32, pub sdf_max_resolution: u32,
    pub card_texels_per_m: f32 }
impl MeshGiSettings {
    pub const CONFIG_PATH: &'static str = "config/lighting-gi.ron";
    pub fn from_values(values: &Values) -> Self;   // clamped to the declared ranges
    pub fn load(project_root: &Path) -> Result<Self, BakeError>;
}
pub enum MeshGiMode { Auto, Off, TwoSided }       // importer setting `gi_mesh`
pub struct MeshGiAssetSettings { pub mode: MeshGiMode, pub voxels_per_m: Option<f32> }
impl MeshGiAssetSettings { pub fn from_importer(importer: &ImporterMeta) -> Result<Self, BakeError>; }
pub struct MeshGiProcessor { /* MeshGiSettings */ }
impl MeshGiProcessor {
    pub fn new(settings: MeshGiSettings) -> Self;
    pub fn load(project_root: &Path) -> Result<Self, BakeError>;
    pub fn sdf_settings(&self, asset: &MeshGiAssetSettings) -> MeshSdfSettings;
    pub fn card_settings(&self, asset: &MeshGiAssetSettings) -> SurfaceCardSettings;
}
impl MeshProcessor for MeshGiProcessor { .. }
```

**Steps.**
1. The hook. `Cooker::add_mesh_processor` keeps processors in the order added. The scene cook
   runs each over each mesh, after the mesh's own cook and its collider, with the mesh as
   imported (so a processor sees joints and morph targets) and its cooked bytes. An output is
   the sub-asset `<kind>/<mesh name>`, its id derived from the scene's as every sub-asset's is
   (`sub_paths` over every mesh's name, so a mesh's id does not depend on which others a
   processor skipped). A kind that is not a lowercase word, one of the built-in kinds (`mesh`,
   `texture`, `material`, `skeleton`, `animation`, `collider`), or one two processors (or one
   processor twice for a mesh) write fails the source with a reason; so does a processor's
   error, naming the processor and the mesh. Warnings join the source's.
2. Keys. A scene's source key gains a `mesh-processors` input, each processor's name and
   `key()`, only when a processor is registered, so every key of a cooker without one stays as
   it was. The whole scene record caches the outputs as it caches colliders; the processors'
   own steps go through the cook's `StepRunner`, so a scene that recooks (a material changed)
   finds its unchanged meshes' fields and cards in the cache, and the double-cook sample and
   the shared cache cover them as any step.
3. Which meshes. A mesh is static unless it has joints or morph targets: skinned and morphing
   meshes get no field or cards (a rigid field of a moving surface is wrong; LGT-09 lights them
   from the screen and the probes). The scene's importer setting `gi_mesh` is `auto` (the
   default), `off` (no field or cards for any mesh of the scene: dynamic props, meshes a game
   moves by hand) or `two_sided` (an unsigned field and cards on both faces: foliage, cloth,
   single-sided walls); `gi_voxels_per_m` sets the scene's field density. A mesh with no
   triangle of any area is skipped with a warning, not refused: the bakers refuse it and a
   cook should not fail on a degenerate helper mesh.
4. Settings. The project's `r.gi.mesh_cook` (on), `r.gi.mesh_sdf_voxels_per_m` (8),
   `r.gi.mesh_sdf_max_resolution` (64) and `r.gi.mesh_card_texels_per_m` (16), read from
   `config/lighting-gi.ron` and clamped to their declared ranges, give the field and card
   settings; everything else stays the bakers' defaults. Off, the processor writes nothing for
   any mesh (and its key says so, so turning it on recooks scenes).
5. The budget. `bench_mesh_gi_size` cooks a corpus of engine-made meshes that stand for the
   content a game cooks (a crate, a barrel, a low-poly and a dense sphere, a displaced rock at
   two densities, a building facade with window insets, a terrain tile, crossed foliage cards
   cooked two-sided, a dense statue) at the project defaults, and records, as a percentage,
   the summed bytes of fields and cards over the summed bytes of the cooked meshes; it prints
   each mesh's numbers and the mean of each mesh's own share too. The row's target is the
   spec's 2%; the hard limit is set from the measurement and is a person check, as is the
   target itself.

**Tests.** `euc_asset_pipeline` (`cook_tests.rs`, with a test processor):
`mesh_processors_write_sub_assets_beside_each_mesh` (ids at `<kind>/<name>`, the skinned
mesh's input has joints, a second cook is a cache hit), `a_mesh_processor_changes_only_scene_keys`
(a registered processor changes a scene's key and not a texture's; no processor keeps every key
as it was), `bad_mesh_processor_outputs_fail_the_source` (a built-in kind, a bad kind, a kind
twice, an error). `euc_lighting_bake` (`tests/mesh_gi_cook.rs`):
`every_static_mesh_of_a_cook_carries_a_field_and_cards` (a content folder of several scenes:
every static mesh has an `sdf/` and a `cards/` sibling whose bytes are the bakers' for its
cooked bytes and the project settings), `opted_out_and_dynamic_meshes_get_none` (`gi_mesh: off`,
a skinned mesh, `r.gi.mesh_cook` off), `two_sided_and_density_settings_reach_the_bakers`,
`the_mesh_cook_is_deterministic_and_cached` (`Cooker::double_cook` clean, a second cook all
hits, another cache the same bytes, a changed importer setting recooks the scene and hits the
field and cards steps, a changed density changes the fields and not the cards),
`bad_settings_are_refused` (a `gi_mesh` value or density out of range),
`project_settings_load_and_clamp`, `degenerate_meshes_are_skipped_with_a_warning`,
`the_processor_runs_the_bakers_steps` (the double cook's in-thread bakes equal the cached steps;
a morphing and a skinned mesh get nothing: the glTF importer reads no blend shapes, so this is
where a morphing mesh is checked), `the_corpus_cooks_and_reports_its_size` (the small meshes,
which debug builds bake quickly; prints them, records nothing), and the ignored
`bench_mesh_gi_size` (the whole corpus), which records the percentage.

**Settings.** `r.gi.mesh_cook`, `r.gi.mesh_sdf_voxels_per_m`, `r.gi.mesh_sdf_max_resolution`,
`r.gi.mesh_card_texels_per_m` in `lighting-gi.settings.ron`, scope `Project`, `live: true` (the
processor reads them).

**Done when.** `cargo test -p euc_asset_pipeline --lib cook_tests`, `cargo test -p
euc_lighting_bake`, `cargo run -p xtask -- budgets-sync --check`, `check-settings`,
`check-deps`, `check-server` and `cargo run -p xtask -- ci` pass.

**Review.** The pipeline names no lighting type; the processor reads nothing but its input,
its settings and the runner; no map with a default hasher; the bakers' bytes and their pins are
unchanged; a cooker without a processor cooks the same keys and bytes as before. Far-field
mips of the field are not built: LGT-08's empty bricks carry a distance bound a tracer steps
over, and LGT-09 decides whether it needs more.

**Built.** As above: `euc_asset_pipeline::mesh_processor` (`MeshProcessor`,
`MeshProcessorCtx` with the runner, a `fresh` flag for the double cook and `warn`,
`MeshProcessorInput`, `MeshProcessorOutput`) and `Cooker::add_mesh_processor`; the asset types
`euc_lighting::mesh_sdf::MESH_SDF_TYPE` (`euc.mesh_sdf`) and `mesh_cards::MESH_CARDS_TYPE`
(`euc.mesh_cards`); `euc_lighting_bake::MeshGiProcessor` with `MeshGiSettings` (the project's
`r.gi.mesh_*`), `MeshGiAssetSettings` and `MeshGiMode` (the importer's `gi_mesh` and
`gi_voxels_per_m`). The bakers, their steps and their bytes are unchanged (LGT-08's and LGT-29's
pins hold), and a cooker with no processor keys and cooks exactly as before (the pipeline's
pinned source keys hold). **No shader, PSO, material hash, binding or storage buffer change.**
No new crate or third-party dependency; `euc_lighting_bake` now names `euc_asset_db` and
`euc_reflect` (both L0/L1, already in its tree) and, for its bench, `euc_verify_harness` as a
dev-dependency; no layer edge. Provisional on: LGT-08 and LGT-29 (done). Choices made here (the
owner delegated design decisions; no Open section is marked Decided):
- **A mesh processor hook, not a source generator.** See "Why a new hook" above: fields and cards
  are derived data, so they are sub-assets beside the mesh in the same package, never files in
  the content folder. The hook is the spec's processor registry cut to one case (after the mesh
  cook, outputs beside the mesh); the reflected `Processor` registry stays the spec's design.
- **Cached twice over.** The scene record caches the outputs with the scene's other sub-assets,
  and the processor runs LGT-08's and LGT-29's steps on the cook's `StepRunner`, so a scene that
  recooks for another reason (a changed collider setting, tested) finds its unchanged meshes'
  fields and cards as step cache hits, and the shared cache and the double-cook sample cover them
  like any step. `Cooker::double_cook` runs the bakers in-thread past the cache (`fresh`); they
  are the steps bit for bit (tested).
- **On by default for static meshes.** Every static mesh gets both: the Medium tier, the
  engine's default GI, traces them, and a mesh without a field is invisible to it. Skinned and
  morphing meshes get none (a rigid field of a moving surface is wrong; LGT-09 lights them from
  the screen and probes). A scene opts out with the importer setting `gi_mesh: "off"` (props a
  game moves, helper meshes) or asks for unsigned fields and two-sided cards with
  `"two_sided"` (foliage, cloth); `gi_voxels_per_m` sets its density; a project turns the whole
  cook off with `r.gi.mesh_cook` (a 2D game, a game on baked GI only). The setting is per scene,
  as every importer setting is; per-mesh overrides would need a list in the `.meta` and wait for
  a need.
- **Project settings are densities and a cap, nothing else.** `r.gi.mesh_sdf_voxels_per_m` (8),
  `r.gi.mesh_sdf_max_resolution` (64) and `r.gi.mesh_card_texels_per_m` (16) are LGT-08's and
  LGT-29's defaults; the rest of the bakers' settings (band, sign vote, coverage) are quality
  knobs that belong to their steps' versions, not to a project. The processor's key holds every
  value it passes on, so a changed setting recooks scenes (tested).
- **Degenerate meshes are skipped with a warning**, not refused: the bakers refuse a mesh with
  no area, and a cook should not fail on a helper line or a collapsed mesh. Coverage under 80%
  warns, as LGT-29's step does.
- **Far-field mips are not built.** LGT-08's empty bricks carry a distance bound a tracer steps
  over; whether LGT-09 needs more is its call.
- **The budget is bytes over bytes.** The bench records the corpus's summed field and card bytes
  over its summed cooked mesh bytes (what a package holds), and prints the mean of each mesh's
  own share beside it, since "on average" reads either way.

Measured here (4 vCPU container, release, `bench_mesh_gi_size`; all meshes made in the test, no
game content; the engine's own `content/` holds one 12-triangle box and primitive actors, too
little to measure):

| Mesh | Triangles | Cooked mesh | Field | Cards | Share |
|---|---|---|---|---|---|
| crate (1 m box) | 12 | 413 B | 13,999 B | 198 B | 3,438% |
| foliage (3 crossed quads, two-sided) | 6 | 449 B | 13,999 B | 144 B | 3,150% |
| barrel (24 sides) | 96 | 2,094 B | 12,463 B | 198 B | 605% |
| sphere (1 m) | 1,280 | 27,274 B | 13,487 B | 198 B | 50.2% |
| rock (2 m, displaced) | 5,120 | 109,460 B | 33,155 B | 198 B | 30.5% |
| pillar (4 m, 64 sides) | 256 | 5,774 B | 12,571 B | 198 B | 221% |
| terrain tile (64 m, 128²) | 32,768 | 705,158 B | 124,939 B | 171 B | 17.7% |
| building (20 × 30 × 12 m, 96 windows) | 1,932 | 47,136 B | 248,963 B | 198 B | 529% |
| dense rock (2 m) | 81,920 | 1,756,654 B | 33,091 B | 198 B | 1.9% |
| statue (3 m) | 327,680 | 8,995,426 B | 60,323 B | 198 B | 0.7% |

All together: meshes 11.6 MB, fields and cards 569 KB, **4.9%** of the meshes (the bench's
value); the mean of the shares is 804%. The whole corpus bakes in about 15 s on one thread. So
the spec's 2% holds only for dense meshes: a field is a shell of bricks around the surface, and
at the 8-cell floor even a 12-triangle crate stores about 27 bricks (14 KB), while a large,
simple mesh (the building) hits the 64-cell cap with a large surface. Cards are at most 198
bytes and never matter. The row's hard limit is 10%, set here from this measurement.

Still open:
- The 2% target fails on this corpus by bytes (4.9%) and by far per mesh. Not changed here.
  Levers, each a later WP with a new step version: a smaller floor for small meshes (fewer
  bricks a field; the floor of 8 cells costs a 12-triangle prop 14 KB), skipping fields for
  meshes under a size (lit from the global field only), bricks at the field's own resolution
  rather than a fixed 8³, or compressing the brick payload in the package. Filed as LGT-49
  (batch39-ruling-a.md F1).
- Wiring: no engine binary registers the processor yet; the studio (its own repository) and any
  tool that cooks for SDF GI call `Cooker::add_mesh_processor(Box::new(MeshGiProcessor::load(
  project)?))`, as source generators are registered today. `eucalyptus-cook` lives in the
  pipeline (L1) and cannot link the baker.
- Per-mesh opt-out inside a scene, and `gi_mesh` on FBX and OBJ scenes through the same importer
  settings (they work, untested here); blend-shape meshes are skipped by the processor, but the
  glTF importer reads no blend shapes, so only FBX meshes reach that path today.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The `eucalyptus` MCP server did not connect, so the board was not updated.

Person check:
- Person check (delegated, Decision Maker, 2026-12-08): decided, the 2% target stands, read over bytes; the 10% hard limit stands; the gap is LGT-49, reviews/done-sweep/batch39-ruling-a.md P3. Was: The size target: whether the spec's "≤ 2% of mesh cooked size on average" stands, is read
  over bytes (4.9% here) or per mesh (804% mean here), or is restated per surface area (LGT-08's
  person check, carried); and whether the row's hard limit of 10% is right.
- qa-lead approval (delegated, Decision Maker, 2026-12-08) of the `bench_mesh_gi_size` row in `verify/baselines/reference/euc_lighting.json` (`673df24e`, #755): given, reviews/done-sweep/batch39-ruling-a.md Q2a. Its sample is carried to VER-20 (batch39-ruling-a.md P2).
- Person check (delegated, Decision Maker, 2026-12-08): decided, on by default, reviews/done-sweep/batch39-ruling-a.md P3. Was: On by default: whether every static mesh should get a field and cards unless a scene opts out
  (chosen here), or only when a project turns it on.
- (Carried to VER-23, batch39-ruling-a.md P1.) Carried from LGT-08 and LGT-29: run `the_field_bytes_are_pinned` and
  `the_card_bytes_are_pinned` on another platform.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch39-ruling-a.md` row 3; record `reviews/done-sweep/LGT-30.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since) and `ci-logs/sweep2/extra-b39.log` L88 to L90 for `cook_tests`. Every dependency is `done`. Carried to VER-20 and VER-23: see its Person-check lines.

### LGT-38 The lightmap mesh step through the cook runner

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | LGT-21 | done |

**Goal.** Filed by the LGT-21 done ruling (`reviews/done-sweep/batch28-ruling.md` Q3; `reviews/done-sweep/retro-LGT-21.md` S1). The
Tests line named `the_lightmap_mesh_step_is_cached_and_strict`, which was never written, and no
test or code path calls `LightmapBaker::mesh`. Test the step through the cook runner, so that a
refactor cannot leave it with a stale key.

**Tests.** `the_lightmap_mesh_step_is_cached_and_strict` (`euc_lighting_bake`): run
`LightmapBaker::mesh` twice and the second call is a cache hit with equal bytes; change the mesh or
the UVs and it misses; with verification on, the step is re-run and agrees.

**Built.** `the_lightmap_mesh_step_is_cached_and_strict` (`euc_lighting_bake/tests/lightmaps.rs`) runs `LightmapBaker::mesh` through a `StepRunner` on a folded two-quad card: the first call misses and its bytes are `lightmap_cooked_mesh`'s, with the layout's UVs in the second UV set and the triangle count kept; the second hits with the same key and bytes; the same triangles with one corner moved, and a finer layout of the same mesh, each miss with another key; UVs laid out for another mesh are refused, not cooked; and on a runner with verification at 100% a hit is cooked again and agrees (`verified: Some(true)`, same bytes). No code changed.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Baked fallback"), LGT-21.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-a.md` LGT-38; record `reviews/done-sweep/LGT-38.md`. #915's review B1 cleared (fix on main; full ci at 356e91b5).

### LGT-49 Mesh fields and cards within the size target

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | LGT-30 | done |

**Goal.** Filed by the LGT-30 done ruling (`reviews/done-sweep/batch39-ruling-a.md` F1, P3).
`bench_mesh_gi_size` measures 4.9% of cooked mesh bytes against the spec's 2% on LGT-30's corpus.
Small and large-but-simple meshes dominate: LGT-08's 8-cell floor gives a 12-triangle crate a
14 KB field, and the building hits the 64-cell cap. LGT-30 turns the cook on by default for every
static mesh, so a game with many props pays it in every package.

**Scope.** Pick, measure and land one or more of the levers LGT-30 lists, each with a new step
version: a smaller floor for small meshes; skipping fields under a size or a triangle count, lit
from the global field only; bricks at the field's own resolution rather than a fixed 8³;
compressing the brick payload in the package. The aim is the corpus at or under the 2% target,
by bytes, at the project defaults, with LGT-09's tracing quality unchanged on the existing tests.

**Tests.** `bench_mesh_gi_size` records at or under 2%; its baseline sample is written with
`budgets-sync --write` in a commit of its own (qa-lead). LGT-08's and LGT-29's pinned bytes are
re-pinned only under the new step version. A cook of unchanged meshes is all cache hits after
the version change.

**Review.** The new baseline sample is a `verify/baselines` change (qa-lead).

Still open:
- If no lever reaches 2% without losing tracing quality, the WP reports the measured floor, and
  a person restates the target in the module spec.

**Built.** The lever is the last one LGT-30 lists, compressing the brick payload, made
lossless so that tracing cannot change. `MSDF` version 2 (`euc_lighting::mesh_sdf`) keeps the
header and stores the index and the bricks as one payload: each brick row's samples after its
first are the difference from the one before (a field's distance moves about a step a voxel, so
most are small), and the payload is cut into frames of `MESH_SDF_FRAME` (64 KiB, the package's
block size, inside `euc_compress`'s 128 KiB window), each a zstd frame at `MESH_SDF_ZSTD_LEVEL`
(19) or stored raw when zstd does not shrink it. `MeshSdf::from_bytes` decodes it to the same
`MeshSdf`, and still reads version 1. It bounds what it allocates before decoding anything
(the #984 review's C1): it walks the whole frame table first (each frame's bytes are there, a
zstd frame is smaller than its piece and states exactly its piece, a raw frame is exactly its
piece, the frames end at the end of the bytes), decodes only the frames holding the index (at
most about 1 MiB at the grid's cap) and checks the index, and only then reserves the samples a
valid index names, once and at their exact size, turning them into `i8` in place. `euc_lighting`
depends on `euc_compress` (L0, already in every client through `euc_io`; zstd stays behind it).
`euc.lighting.mesh_sdf` is step version 2, and its key adds `codec` (`mesh_sdf_codec()`: the
libzstd fingerprint and the level). No setting, band, floor, cap or brick size changed, and no
other lever was needed.

The measure (`reviews/p4m-pr984-review.md` ruling 1, restating batch39's P3): fields and cards
over meshes, **both as a package stores them**, at `io.zstd_level`'s default 9 with the
package writer's rule (blocks of at most 64 KiB, each compressed only when that saves a 4 KiB
unit). Raw bytes over raw bytes, the row's measure until now, divided compressed fields by raw
meshes once fields were compressed. `bench_mesh_gi_size` records the stored share and prints
the raw and padded shares beside it.

Measured (`bench_mesh_gi_size`, release, 4 vCPU container; bytes over bytes, so any machine
gives the same value):

| Mesh | Cooked mesh (stored) | Field (was, raw) | Field | Cards | Stored share |
|---|---|---|---|---|---|
| crate | 413 B (413 B) | 13,999 B | 719 B | 198 B | 222% |
| foliage | 449 B (449 B) | 13,999 B | 1,760 B | 144 B | 424% |
| barrel | 2,094 B (2,094 B) | 12,463 B | 1,523 B | 198 B | 82.2% |
| sphere | 27,274 B (16,521 B) | 13,487 B | 1,438 B | 198 B | 9.9% |
| rock | 109,460 B (96,302 B) | 33,155 B | 10,649 B | 198 B | 11.3% |
| pillar | 5,774 B (3,518 B) | 12,571 B | 1,113 B | 198 B | 37.3% |
| terrain tile | 705,158 B (502,373 B) | 124,939 B | 50,907 B | 171 B | 10.2% |
| building | 47,136 B (16,539 B) | 248,963 B | 10,514 B | 198 B | 64.8% |
| dense rock | 1,756,654 B (1,421,634 B) | 33,091 B | 10,595 B | 198 B | 0.8% |
| statue | 8,995,426 B (5,162,138 B) | 60,323 B | 20,558 B | 198 B | 0.4% |

All together, as a package stores them: fields and cards 111,675 B over meshes 7,221,981 B,
**1.55%**, from 1.90% on the same measure before this WP (the review's figure; an already
compressed field is stored raw). For information: raw 0.96% (from 4.9%), padded to 4 KiB blocks
2.35%; the mean of the raw shares is 79.8% (from 804%). The corpus bake took 19.3 s against
LGT-30's 15 s (level 19 on the cook).

Considered and not taken: a band of 2 voxels (3.25% raw) and a floor of 4 cells (no change on
this corpus, the band's margin sets a small mesh's lattice) change what a trace reads, and are
not needed now. The review's note N1 (x-delta rows stored raw, compressed only by the package)
measures 1.65% with no frames and no `euc_compress` edge; this WP keeps the frames.

**Tests.**
- `the_payload_is_framed_compressed_and_lossless` (`euc_lighting`, unit): a 300-brick field
  (three frames) round-trips at under a tenth of its version 1 bytes; version 1 bytes read to the
  same field, and every cut of them or a byte after them is refused; every cut of the frames is
  refused; noise zstd cannot shrink is stored raw and round-trips; damage in a frame never
  panics, and a wrong frame count or another version is refused.
- `a_full_grid_of_tiny_frames_reserves_only_the_index` (`euc_lighting`, `fuzz_regressions`): the
  review's probe, a full grid with 2,064 frames of 64 KiB of zeros (under 50 KB) and an all-zero
  index, is refused with its largest allocation under 2 MiB. On the decoder before C1 it
  allocated 268,435,456 bytes.
- The fuzz target `lighting_mesh_sdf` is seeded with version 1 fields as well and has an
  explicit `AllocBound` (2 MiB floor, 4,400 a byte: a 64 KiB piece from a 15-byte frame).
- `the_field_bytes_are_pinned` re-pinned under step version 2; the pinned bytes decode to the
  field, whose version 1 bytes hash to the pin version 1 had: the bake made the same field.
- `fields_stay_within_the_size_budget`: the raw bytes are still header, index and 512 bytes a
  brick, and the stored bytes under a quarter of them (4.2 times smaller on its 32-voxel-a-metre
  sphere).
- `the_corpus_cooks_and_reports_its_size` and the bench check that every corpus mesh's stored
  field reads back as the field the bake made.
- `bench_mesh_gi_size` records 1.55%. LGT-30's `the_mesh_cook_is_deterministic_and_cached` (a
  second cook all hits, the same bytes) and `a_brick_grid_past_u64_is_refused` pass unchanged;
  LGT-29's card bytes did not change.

Still open:
- Once the index is valid, the decoder reserves the samples it names, up to 128 MiB at the
  grid's cap, as a well-formed field of that size needs. A damaged file with a valid index and
  frames of one repeated byte can still reach that from a few tens of KB; the cap bounds it, as it
  bounded version 1.
- Small meshes still pay more than their mesh (the crate's field is 719 B for a 413 B mesh);
  the row is over all bytes, as decided; the small-mesh question stays with LGT-08's
  per-surface-area question.

Person check:
- The budget row's sample: run `cargo test --release -p euc_lighting_bake --test mesh_gi_cook --
  --ignored --exact bench_mesh_gi_size --nocapture` and write its sample (1.55%, both sides as a
  package stores them) into `verify/baselines/reference/euc_lighting.json` in a commit of its
  own (qa-lead); carried to VER-20 with LGT-30's
  (verification.md VER-20; batch55-ruling row 18).

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (Data formats and schemas,
Performance budgets), LGT-30.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 18: MARK WITH CARRY (VER-20, its line already in place; VER-23's pins line names it); record `reviews/done-sweep/LGT-49.md`; built in #984 (27d55963); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

**Later fix.** `tests/fuzz_regressions.rs`'s `a_full_grid_of_tiny_frames_reserves_only_the_index` (from #984) could run beside `a_probe_count_the_bytes_cannot_hold_reserves_nothing` and push the global largest-allocation counter past its 64 KiB bound, failing 7 runs in 300. #1033 (fd4d204c) serialises the file's tests on one lock; 300 of 300 pass (`ci-logs/p4m/fuzzreg-race-loop.log`).

### LGT-50 Cooked GI meshes name their renderer mesh and materials

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | LGT-43, LGT-30 | done |

**Goal.** Filed by LGT-43 (`reviews/done-sweep/batch53-ruling.md` B1). The surface cache
captures a card through its materials' graphs only when `GiMeshDesc::gpu` names the renderer
mesh and the material of each index range. Games fill it with the mesh they upload; a GI mesh
from the cook (LGT-30's `MeshGiProcessor`) has none, so cooked content bounces its CPU
capture's flat colours.

**Scope.** Where a cooked GI mesh is loaded beside its renderer mesh, fill `gpu` from the
mesh's sections and their material instances, so cooked content is captured on the GPU with
no game code; a mesh with no material keeps its CPU capture. If the cooked payload must
change, its version moves and any golden it changes is reblessed with a person's approval.
No new crate or layer edge.

**Done when.** A GI mesh loaded from cooked assets with a textured material has its cards
captured on the GPU (a lavapipe test in the manner of `a_textured_wall_bounces_its_own_colours`,
built from cooked assets); `cargo run -p xtask -- check-plan` and `cargo run -p xtask -- ci`
pass.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Global illumination"
item 3); LGT-43's Built paragraph ("Still open").

**Built.** The loader is the client's scene spawn, where a cooked scene's meshes are uploaded
with their materials. `Content::mesh_sub_assets` (`euc_asset_pipeline`) reads each mesh's
`sdf/<mesh>` and `cards/<mesh>` sub-assets of a cooked scene, under the sub-asset id policy
its mesh ids derive by; a content folder is not cooked and has none. `Client::spawn_scene`'s
first load of a scene registers each static mesh that has both as a GI mesh
(`LightingHandle::add_gi_mesh`): its CPU captures from the scene's material factors, and, when
every index range has a material, `gpu` naming the mesh and each range's renderer material, so
its cards are captured through those materials on the GPU. Each spawned node with a GI mesh
gets a GI instance, which `SceneInstance::set_transform` moves and `despawn` removes; a node
scaled unevenly has none, as the surface cache traces uniform scales only. A field or card set
that does not decode is listed in `skipped` and the mesh keeps no GI. The cooked payloads, their
versions and every golden are unchanged. The gate, `euc_client/tests/gi_scene.rs` on lavapipe:
a box whose ±X faces are a flat red and whose other faces are a white material with a green
texture, cooked by a playtest cook with `MeshGiProcessor` into a package and spawned twice from
it, shares one GI mesh between two instances, captures every resident card on the GPU with
none pending, and its card albedo is green over most texels (the CPU capture, from the factors,
would be white) and red over the rest; moves, an uneven scale and despawns update the
instances; the same scene from a content folder has no GI mesh. With `gpu` left empty the same
test fails (no GPU captures). Deviations: the client uploads the whole mesh once more for the
capture, since it draws a scene mesh's parts as separate meshes, so a GI mesh's geometry is on
the GPU twice; GI meshes stay registered while the client keeps the scene loaded, as its
meshes and materials do.

Still open:
- The capture's second upload of a GI mesh's geometry (Deviations above): LGT-52.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 7: MARK WITH FILING (LGT-52); built in #1000 (`55733a13`); retro read in this ruling; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

## Module rules for implementers

1. Every GPU lighting path has a CPU oracle or the path-traced reference to test against.
2. Lights are in physical units (lumens, lux, nits) everywhere.
3. Software-driver timings are not budgets.

### LGT-51 SDF GI's High golden, the lamp's 4 frames and the temporal row

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-46, LGT-47 | done |

**Goal.** Filed by `reviews/pr1009-lgt47-ruling.md` (condition 3), so the spec targets that
batch51, batch52 and batch53 held "until LGT-46 and LGT-47" keep an owner, and the interim
bounds do not stand as permanent ones. Three targets, measured on lavapipe at LGT-46 and LGT-47:
- High's golden at the spec's FLIP 0.05: now 0.0697 against the 65,536-sample reference, gated
  at 0.091.
- The lamp's 4-frame response: now 6 frames at High and 5 at Medium, gated at 6. LGT-46's Choices
  give the cause: the light climbs a bounce a frame through the lit image, and the cards' bounce
  blend settles over about ten updates.
- The temporal row pixel by pixel: 58.9% (High) and 58.2% (Medium) of pixels have σ²/μ² within
  1% before TAA, against batch52-ruling Q3's 99%.

Each bound in `tests/sdf_gi_gates.rs` that stands in for one of these moves to the spec's figure
when it is met; one that cannot be met is brought to a person with the figures.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md), "Testing and acceptance
criteria"; LGT-46's and LGT-47's Built paragraphs.

**Built (review).** The temporal row moved; the lamp and High's golden did not reach the spec, and are brought to a person with the figures (lavapipe, `tests/sdf_gi_gates.rs`). **Found.** The flicker is the screen probes' ray noise passing the tiles' change test: a probe's irradiance often lands more than half off its tile's mean in one frame (a tile's probe moving onto another surface, or its rays finding the window), which restarted the tile's count, so the pixels it serves averaged a few frames rather than 16. Measured at High over 100 frames: direct light alone 100% steady (the noise is the GI's); four times the rays 95.1%; each pixel's history uncapped by its tiles 97.2%; the drift hold off 64.3%; the change test off 83.9%; a 64-frame history alone changed nothing (59.8%). **Change.** The change test now asks for the light to move by a ratio, `SP_CHANGE_RATIO` = 2.5 either way (|ln(x / mean)| > ln 2.5), beside the 3σ test, in place of `SP_CHANGE_FLOOR` (x off the mean by half of it); a dimmed light now restarts the count, which the old floor could not see below half. The WGSL and the CPU twin change together; `a_noisy_frame_is_not_a_change_and_a_dimmed_light_is` tests both cases (it fails on the old floor). **Figures** (before, LGT-46, in brackets): pixels with σ²/μ² within 1% 77.1% Medium and 76.6% High (58.2%, 58.9%) against 99%; per-pixel σ/μ 6.82% and 6.31% (8.39%, 7.75%); the view's 0.89% and 0.86% (1.17%, 1.10%); High's golden FLIP 0.0704 (0.0697) against 0.05, Medium 0.0746 (0.0739); the door 4 and 4 frames; the lamp 5 and 6 frames (5, 6) against 4; furnace and sealed room unchanged and passing. **Gates moved** by POST-03's rule: per-pixel σ/μ 0.110 and 0.101 to 0.089 and 0.083, the view's 0.016 to 0.012, and a new floor of 70% steady pixels; High's golden stays at 0.091 and the lamp at 6. `sdf_gi_medium.png` and `sdf_gi_high.png` are reblessed (FLIP 0.012 against the old Medium golden). Still open, for a person: (1) the temporal row's last 22%: the probes' ray noise where a tile's probe changes surface. Four times the rays reached 95% at four times the trace cost, so the next lever is a tile's probe kept on its surface across frames, or more rays only where the variance is high. (2) The lamp: a bounce a frame through the lit image (LGT-46's Choices) is unchanged; 4 frames needs more than one bounce a frame, for example the cards relit twice in a light's first frames. (3) High's golden at 0.05: this change moved it by 0.0007; the gap is bias, not noise. Person check: the reblessed goldens and the tightened bounds (qa-lead), as for LGT-46.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 7: MARK WITH FILING (LGT-53, LGT-54, LGT-55); built in #1073 (`05d5d4dfc`). `reviews/p4-other-ai-prs-ruling.md` §4: ACCEPT AS DONE, WITH THREE FOLLOW-UP WPs. The WP's own rule (a bound that cannot be met goes to a person with the figures) is met; the reblessed goldens are accepted as the qa-lead check. The spec's targets stand, each with an owner and its `sdf_gi_gates.rs` bound: the temporal row at 99% (LGT-53), the lamp in 4 frames (LGT-54) and High's golden at FLIP 0.05 (LGT-55). `a_noisy_frame_is_not_a_change_and_a_dimmed_light_is` and `sdf_gi_gates` pass on lavapipe. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### LGT-52 A cooked GI mesh's capture shares the scene's mesh upload

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | LGT-50 | done |

**Goal.** Filed by the LGT-50 done ruling (`reviews/done-sweep/sweep-all-d-ruling.md` row 7).
`Client::spawn_scene` draws a cooked scene mesh's parts as separate renderer meshes, so LGT-50
uploads the whole mesh once more for the surface cache's GPU capture (`GiMeshDesc::gpu` names
that second upload): every cooked GI mesh's geometry is on the GPU twice, a cost that grows with
the world. Afterwards the capture reads geometry the client has already uploaded, and a cooked
GI mesh costs no second copy.

**Read first.** LGT-50's Built paragraph (Deviations); LGT-43's `GiMeshGpu` and `card_capture_gpu.rs` (how a job draws a mesh's index ranges from the pool's one vertex and index buffer); `euc_client/src/scene_spawn.rs` (`load_gi_meshes`, the parts `MeshPool::upload_parts` makes).

**Change.** `euc_lighting/src/surface_cache.rs` (`GiMeshGpu` as parts, `GiMeshPart`, `GiMeshGpu::one_mesh`), `card_capture_gpu.rs` (each part's range from its own mesh), `lib.rs` (export); `euc_client/src/scene_spawn.rs` (the capture names the parts' meshes; the second upload and its clean-up go); `euc_materials/tests/card_capture.rs` (`one_mesh`).

**API.** `GiMeshGpu { parts: Vec<GiMeshPart> }` and `GiMeshPart { mesh: MeshHandle, indices: Range<u32>, material: MaterialId }`, replacing `GiMeshGpu { mesh, parts: Vec<(Range<u32>, MaterialId)> }`; `GiMeshGpu::one_mesh(mesh, parts)` builds the old shape. The capture names the parts' own meshes (the Scope's first option): card capture already draws a part at a time from the pool's shared buffers, so several meshes into one card cost nothing, and the renderer keeps drawing parts as it does.

**Steps.** Either the capture names the parts' own meshes (a mesh and its material ranges per
part, if card capture can draw several meshes into one card), or the client uploads a cooked
scene mesh once with its index ranges and draws its parts from it; the PR says which and why,
for the renderer and lighting owners. GI instance lifetimes are unchanged. Report GPU memory
before and after for `gi_scene`'s box and for a scene of many static meshes. No cooked payload
changes; if one must, its version moves.

**Tests.** `euc_client/tests/gi_scene.rs` keeps its results (cards captured on the GPU with none
pending, green over most texels and red over the rest), and asserts that registering the GI
mesh uploads no mesh of its own (the device's labelled bytes, or the mesh pool's count).

**Settings.** None.

**Done when.** `cargo test -p euc_client --features world --test gi_scene` on lavapipe;
`cargo run -p xtask -- check-plan`; `cargo run -p xtask -- ci`.

**Review.** A part whose mesh is gone or skinned leaves the card on its CPU capture, as a missing mesh did; a part range past its mesh draws nothing, as before. GI instance lifetimes and cooked payloads are unchanged.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Global illumination"
item 3); LGT-50's Built paragraph (Deviations).

**Built (review).** The capture names the parts' own meshes (the Scope's first option), for the renderer and lighting owners: card capture already draws one part at a time from the mesh pool's shared vertex and index buffers, so several meshes into one card cost nothing, and the renderer's part drawing needs no change. `GiMeshGpu` is now `{ parts: Vec<GiMeshPart> }`, each part a mesh, a range of its indices and a material; `GiMeshGpu::one_mesh(mesh, parts)` builds the earlier shape (the material system's `card_capture` test uses it). `Client::spawn_scene` names each part's LOD 0 mesh, the one `MeshPool::upload_parts` made for drawing, and the second upload and its clean-up are gone. A part whose mesh is gone or skinned leaves the card on its CPU capture, as a missing mesh did; a part range past its mesh draws nothing, as before. GPU memory: `gi_scene`'s crate grows the mesh pool by 24 vertices and 36 indices (1,584 bytes at 60 bytes a static vertex and 4 an index), where it grew by twice that (3,168 bytes) before; a scene of many static meshes saves each cooked GI mesh's whole vertex and index size in the same way (computed from the pool's strides, not measured on a separate scene). `gi_scene` asserts the growth, keeps its results (cards captured on the GPU with none pending, green over most texels and red over the rest) and passes on lavapipe; `card_capture` passes; clippy is clean. No cooked payload changes; GI instance lifetimes are unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 15: MARK; built in #1071 (`35b42a676`). Retro read. The capture naming the parts' own meshes is confirmed for the renderer and lighting owners; `gi_scene` (the mesh pool grows by 1,584 bytes, not 3,168) and `card_capture` pass on lavapipe. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### LGT-53 SDF GI's temporal row at 99%

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-51 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §4 (LGT-51, follow-up 1), at done sweep 8
(`reviews/done-sweep/sweep8-ruling.md`). LGT-51 moved the screen probes' steady pixels (σ²/μ²
within 1% before TAA) from 58% to 77% at Medium and High on lavapipe, against the spec's 99%; four
times the rays reached 95% at four times the trace cost. The target stands. This WP owns the
steady-pixel floor in `tests/sdf_gi_gates.rs` (70% since LGT-51) and moves it to 99% when met.

**Scope.**
- Keep a tile's probe on its surface across frames (stable placement or reprojection).
- Spend extra rays only where a tile's variance is high, not everywhere.
- Report the steady-pixel share against trace cost. If 99% before TAA cannot be reached within
  the lighting GI budget, bring the cost curve to a person rather than lowering the target.
- Add rows for moderate light changes, a lamp from 50% to 100% and from 100% to 60%, with the
  frames each takes to settle: the 2.5 times ratio test does not restart history for them, so
  their response must be measured.

**Done when.** The steady-pixel row at 99%, or the cost curve brought to a person and the ruling
recorded here; the moderate-change rows gated; `cargo test -p euc_lighting --test sdf_gi_gates`
on lavapipe; `cargo run -p xtask -- ci`.

**Review.** Rendering: the WGSL and the CPU twin change together; no gate is loosened.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (SDF GI); LGT-51.

### LGT-54 SDF GI's lamp in 4 frames

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-51 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §4 (LGT-51, follow-up 2), at done sweep 8.
A lamp switched on settles in 5 frames at Medium and 6 at High (LGT-46, unchanged by LGT-51),
against the spec's 4; the door already settles in 4. This WP owns the lamp's bound in
`tests/sdf_gi_gates.rs`.

**Scope.** More than one bounce per frame in a light's first frames (for example the cards relit
twice on a light event), within the frame budget.

**Done when.** The lamp at 4 frames or fewer at Medium and High, the door still at 4, and the GI's
frame cost within its budget row; `cargo test -p euc_lighting --test sdf_gi_gates` on lavapipe;
`cargo run -p xtask -- ci`.

**Review.** Rendering: the extra bounces run only on a light event; no gate is loosened.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (SDF GI); LGT-51.

### LGT-55 SDF GI's High golden at FLIP 0.05

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | LGT-51 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §4 (LGT-51, follow-up 3), at done sweep 8.
High's golden is at FLIP 0.0704 against the 65,536-sample reference (0.0697 before LGT-51), against
the spec's 0.05. The gap is bias, not noise. This WP owns High's golden bound in
`tests/sdf_gi_gates.rs`.

**Scope.** Investigation first: split the error by term against the reference (card resolution,
SDF trace bias, irradiance leak, the probes' interpolation), name the largest, and fix it, or bring
the split to a person.

**Done when.** High at FLIP 0.05 or under against the reference, or the split brought to a person
and the ruling recorded here; `cargo test -p euc_lighting --test sdf_gi_gates` on lavapipe;
`cargo run -p xtask -- ci`.

**Review.** Rendering: a reblessed golden is the qa-lead's, as for LGT-46.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (SDF GI); LGT-51.

### LGT-56 Sky reflections spread by roughness

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | LGT-14, ENV-14 | review |

**Goal.** Filed from engine feedback by a game built on the engine. A matte surface showed a hard line where its reflected direction crossed the horizon,
because the fallback sky reflection picked one hemisphere or the other.

**Scope.** The sky term of the resolve, the forward pass and translucents, with CPU twins. Reflections
from probes, captures and SSR are unchanged.

**Tests.** `rough_surfaces_blend_the_sky_halves`, `specular_bands_follow_the_lobe`,
`the_sky_share_follows_the_lobe`.

**Done when.** `cargo test -p euc_lighting -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.** A mirror still reflects one half. Every pipeline that includes the capture WGSL changes its
shader hash, so cooked PSOs are cooked again.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md); LGT-14, ENV-14.

**Built (review).** As scoped. The band factors are fitted to the GGX lobe and checked against a numeric
integral of it. The module hash pins of translucent and lit particle materials moved with it.
Ruling: `reviews/engine-feedback-ruling.md`.

### LGT-57 Contact shadows draw no dots around thin shapes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | LGT-04 | review |

**Goal.** Filed from engine feedback by a game built on the engine. Contact shadows drew dotted lines around thin clothing on characters under a low sun.

**Scope.** The march in the resolve. No new setting; the length and step settings keep their keys and
defaults.

**Tests.** `contact_shadows_draw_no_dots_around_thin_sheets` (it fails on the old march, 17.4 and 6.4
of added speckle against a bound of 4); `contact_shadows_match_the_reference` and
`contact_shadows_leave_open_ground_lit_under_jitter` keep their bounds.

**Done when.** `cargo test -p euc_lighting --test screen_space`; `cargo run -p xtask -- ci`.

**Review.** The trade: a caster thinner than a step loses some of its contact shadow (the FLIP figures
in the spec), and a hit in a ray's first half step darkens by a half to three quarters at most,
since the samples before the start do not count. A hit takes four more depth reads, and the march
goes on past a partial hit, where it used to stop at the first: at worst about five reads a step.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (contact shadows); LGT-04.

**Built (review).** As scoped. Measured with a coarse shadow map too (256): speckle falls by 30 to 45%
there, and the lone dots go; what is left is the edge of a contact shadow the map misses.
Ruling: `reviews/engine-feedback-ruling.md`.

Still open:
- Person check: the cost of `lighting.resolve` on a real GPU, with VER-20's run; lavapipe's time says little about it.

### LGT-60 Still shadows are drawn once on maps made while playing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-21 | review |

**Goal.** A game asked for it from phone play: a map made while the game runs cannot be baked, so
every still house's shadow is drawn into every shadow map on every frame. Draw the shadows of things
that stand still once, keep them, and draw only what moves.

**Scope.** The sun's cascades, spot lights and point lights, in the Main and Editor views. Baked
shadows, contact shadows and the shading that reads the maps do not change.

**Read first.** `euc_lighting/src/feature.rs` (`add_shadow_passes`), `shadow.rs` (cascades);
`euc_renderer/src/scene.rs` (`GpuScene`); the spec's Shadows and Phase 2 path.

**Built.**
- `r.shadow.keep_still` (off at every preset but Phone) gives each shadow array a second one that
  holds the still casters. A map whose still casters did not change copies nothing and draws
  nothing; one with moving casters copies the kept layer and draws them over it; one whose still
  casters changed is drawn again once. A map that changes on frames in a row is drawn whole, as with
  the setting off, so a busy scene does not pay for both.
- `GpuScene` stamps the frame an instance last moved or bent (`slot_changed`). A caster is still
  after `r.shadow.keep_after_frames` (30). A map's key (`shadow_keep::map_key`) covers its view and
  each still caster's instance, mesh, stamp and material revision, so a spawn, a despawn, a swapped
  mesh and a change of material draw it again. Feature casters (characters, proxies, impostor groups) are always moving.
- With kept maps the cascades are fitted round the camera with a margin (`r.shadow.keep_margin`,
  0.25), so turning never redraws them and walking seldom does; a sun that turns redraws them every
  `r.shadow.keep_sun_deg` (0.25).
- `LightingStats::shadow_maps_kept`, `shadow_maps_redrawn` and `shadow_maps_idle`, and the same as
  counters.

**Tests.** `tests/kept_shadows.rs`: every texel of all nine maps equals drawing everything, while
things settle, stand, move, stop and go; an idle frame draws no caster; a camera that turns or steps
keeps its maps; a mesh put in another's place in the pool; the setting off and on again.
`shadow_keep`'s unit tests.

**Decided (the Decision Maker, 2026-12-23, not Ollie).** The setting on at Phone only, and the
margin, frame count and sun angle as built.

**Still open.**
- The kept arrays double the memory of the shadow maps while the setting is on.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (Shadows).

### LGT-61 A lean resolve for views that use little

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | VER-75 | review |

**Goal.** On the Pixel 6 all of lighting took about 51 of the 95 ms a frame at Phone (VER-75). The
resolve, one of its passes, is one program with every feature in it, and a phone's GPU pays for code a pixel does not run.

**Built.** `lighting.resolve_lean` is the same source with the flags a simple view does not use fixed to
off, and no area lights or debug views. It keeps the sun, point and spot lights, their shadow maps,
ambient occlusion, the sun occlusion map, the sky and every shading model. A view whose flags, lights
and debug view allow it is lit by it, on any device; any other takes the whole resolve.
`LightingStats::lean_resolve` says which. Every device now compiles two resolves at startup. The gain
is not measured yet.

**Tests.** `the_lean_resolve_lights_as_the_whole_one_does` holds the two to the same picture;
`the_lean_resolve_leaves_out_what_it_says`; `web_phone`'s `tests/town.rs` checks that Phone uses it. `xtask web-3d`'s picture is 0.0187 from its golden, as before
this (REND-61 has the figures).

**Ruling (the Decision Maker, 2026-12-24, not Ollie).** Approved, the source substitution and the choice
included. Before `done`: the Pixel 6's frame time and startup time, and the picture test with the sky's
SH and cubemap and the sun occlusion map. The frame time is measured (VER-75): 44 ms with it, 67 with
the whole resolve.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md), "Implementation status".

### LGT-62 Contact shadows draw no dots behind a raised shoe

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | LGT-57 | review |

**Goal.** Filed from engine feedback by a game built on the engine: after LGT-57 a standing character's
contact shadow is clean, but a walking one's still leaves a patch of dots on the ground behind the
raised shoe, with the sun low, 0.3 m rays and the default steps.

**Scope.** The march in the resolve (`contact_shadow`). No new setting; the length and step settings
keep their keys and defaults.

**Tests.** `contact_shadows_draw_no_dots_behind_a_raised_shoe` (on LGT-57's march it adds 30.2, 10.8 and
133.9 of speckle against bounds of 4, 4 and 22); `contact_shadows_draw_no_dots_around_thin_sheets`,
`contact_shadows_match_the_reference` and `contact_shadows_leave_open_ground_lit_under_jitter` keep
their bounds.

**Done when.** `cargo test -p euc_lighting --test screen_space`; `cargo run -p xtask -- ci`.

**Review.** The trade: a stretch behind a surface of up to a step casts no contact shadow, where it
used to cast a dotted part of one; the shadow map still has it. A step is the ray's length over its
steps: at 0.3 m, 2.5 cm at High (12 steps), 3.75 cm at Medium (8), and longer with fewer steps, a
longer ray, or a ray that crosses fewer pixels than its steps. A march costs a depth read a step,
plus ten to measure each stretch that ends within two samples; three samples in a row behind a
surface end the march with no more. LGT-57's took four more for every hit.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (contact shadows); LGT-57.

**Built (review).** As scoped. A CPU model of the march over 63 views of the shoe (three sun heights,
seven directions, three heel heights) gives 92% less added speckle than LGT-57's. Ruling: `reviews/engine-feedback-3-ruling.md`.

Still open:
- Person check: the character demo with contact shadows on, walking under a low sun; and the cost of
  `lighting.resolve` on a real GPU, with VER-20's run.

### LGT-63 Contact shadows draw no lines where light passes behind a shoe

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | LGT-62 | review |

**Goal.** Filed from engine feedback by a game built on the engine: after LGT-62 a walking character
still gets a few thin specks and lines on the pavement behind the raised shoe, with the sun low and
the default settings. Some frames are clean with contact shadows off, and one keeps a little speckle.

**Scope.** How deep the march in the resolve (`contact_shadow`) assumes a surface to be. No new
setting; the length and step settings keep their keys and defaults.

**Tests.** `contact_shadows_draw_no_lines_where_light_passes_behind_a_shoe` (28.2, 17.4 and 11.0 of
added speckle before, against a bound of 7); `contact_shadows_draw_no_dots_behind_a_raised_shoe`, its
third bound down from 22 to 4; `contact_shadows_draw_no_dots_around_thin_sheets`,
`contact_shadows_match_the_reference` and `contact_shadows_leave_open_ground_lit_under_jitter` keep
their bounds; `screen_space_effects_toggle_by_settings`, its bound on the lamp's contact shadow from
0.189 to 0.181.

**Done when.** `cargo test -p euc_lighting --test screen_space`; `cargo run -p xtask -- ci`.

**Review.** The trade, and the lowered bound. The path-traced reference's floor by the lamp is 0.161
nits darker than with contact shadows off; this change's is 0.197 darker, still past the reference but
nearer to it than before. FLIP falls in both reference scenes.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (contact shadows); LGT-62.

**Built (review).** The depth is a step and a half of the march, from 3 to 10 cm, or 1% of the view
depth if that is more: 3.75 cm at High (12 steps of a 0.3 m ray), 5.6 cm at Medium (8). It was 10 cm,
or 2%. A ray straight away from the camera has to run a step and a quarter behind a surface to darken
fully. The depth is more than that until the 10 cm limit applies: once a step passes 8 cm (a 0.5 m ray
in five steps, or a ray that crosses few pixels) such a ray loses some or all of its darkening. Within
5 m that is as before; beyond it, the halved share of view depth loses a little more. The limit stays,
because a deeper guess darkens lit ground. On a CPU model of the march over 84 views of the shoe,
added speckle falls from 308 to 91, and wrongly darkened lit ground by 92%. The darkening of ground
that is truly in shadow falls by 61%: contact shadows reach less deep there. The shadow map draws
that part except within its bias of the contact, where nothing does. Ruling: `reviews/engine-feedback-4-ruling.md`.

With contact shadows off, 33 of those views were drawn by the engine and checked (the other 51 were
not): open lit ground had next to no speckle in any of them. What was left
was grain along soft shadow edges, from the shadow map's filter turning per pixel, which temporal
anti-aliasing averages. That may be what the feedback's one frame keeps; it was not reproduced there.

Still open:
- Person check: the character demo with contact shadows on, walking under a low sun.
- The tests run at High. The gain at Medium and Ultra is not measured.

### LGT-64 Contact shadows only where the shadow map may miss

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | LGT-63 | review |

**Goal.** Filed from engine feedback by a game built on the engine: after LGT-63, contact shadows still
cut a small gap in the thin strip of light behind a walking character's raised shoe.

**Scope.** Which stretches the march in the resolve (`contact_shadow`) counts, for the sun and for
local lights. No new setting.

**Tests.** `contact_shadows_leave_the_light_behind_a_raised_shoe` (14.9 and 15.9 pixels of lit ground
darkened before, against a bound of 2). `contact_shadows_draw_no_lines_where_light_passes_behind_a_shoe`,
its bound down from 7 to 2. The other contact shadow tests keep their bounds.

**Done when.** `cargo test -p euc_lighting`; `cargo run -p xtask -- ci`.

**Review.** The trade: with a fine shadow map contact shadows now do little past a few centimetres, by
design. A caster the map does not hold (one that casts no shadow) loses its contact shadow past that
distance. Ground whose sun or lamp shadow is baked in a mask keeps the old gap, and under `baked` a
receiver with neither a lightmap nor a probe mask gets the short reach, though the map leaves baked
casters out. With the default maps, FLIP against the path-traced reference is 0.0626 with contact
shadows and 0.0625 without in the sun scene (0.0628 with them before), and 0.0508 and 0.0509 in the
lamp scene (0.0507 before): they matter where maps are coarse. In 33 views of the shoe drawn by the engine, a CPU model of the march gives 97% less wrongly
darkened lit ground (311 pixels to 9). Of the ground that is truly in shadow and that the map leaves
lit, 3,795 pixels, contact shadows darkened 72 before and 18 now.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) (contact shadows); LGT-63.

**Built (review).** The reach is `texel x (normal bias + constant bias + 2 + 1.5) / max(n . l, 0.05)`:
the receiver bias, the raster slope bias and the filter radius, in texels of the cascade or the local
map. A stretch that starts within it counts in full, and not at all from twice it; the march ends
there. No cascade, or a baked mask for that light, leaves it without end. Ruling: `reviews/engine-feedback-4-ruling.md`.

Still open:
- Person check: the character demo with contact shadows on, walking under a low sun.

### LGT-65 The lighting shaders compile with Windows' own compiler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | RHI-54 | review |

**Goal.** Found while testing RHI-54: on Direct3D 12 without `dxcompiler.dll` beside the game, `D3DCompile` refused the
lighting resolve, GTAO, the surface cache's capture, the radiance cache and the screen probes, so a 3D game's lighting
could not start there.

**Cause.** For a write to a vector's part by index (`v[i] = ..`) that compiler unrolls the loop it stands in and every
loop around it, and gives up on a long one.

**Built (review).** Those shaders write whole vectors, or an array of their own, with the same arithmetic. Two of
`euc_iso`'s passes returned from a loop inside a `switch`, which the compiler refused too; they use `if` now. The froxel
pass, which took the compiler half a minute, takes one second.

**Checked in Wine,** each of the 499 shader programs that the web storage tests use, compiled by itself. With Microsoft's
`d3dcompiler_47.dll` (10.0.28000) none is refused any more; before, eleven programs were. Two forms of
`lighting.capture_encode` were stopped after 25 minutes with no answer. Some are slow there: RHI-58. With
`dxcompiler.dll` 1.9.2602, at shader model 6.0, all compile, the slowest in 4 seconds.

**Limits.** Nothing in `xtask ci` compiles a new shader with either: both are Microsoft's libraries.

**Tests.** `euc_lighting`'s and `euc_iso`'s, bounds and goldens unchanged.

**Decided (the Decision Maker, 2026-12-26, not Ollie).** `reviews/engine-feedback-8-ruling.md`.

**Before `done`.** With RHI-54's: a 3D game on Direct3D 12 on a real Windows computer.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md).

### LGT-66 The light bake reads what the world cook writes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-22, LGT-37, WPART-28, WPART-46, TERR-43 | review |

**Goal.** A project lights a world with two commands. `eucalyptus-cook world hlod --out DIR` writes a folder
that `eucalyptus-cook light bake --world DIR --list` bakes as it is, rooms included. The bake lists what it
made in the world's manifest, and the running world streams it. Ruling: `reviews/p5/lgt66-ruling.md`.

**Read first.** The ruling. `reviews/terr43-ruling.md` and `reviews/p5/wpart46-ruling.md`. In this spec:
LGT-22, LGT-27, LGT-35 and LGT-37. `euc_world_cook/src/{world_command,manifest}.rs`;
`euc_terrain_cook/src/terrain_command.rs` (`cook_terrain_shelter`, the pattern for listing);
`euc_lighting_bake/src/{command,cell,cell_payloads,agent_tool}.rs`; `euc_asset_db::write_atomic`; the tests
`euc_lighting_bake/tests/light_command.rs`, `euc_world_cook/tests/world_command.rs` and
`euc_world_render/tests/baked_lighting.rs`.

**Change.**
- `euc_world_cook`: `src/world_command.rs`, `src/manifest.rs`, the binary's usage text, tests.
- `euc_lighting_bake`: `src/command.rs`, `src/agent_tool.rs`, `src/lib.rs`, the binary, tests; `Cargo.toml`
  moves `euc_world_cook` from the dev-dependencies to the dependencies.
- `engine/layers.ron`: `("euc_lighting_bake", "euc_world_cook")`, with a comment that names this package.
- `euc_lighting/src/agent_surface.rs`: `light_bake`'s schema and description. Then
  `euc_engine_mcp_client/catalogue.json` (exported again) and `verify/surface_contract.ron` (blessed again).
- `euc_world_render/tests/baked_lighting.rs`: the world cooked by the two commands.
- Docs: see Spec.

**API.**

```rust
// euc_world_cook::manifest
impl ManifestBuilder {
    /// Takes every interior's payloads of `kind` out. The interiors stay.
    pub fn take_interior_payloads(&mut self, kind: u64) -> Vec<(InteriorId, PayloadRecord)>;
}

// euc_world_cook::world_command: WorldHlodReport gains
//   /// The baked lighting payloads the manifest that was there listed and the new one does not.
//   pub lighting_dropped: usize,

// euc_lighting_bake::command (WORLD_MANIFEST_FILE is removed)
/// Where a bake's streamed payloads go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BakePayloads<'a> {
    /// Nowhere.
    #[default]
    None,
    /// To this folder, listed in no manifest (`--payloads`).
    Folder(&'a Path),
    /// To the world's own folder, listed in its manifest (`--list`).
    World,
}
/// What `--list` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListedPayloads {
    /// Baked lighting payloads written and listed by this run.
    pub listed: usize,
    /// Files of payloads that are listed no more, removed.
    pub removed: usize,
}
// cook_light_bake and cook_light_bake_at take `payloads: BakePayloads<'_>` for `Option<&Path>`.
// LightBakeReport gains `pub listed: Option<ListedPayloads>`.
```

Command: `eucalyptus-cook light bake --world DIR --bake FILE [--project DIR] [--content DIR]
[--cell L/X/Y/S]... [--out DIR] [--payloads DIR | --list]`. `--list` takes no value; the binary's argument loop
reads a value for every flag today. `--list` with `--payloads` is a usage error, exit 64.

**Steps.**

1. **Heights** (`cook_world_hlod`). For each object outside, take the box of its cooked mesh's positions,
   decoded once a mesh. Place its eight corners with `ObjectFile::place` and call `include_height` for the
   object's cell with the least and greatest y. Data layers' objects count. For each interior, call it for
   `grid.assign(bounds).cell` with the bounds' y range. Round the least value down and the greatest up when
   the `f32` is not already on that side (`next_down`, `next_up`). An object in an interior gives nothing.
   The proxies' own heights stay as they are. `ManifestBuilder::finish` does not change.
2. **The folder.** With `--out`, write each cooked mesh of the `meshes` map as `<asset, 32 hex>.mesh`: every
   mesh an exterior, layer or interior object uses, once. Write every file of the folder with
   `write_atomic`, and the manifest after all the others, the proxies' included. Remove nothing.
3. **What the new manifest drops.** From the old manifest, count the payloads of the kinds `baked_lighting`,
   `baked_lighting_key`, `reflection_captures` and `reflection_capture`, in cells and in interiors. When there
   are any, the report adds the line "the new manifest leaves out N baked lighting payloads: run
   `eucalyptus-cook light bake --list` again", after the shelter line. An old manifest that does not
   open counts as none, as for shelter. Add `ManifestBuilder::take_interior_payloads`.
4. **Finding the world** (`light bake`). With the bake file's `world`, open `manifest_name(world)` in the
   folder. Without it, take the one file named `<32 hex digits>.manifest`; its name gives the world's id.
   - None: "no world manifest in DIR: `eucalyptus-cook world hlod --out` writes `<world>.manifest`". When
     `manifest.mwm` is there, add "`manifest.mwm` is no longer read: rename it `<world id>.manifest`".
   - Two or more: name them in order and say that the bake file's `world` picks one.
   - `world` names one that is not there: name it, and the manifests that are.

   The scan of files by id skips `*.manifest` and leftovers of `write_atomic`: a last extension that is `tmp`
   and 32 hex digits. "Asset has two files" stays for everything else.
5. **Checking the folder**, before anything is baked. Every `static_meshes` and `static_lighting` payload of
   base content that the manifest lists, in cells and interiors, must have a file of its `stored_bytes`. The
   error names the cell or interior and the file, and ends "run `eucalyptus-cook world hlod --out` with this
   folder again". `DirContent`'s "no file for asset" ends the same way, for a mesh that is not there.
6. **Listing** (`--list`), after every bake has worked.
   1. Make all payloads with `baked_cell_payloads` and `baked_interior_payloads`.
   2. Read the manifest file again. If its bytes are not those the bake read, stop and write nothing:
      "the world was cooked again while this bake ran: run it again".
   3. `ManifestBuilder::from_manifest`; take the four kinds out of cells and interiors. Add back the records
      of the cells and interiors this run did not bake, then add the new records. `finish`.
   4. Write each payload's file into the world folder with `write_atomic`, under the names `--payloads` uses,
      then the manifest the same way.
   5. For each record taken out whose asset the new manifest does not list, remove its file. One that is
      already gone is fine and is not counted.

   One function gives a lighting kind's extension, for `--payloads`, `--list` and the removal.
   `LightBakeReport::lines` adds "listed N payloads in the world's manifest, removed M files" before the
   totals, so the totals stay last. A bake that fails leaves the folder as it was.
7. **The tool.** `light_bake` takes `list` (boolean, default false). With `payloads` too it is refused at
   `/list`. With `list` the output has `listed` and `removed`, both optional in its schema. The texts say
   `<world>.manifest`: the `world` argument, the not-found hint and the binary's usage. Say in the `list` text
   that it changes the world folder.
8. **Texts.** The usage of both binaries, and the `light bake` line in `eucalyptus-cook`'s, give the order:
   `world hlod`, `terrain shelter`, `light bake --list`. `command.rs`'s and `lib.rs`'s docs follow.

**Tests.** Bakes use few rays, as `light_command.rs`'s `QUICK` does. The hand-written worlds there are now
written as `manifest_name(AssetId(0xe0c41157))`.

`euc_world_cook/tests/world_command.rs`, on `box.obj` (1 m tall) and `tall.obj` (3 m tall), both 2 m wide:
- `cells_get_the_height_of_what_they_hold`. One cell holds a box scaled by 2 at y 2 and, in the night layer, a
  tall box at y -1: exactly -1 to 4. A cell with one tall box turned a quarter about X at y 10: 9 to 11 within
  1e-4. A level 1 cell's range holds the object that is in it. A box at y 0.1 has a range that, read as `f64`,
  holds 0.1 and 1.1.
- `a_cell_with_only_a_room_gets_the_rooms_height`: a room from -4 to -1 in a cell with nothing else gives
  exactly -4 to -1; a second room there from 5 to 8 makes it -4 to 8.
- `the_cooked_meshes_are_written_beside_the_manifest`: one `.mesh` for each mesh that `static_meshes`
  payloads name, cells', layers' and rooms', with the project cook's bytes. Two objects of one mesh give one
  file. Every payload the manifest lists has its file.
- `a_world_without_rooms_keeps_its_manifest`: the manifest it builds by hand gets the three objects' heights.
- The second run of an unchanged world still gives the same files and a report of one line.

`euc_world_cook/tests/manifest.rs`: `interior_payloads_of_a_kind_are_taken_out`: that kind only, by interior;
the interior, its other payloads and its dependencies stay; adding them back gives the same bytes.

`euc_lighting_bake/tests/world_folder.rs`, new, on folders written by `cook_world_hlod`, with 16 m leaf cells
and a room that holds a mesh with a second UV set (a `.gltf` with its buffer as a data URI):
- `a_cooked_folder_is_baked_and_listed`: the folder bakes with no file added by hand. The manifest lists each
  leaf cell's index and keys and the room's, with the ids `baked_lighting_asset` and its siblings give, and
  each file has its listed length. Every other payload, dependency, height and room is as it was. A second run
  has every step cached, removes nothing and leaves every file the same.
- `a_tall_cell_has_probes_to_its_top`: a cell whose content is 0 to 3 m has 3 layers at 2 m. A room alone in
  its cell at 500 to 503 m has 3 layers and its lowest probes at 501 m. Control: the same manifest with the
  range 0 to 0, as before this package, gives the first cell 1 layer.
- `one_cell_replaces_only_its_own`: after a full bake, `--cell` with another sky changes that cell's payloads
  and those of the rooms over it. All other records and files are the same bytes.
- `payloads_that_are_no_more_lose_their_files`: bake with two keys, then with one. The second keys' files are
  gone, `removed` is their number, and a file nobody listed stays.
- `the_world_cook_says_what_it_drops`: `world hlod` after a bake reports `lighting_dropped` equal to the
  number listed, counted by `euc_lighting`'s kind names, and the line that names the command. Baking again
  gives the folder of before, every step cached.
- `masks_and_baked_lighting_keep_each_other`: a `shelter` payload, added to a cell with objects by
  `from_manifest`, `take_payloads` and `add_payload` as the shelter command adds it, before the bake and after
  it. Both orders give the same manifest, with both kinds in it.
- `a_folder_that_does_not_fit_is_refused`, each by its message and with the folder unchanged: no manifest;
  `manifest.mwm` alone; two worlds without `world` (and with it, the right one is baked); `world` naming one
  that is not there; a `static_meshes` file cut short; a mesh removed. A leftover
  `<id>.mesh.tmp<32 hex>` does not stop the bake.
- `a_world_cooked_again_meanwhile_is_not_overwritten`: a unit test in `command.rs` of the function that lists,
  given other manifest bytes than the file's: the error, and nothing written.

`euc_lighting_bake/tests/light_command.rs`: `payloads_are_written_and_the_same_each_run` writes payloads
without `world` too, the same bytes. `bad_input_is_refused`: `--list` with `--payloads` is exit 64, and the
missing manifest's message. With `tools`: `the_tool_lists_as_the_command_does`: the same folder, byte for
byte, from the tool and the command; `list` with `payloads` is refused at `/list`.

`euc_world_render/tests/baked_lighting.rs`: `a_world_cooked_by_the_commands_streams_its_baked_lighting`. The
world of `world_with_room`, without its lamp, as a world file and its content: `cook_world_hlod`, then
`cook_light_bake` with `--list`, then the folder's files by id into `Rig`. It asserts what
`a_rooms_atlas_comes_and_goes_with_it` asserts, through one shared function, and that each active cell's page
is its bake's volume, bit for bit. `Assets` takes the slab's id from the cooked world. Without a device it
still cooks, bakes, opens the manifest and decodes every index and key, then returns.

**Settings.** None.

**Goldens.** None moves. The manifests of worlds cooked again change: cells have heights.

**Done when.** The tests above pass. So do all tests of `euc_world_cook`, `euc_terrain_cook`,
`euc_lighting_bake` (with `tools`), `euc_world_render` and `euc_engine_mcp_client`, `euc_engine_mcp`'s `lighting`
and `contract`, and `euc_verify`'s `surface_contract` and `doc_freshness`; `xtask check-deps`,
`check-server`, `check-settings` and `check-plan`; and the merge check. `grep -rn "manifest\.mwm"` finds it
only in the refusal, its test and records of the past.

**Review.** No payload format, manifest format, step version or shader changed. The manifest is the last file
each command writes. The bake removes only files of its own four kinds. No path or world id comes from the
wall clock or a default hasher. Nothing a game links gains `euc_lighting_bake`.

**Not in scope.** Lamps and captures in the world file. Lightmap UVs made by a cook command. Bake values
read from cooked materials. A room's own probes (LGT-67). Baking data layers. Terrain in the bake.
Removing the world cook's own old files.

**Built.** As planned. `add_heights` in `euc_world_cook/src/world_command.rs` gives the ranges; every file
of the folder goes out with `write_atomic`, the manifest last. In `euc_lighting_bake/src/command.rs`:
`find_world`, `files_by_id`, `check_folder` and `MadePayloads::list`; `PAYLOAD_KINDS` holds the four kinds and
their extensions for `--payloads`, `--list` and the removal.
- `--payloads` writes its files with `write_atomic` too, since both ways share one function.
- `rooms_leave_the_hlod_as_it_is` counted every `.mesh` file as a proxy's; it now counts the listed ones.
- The slab source the tests cook is in `euc_lighting_bake/tests/common/slab.rs`; `euc_world_render`'s streaming
  test includes the same file.
- In the streaming test the six cells and the room give 7 indexes and 21 keys; each active cell's page is its
  bake's volume bit for bit, and the room's atlas comes and goes as it does for the world cooked in memory.
- No setting, format, step version, shader or golden changed.

**Still open:**
- Done, LGT-68: the bake file had to name each material by hex asset id, and a world made by commands had no
  static lamps.
- Only meshes with a second UV set in their source get lightmaps: LGT-71.
- Files of the world cook that a new cook no longer writes stay in the folder. They are not listed and do no
  harm; an empty folder and a new cook clear them.
- A leaf cell the manifest does not list gets no probes, also when a larger object of a higher cell stands in
  it (LGT-22's limit). A leaf that only a shelter mask lists keeps the range 0 to 0, whatever the terrain's
  height.
- A cook, or a `light bake --list`, that stops between its first payload and its manifest leaves new files
  under an old manifest. A `static_meshes` or `static_lighting` length that differs is refused; one that is
  the same is not noticed. Running the same command again repairs it.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Baked fallback", Agent surface,
Implementation status); [world-partition.md](../../modules/world/world-partition.md) (Implementation status).

### LGT-67 A room's own probes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WPART-46, LGT-37 | review |

**Goal.** What is lit by probes in a room takes its light from probes in that room, so no daylight comes through its
walls: characters, props without lightmap UVs, reflections that fall back to probes, particles and fog. Outside of rooms
every read is what it was, to the bit.

**Read first.** `reviews/lgt67-ruling.md` (this ruling, under that name); `reviews/p5/wpart46-ruling.md`.
`euc_lighting/src/probe_pages.rs`; `page_at` to `probe_shadow_lights` in `euc_lighting/src/shaders.rs` and their twins
in `euc_renderer` (`fwd_page_at` in `src/shaders.rs`, `twin` in `src/forward_light.rs`); `probe_grid`,
`interior_scene` and `bake_interior` in `euc_lighting_bake/src/cell.rs`; `euc_world_render/src/baked_lighting.rs`.

**Change.**

| File | What |
|---|---|
| `euc_renderer/src/forward_light.rs`, `src/shaders.rs` | The layout's text, the room list, `fwd_own_page`, the twin |
| `euc_lighting/src/shaders.rs` | `own_page`, the same as `fwd_own_page` |
| `euc_lighting/src/probe_pages.rs`, `src/feature.rs` | Rooms beside cells: placing, keys, pages, lists, stats |
| `euc_lighting_bake/src/cell.rs`, `cell_payloads.rs`, `command.rs` | A room's grid, its bake, the filling, payloads, report |
| `euc_world_render/src/baked_lighting.rs` | Places a room's probes; no longer refuses them |
| Specs, `docs/guide/lighting-3d.md`, `progress.md` | Below |

**API.**

    // euc_lighting
    pub struct ProbeRoomDesc {
        pub bounds_min: WorldPos,
        pub bounds_max: WorldPos,
        pub keys: Vec<Vec3>,
        pub points: Vec<LightKey>,
    }
    impl LightingHandle {
        pub fn set_probe_room(&self, room: u64, desc: ProbeRoomDesc) -> Result<(), LightingError>;
        pub fn set_probe_room_key(&self, room: u64, key: usize, volume: Option<ProbeVolume>)
            -> Result<(), LightingError>;
        pub fn remove_probe_room(&self, room: u64);
    }
    // ProbePageStats gains `rooms` and `rooms_left_out`.
    // PagedProbes gains `build_with_rooms(cells, rooms, seams)`; `build` is that without rooms.

    // euc_renderer::forward_light
    pub const PROBE_ROOMS_PER_CELL: u32 = 16;
    // twin: `probe_sh_at(view, probes, p, normal)` and `paged_visibility_at(..)`; those of today are they
    // with no normal.

    // euc_lighting_bake
    // InteriorBake gains `probes: Vec<ProbeBakeCook>`, one a key.

Rooms and cells share one map of places inside, keyed by a private type that keeps their numbers apart, and one code
path for keys, blends and pages.

**Steps.**

1. **The twin and the layout.** `own_page(q, normal)`: the leaf cell's entry; then its rooms in order, the first that
   holds the point by D3; else the leaf's own page. A cell may have rooms and no page. `paged_sh`, `paged_visibility`
   and `probe_shadow_lights` begin with it. The neighbours of a seam are still found by `page_at`, which knows no
   rooms.
2. **The shaders**, both, term for term as the twin. The normal comes by one private variable of the shader, zero at
   the start and set where a surface's normal is known, before the first read; so no signature changes. In the resolve
   that is after the G-buffer's normal is read, in forward passes where `fwd_direct` and the ambient reads get theirs.
3. **The pages.** The lists stand behind the table, in the room kept for it at the buffer's head; the room doubles and
   the pages pack again when it is outgrown, as today. Lists are written again when a room or page comes, goes or
   moves. A room is in the list of each leaf cell that its box touches seen from above. The table covers cells only:
   without a cell that has probes there is no table, and rooms wait.
4. **The grid of a room**, D5. For an extent `L` and a spacing `s`: `n = ceil(L / s)`, at least 1, and the first probe
   at `(L - (n - 1) s) / 2`.
5. **The bake.** `bake_interior` bakes probes a key as `bake_cell` does, over `interior_scene`, whose scene does not
   change. Then the filling, after the cached step, so that no step's version changes: each buried probe takes the
   coefficients and shadow channels of the nearest one that was valid, ties to the lower index, and counts as valid.
   Every key fills from the same probes.
6. **Payloads and command.** `baked_interior_payloads` writes an index when there are probes or lightmaps. `--out`
   writes the volume as it does for a cell. The report's line has the probes. A world without interiors writes what it
   wrote.
7. **Streaming.** `Place::Interior` places its probes with the bounds from the manifest, under the interior's id. The
   refusal and its test go. A payload without probes, from before, still loads and reads the leaf's.
8. **Measure**, then the texts.

**Tests.** The room is WPART-46's: 6 m square, 4 m high, six slabs of 0.25 m, bounds at their outer faces.

| Test | Shows | By hand, must fail |
|---|---|---|
| `forward_light.rs`, unit: `a_room_is_read_before_its_cell` | In the room its page, outside the leaf's; two nested rooms, the smaller; two that touch, each its own; a room over two leaf cells in both; a cell with rooms and no page | Largest first |
| Same: `a_wall_has_two_sides` | A box with a face in the plane x = 0. A point on it with its normal inwards reads the room, with it outwards the leaf, also 1 mm to either side. The same with the face on the inside of a wall 0.25 m thick: the wall's outside reads the leaf | Leave the normal out |
| `probe_pages.rs`: `the_paged_reader_matches_its_twin`, with three rooms added | GPU and twin, with normals and without, coefficients and visibility | The box not drawn in, in one shader |
| Same: `without_rooms_nothing_changes` | The buffer of `build` and the results are those from before, bit for bit | |
| Same: `rooms_come_go_and_blend` | Added, removed, placed again, the list outgrown; two keys blend at the page; the 17th room is left out and counted, and comes in when another goes | A stale list after a repack |
| `cell_bake.rs`: `a_rooms_probes_are_all_in_it` | Rooms of 0.5 to 40 m a side: the grid by step 4, each probe inside, at most half a spacing from a wall, at most 4,096 | |
| Same: `a_sealed_rooms_probes_are_dark` | Sun and sky at noon, no lamp: every probe of the room at most 0.5% of one in the open. With a crate of 2 m over some: filled, valid, and as dark | Do not fill |
| Same: `a_lamp_in_the_room_is_in_its_probes` | Lit by the panel in it; the leaf's payload is what it was | |
| Same: worker counts 1 and 4; a second run is all from the cache | The same bytes | |
| `euc_world_render/tests/baked_lighting.rs`: `a_sealed_room_is_dark_at_noon` | The gate, below | Take the room's page out |
| Same: `a_rooms_probes_come_and_go_with_it` | Placed when `Active`, only the keys of the sun's pair read, gone with it, the host's page count as before. An index without probes still loads | |

**The gate.** Lavapipe, baked method, sun and sky at noon, no lamp in the room. A white slab without lightmap UVs, 0.3
m high, along each of the four walls and 5 cm from it, and one in the middle: every pixel of them, drawn deferred and
drawn forward, is at most 0.5% of the mean of the same slab outside in the sun. On the outer faces of the walls the
picture is the one without the room's page, bit for bit.

**Printed, no gate.** The same room with a door of 1 by 2 m open to the outside: the light on the floor along a line
through the door, from 1 m inside to 1 m outside, and the step at the box's edge. Over 25%: send me the figure and the
picture.

**Bench.** No entry. `measure_probe_pages`, medians of 5 runs in turn: paged with no rooms at most 5% over the commit
before; with 1, 4 and 16 rooms over the cell printed. With 16 more than 25% over none: send the figures. Printed too:
the seconds a room's bake takes, and the bytes of its page.

**Settings, goldens, formats.** None. `MBLC` and `MBLK` stay version 1, no cook step's version changes, no golden
moves. If one does, this package has a bug. Every pipeline that includes these functions compiles again; the test that
holds the shaders to Windows' compiler (LGT-65) runs.

**The rest.** *Module spec*: "Baked fallback", and the status line of "Leaking" under the baked method. *WPART-46*:
strike the first of its open points. *Guide*: rooms get probes of their own from `light bake`; bounds reach to the
outer face of the walls and no farther (D7); a flat of several rooms is one interior, and light still passes between
them.

**Limits to write down.** Light steps at an open door. Within one interior, probes still see through its inner walls.
Leaf probes that stand in a room still darken what is outside, close to its wall. A cell of the fog or of the lighting
volume that reaches through a wall mixes both sides. A moving door is baked open. More than 16 rooms over one leaf cell:
the largest read the leaf's probes.

**Not in it.** A blend at doors. Captures of a room's own. Probes that know the walls between them. Leaf probes left out
in rooms. A new setting.

**If it grows past an M.** Steps 1 to 3 with their tests are one commit, and are of use alone. Steps 4 to 7 go to a
package of their own.

**Done when.** The tests pass and the changes by hand fail as told; the gate holds deferred and forward; the reads
without rooms are those from before; the bench is as said; the usual gate passes.

**Review.** The Decision Maker, with the gate's figures, the bench, the step at the door, and three pictures: the room
at noon before and after, and the door.

**Built (review).** Steps 1 to 8. Tests as in the table, but:
- The reader against its twin with rooms is `rooms_match_their_twin`, with four rooms, one of them over a cell
  without a page. That nothing changes without rooms is in it and in `the_paged_reader_matches_its_twin`: the
  buffer of `build` is the table, the pages and nothing else, and reads after the rooms have gone are those from
  before, to the bit.
- `a_rooms_probes_are_all_in_it` is a unit test of the grid in `cell.rs`, over 512 sizes.
- In `baked_lighting.rs` the coming and going is in `a_rooms_atlas_and_probes_come_and_go_with_it`, and the index
  without probes in `a_room_baked_without_probes_still_loads`.
- New: `the_smallest_room_comes_first`, `the_shaders_choose_a_room_alike` (the two shaders' text),
  `buried_probes_take_the_nearest_ones_light`, `a_room_whose_probes_are_all_buried_bakes_nothing`.

Each change by hand of the table fails its test.

| Measured (lavapipe) | |
|---|---|
| The gate, brightest pixel of slabs and walls against a slab in the sun | 0.000 %, deferred and forward; 82.8 and 84.9 % without the room's page |
| Outer faces | The same to the bit |
| Resolve, five runs of five in turn with the commit before, median and range | Paged 2.931 ms (2.911 to 3.154) against 2.931 (2.893 to 3.145) |
| With 1, 4 and 16 rooms over the cell | 2.971 (2.959 to 3.227), 3.151 (3.065 to 3.342), 3.527 (3.485 to 3.842): 1, 8 and 20 % more |
| A room of 6 by 4 by 6 m, one key, 1,024 rays | 144 probes in 0.27 s on 4 cores; a page of 20,784 bytes, 8,420 on disk |
| The step at a door in the noon sun, on a white plank | 3.667 to 1.758, 52 % (1.5 % with the cells' probes) |
| The same in the shade | 0.548 to 0.153, 72 % (8.6 %) |

`measure_probe_pages` and `measure_a_room_with_an_open_door` print them; the second writes the pictures too.

**Differs.**
- D4 gave as its reason that both sides are near each other at an opening. They are not: the room's first probe
  stands half a metre behind the wall. The step stays, by `reviews/lgt67-door-ruling.md`; LGT-69 blends it.
- The shaders look a point's page up once and remember it (`own_page` round `find_own_page`). Without that 16
  rooms cost 41 %. The twin has no need of it.
- `InteriorScene` gains `probes`, the room's grid. The bytes of an `InteriorBake`'s volume are the filled one's,
  not the cache's.
- An interior with no mesh at all has probes too, so it has payloads now.
- `light_bake`'s answer has `probe_volumes` for an interior.
- A sprite is lit as a surface that faces the viewer, so near a wall it may read the room it faces into.
- The forward shaders' text changed, so the translucent and particle materials have new module hashes (four pins in
  `euc_materials/src/compile.rs`) and a game cooks those pipelines again. No picture golden moved.
- No test holds the shaders to Windows' own compiler: LGT-65 checked them in Wine by hand, and that was not done
  again here. The new functions write no part of a vector by its index in a loop, which is what it refused.

**Reviewed** by the Decision Maker (delegated), 2026-12-29: approved, `reviews/lgt67-review.md`. Its four changes are
in: the reader now does another read before each one, which fails without the normal or the point in what the shaders
remember; a room is placed again elsewhere without going first; the world partition spec and the guide.

**Spec.** [lighting-gi.md](../../modules/rendering/lighting-gi.md) ("Baked fallback", Implementation status);
[world-partition.md](../../modules/world/world-partition.md) ("Interiors and portals", Implementation status).

### LGT-69 Light goes through a doorway without a step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | LGT-67 | review |

**Goal.** Where a room's own probes begin at an open door, what is lit by probes changes over a metre and not in a line.
Walls still stop light, a closed door does too, and every read outside of a room is what it was, to the bit.

**Read first.** `reviews/lgt67-door-ruling.md`, `reviews/lgt67-ruling.md`. `own_page`, `paged_sh`, `paged_visibility`
in `euc_lighting/src/shaders.rs`, their twins in `euc_renderer`, the room lists in `probe_pages.rs`; `PortalRecord`,
`portal_openness` and `portal_sealed` in `euc_world/src/portal.rs`; `corners` in `src/view.rs`; `sync` in
`euc_world_render/src/baked_lighting.rs`.

**API.**

    // euc_lighting
    pub struct ProbeOpening {
        pub centre: WorldPos,
        pub normal: Vec3,              // either way; the box says which side is in
        pub half_extents: [f32; 2],    // width, height
        pub to_room: Option<u64>,      // None: outside
        pub open: f32,                 // 0 to 1
    }
    impl LightingHandle {
        pub fn set_probe_room_openings(&self, room: u64, openings: &[ProbeOpening]) -> Result<(), LightingError>;
    }

**The layout.** The unused word of a room's second entry becomes the entry index of the room's openings, 0 for none.
That block is one entry with their number in `x`, then four entries an opening: the centre on the box's edge, and the
bits of the other room's page (`PROBE_NO_PAGE`: the leaf's page at the point); the normal into the room, and half the
width; the width's axis, and half the height; the share it is open, and 1 or one half for D2.

**The weight** of a point `q` in the room, for an opening with centre `c`, normal `n` into the room, axes `u` and `v`:

    d = max(dot(q - c, n), 0)
    out = max(|dot(q - c, u)| - half_width, |dot(q - c, v)| - half_height, 0)
    w = share * open * max(1 - d / 1.0, 0) * (d > 0 ? max(1 - out / (0.5 * d), 0) : (out > 0 ? 0 : 1))

The axes are those of `corners` in `euc_world/src/view.rs`: the height as near to straight up as the normal allows.
The record does not say how a hatch is turned (`|n.y| > 0.99`). Sight takes the square that holds it; light takes the
square that is in it whichever way it is turned, half a side being the smaller half extent over √2, so that none comes
through the floor beside it.

**Steps.**

1. **The twin.** `own_page` gives the page and, when it is a room's, the opening with the greatest weight, its page and
   that weight; the first of two equal ones. `paged_sh` and `paged_visibility` mix the two pages' results by it. A page
   without an answer counts for nothing, and the other for all. A light that the other page's channels do not hold is
   seen whole by it, as at a border between cells today.
2. **Both shaders**, term for term. The weight is kept beside the page that `own_page` remembers.
3. **The pages.** Openings are written with the lists, and again when a page moves, a room comes or goes, or `open`
   changes. A room whose neighbour is not loaded reads the leaf's page through that opening. At placing, a centre that
   is not on the box is moved along the normal to the box's nearest face. More than 4: the largest by area, then in
   order. Refused: what is not finite, no normal, a size of 0.
4. **Streaming.** With a room, its portals from the partition's graph, those that lead into it from other rooms too,
   with openness, 0 while sealed. `sync` hands them over again when one has changed by 0.02, or is 0 or 1 and was not.
5. **Measure**, then the texts.

**Tests.**

| Test | Shows | By hand, must fail |
|---|---|---|
| `forward_light.rs`, unit: `an_opening_blends_only_its_doorway` | The weight at the edge, at 0.5 and 1 m, beside the jamb at several depths, behind the wall; half open; closed. Two rooms: one half from both sides at the edge | The rectangle not widened, or widened by all of the depth |
| Same: `a_hatch_and_a_slanted_door` | Openings in a floor and in a wall at 30° | |
| `probe_pages.rs`: the reader against its twin, with openings | GPU and twin, coefficients and visibility | One shader with another depth |
| Same: `without_openings_nothing_changes` | The buffer and the results of LGT-67, bit for bit | |
| Same: `an_opening_follows_its_door` | `open` from 1 to 0 and back, the other room gone and back, a repack | A stale page after the repack |
| `baked_lighting.rs`: `light_goes_through_a_doorway_without_a_step` | The gate, below | `share` 0 |
| Same: `a_sealed_room_is_dark_at_noon`, with a closed door in the manifest | LGT-67's gate holds as it is | Openness not read |

**The gate**, along LGT-67's plank, a reading every 10 cm: at the box's edge at most 3 %; from each reading to the
next at most 12 % of the light outside; inside, never up again by more than 2 %. The same for the door away from the
sun. Outside of the box the picture is LGT-67's, bit for bit. On the inner face of the wall with the door, from 20 cm
beside the jambs on, too.

**Bench.** No entry. `measure_probe_pages`, medians of 5 runs in turn: with no rooms and with rooms without openings
at most 5 % over LGT-67; 16 rooms with 4 openings each printed, for a view that is not in a doorway and for one that
is. More than 15 % over 16 rooms without: send the figures.

**Settings, goldens, formats, bakes.** None. No payload changes, and a world baked for LGT-67 needs no new bake.

**The rest.** *Module spec*: the limit about doors goes, and what is below comes. *Guide*: a portal is what lets light
go through smoothly; an opening without one steps. *`progress.md`*.

**Limits to write down.** A door is baked open, so a room behind a closed one keeps the light that came in by it. The
light a metre into a room is a mix and not measured light. Two doorways that meet in a corner may show a line between
them. An opening without a portal steps, and so does the rim of a hatch.

**Not in it.** Leaf probes that stand in rooms. Probes for closed doors. Windows, unless a game gives them portals. A
closer grid at doors.

**Done when.** The gate and the tests hold, the changes by hand fail as told, the bench is as said, the usual gate
passes.

**Review.** The Decision Maker, with both lines before and after, the bench, and three pictures: the door from outside
and from inside, and a character-high post standing in the doorway.

**Built, and what differs.** As written: `opening_weight`, `through_openings` and the mix in the twin and in both
shaders, one text; `place_openings` and the blocks behind the lists in `probe_pages.rs`; `follow_portals` in
`baked_lighting.rs`.

- **The other side of a door to the outside is read with its seams,** as a point outside would be. With the leaf's page
  alone a building at a cell's border would step.
- **Visibility, in a blend only:** a page that has the light and no valid probe near the point does not count. Everywhere
  else it reads 1, which would let the sun in at a doorway whose leaf probes are buried in the building.
- **Every chosen opening has its place in the buffer, open or shut,** and the open ones are written first. So a door that
  moves writes the openings and no page is packed again.
- **The share is one half only while the other room has a page and reads an opening back to this one.** Else it is 1:
  the leaf cell and a room around this one do not blend on their side.
- **An opening whose normal never meets the box, or only more than 0.5 m away,** is left out, not refused: one wrong
  portal must not cost a room the others. A portal goes to both of its rooms, so a flat gets the door of a cupboard
  that is an interior of its own; moved to the flat's outer wall it lit a patch there (found by the review).
- **The gate measures the step from one centimetre to the next** and not over 5 cm: in the shade the light outside falls
  by 8 % over 5 cm towards the wall by itself, with the cells' probes too. "The light outside" of the 12 % and the 2 % is
  the reading a metre before the door.
- **Limits not foreseen:** two rooms whose boxes overlap keep a part of the step, by what the overlap is of a metre. A
  lamp that only the leaf's channels hold is seen whole behind the door.
- The module hashes of the translucent and particle materials change again, as in LGT-67.

| Along the plank, on lavapipe | Door shut to light, as in LGT-67 | Open |
|---|---|---|
| The step at the box's edge, in the sun | 51.9 % | 0.9 % |
| The same in the shade | 70.0 % | 2.4 % |
| The most from 10 cm to 10 cm, in the sun and in the shade | | 8.9 %, 7.7 % |

Outside of the box, and on the wall beside the door from 20 cm on, no bit differs. The sealed room, with its door open
and sealed, is at 0.000 %.

| `lighting.resolve`, 256², medians of 5 runs in turn, ms | LGT-67 | LGT-69 |
|---|---|---|
| Paged, no rooms | 5.003, 4.986 | 4.962, 4.939 |
| 16 rooms apart from the view | 6.457, 6.446 | 5.861, 5.890 |
| The same with 4 openings each | | 5.890, 5.754 |
| The view's ground in 16 rooms | | 6.678, 6.563 |
| The same, all of it within a metre of open doors | | 8.887, 8.633 |

A pixel in a doorway reads two pages: a third more when all the picture is one.

**After the merge check: the read is in the shader once.** `xtask web-3d` did not settle in its 420 s. As first written
the two pages were read in a row, which put the whole read into the shader twice. SwiftShader, which Chrome draws with
where there is no graphics card, then took half as much again on every pixel, also without paged probes. Now both pages
are read in a loop of one turn or two, and the four shadow channels in one of four, with the same results.

| SwiftShader (the one in Chrome, by itself), `lighting.resolve`, 128², ms | LGT-67 | First | Now |
|---|---|---|---|
| Flat probes | 116 | 179 | 120 |
| Paged, no rooms | 119 | 173 | 120 |
| 16 rooms apart from the view | 119 | 175 | 125 |
| The view's ground in 16 rooms, all of it within a metre of open doors | | 186 | 128 |

On lavapipe the new form takes 1.48 ms with paged probes and no rooms against 1.39 to 1.44, and 2.87 to 2.93 behind
doors against 2.87 to 2.89. Without the short way for a point away from the border band (one more copy of the read)
SwiftShader took 4 % less, but lavapipe 24 % more, so it stays. The form that merged, with the channels in an array,
was timed once more: 120 to 127 ms on SwiftShader, 133 behind doors; on lavapipe, paged without rooms, 1.65 to 1.69 ms
against 1.54 to 1.60 for the form before, run in turn; the spread of single readings is up to 15 %. To measure on
SwiftShader: `measure_probe_pages` with `VK_DRIVER_FILES` set to the `vk_swiftshader_icd.json` beside Chrome, a 128²
view and few frames. After these timings the loop over the four shadow channels was changed to write into an array and
not into a vector's part by index, which Windows' own compiler gives up on (LGT-65); the results are the same, and
that compiler was not run on it. Review: `reviews/lgt69-loop-review.md`.

**By hand, all fail as told:** the rectangle not widened, and widened by all of the depth; one shader with another depth;
a page without valid probes counted; the leaf's page not read; openings that changed not written; openings not written
with the lists; the share one half without the other room, and whole with it; the seal not read; nothing handed over.

### LGT-70 Bright lines on shaded ground

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | LGT-67 | review |

**Scope.** Outline, filed by `reviews/lgt67-review.md`; expand before starting. In the baked method, on flat ground
that is partly in a building's shade, thin lines run right across the picture along rows of pixels, as bright as full
sun. They are in the pictures with the room's probes and without, so they are older than LGT-67. A row of a flat floor
has one view depth, so look first at what is chosen by depth (a cascade's border, a step of the depth reads). To see
them: `EUC_ROOM_SHOTS=<dir> cargo test -p euc_world_render --test baked_lighting open_door -- --ignored`, the picture
`shady-door-outside-cells.png`.

**Cause.** The cell bake puts the lowest probes half a spacing over the lowest content. On flat ground every point is
then exactly half a spacing under them, and that was also the limit where a reader dropped the probes. A position read
back from the depth buffer lies a hair above or below the ground, alike for a whole row of a level view. The rows below
the limit had no probe: the baked sun shadow read 1, and the sky's plain light took the place of the probes'. So the
lines are in both shadow methods, and they need only flat ground and baked probes, not a building.

**Built.** `euc_renderer::forward_light::PROBE_REACH`, 0.55 of a spacing in place of 0.5, in the resolve, the forward
shaders and the CPU twins, for pages above and below their grid and for one volume's shadow channels on every side.
Which probes are read and their weights are as before: only points that had none get some. A page's border to the next
cell is not touched. The bake, its bytes and its version are as before. Four hash pins of the translucent and particle
materials change.

The light of a flat volume (`probe_sh`) still ends at its outermost probes, so a surface that lies exactly on that layer
can show such rows: place the lowest layer half a spacing over the ground. Review: `reviews/lgt70-review.md`.

In the picture above three rows read 3.11 to 3.12 beside 1.01, 1.41 and 2.12; now 1.01, 1.41 and 2.13. No other pixel of
the two columns looked at changes, in six settings of the shadows, the ambient occlusion and the lighting volume.

**Test.** `flat_ground_in_the_shade_has_no_bright_rows` (with 0.5: row 398 of the first column reads 3.16 beside 2.25);
the twins at 0.52 and 0.6 of a spacing; the two shaders' constants against each other and the CPU's.

### LGT-68 A world file's lamps, captures and material colours reach the bake

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-66, LGT-67 | review |

**Goal.** A world file lists its static lamps and reflection captures, and its objects' own materials give the bake
their colours. `eucalyptus-cook world hlod --out` and `light bake --list` then light a room by its lamp, with the
colour of its walls, and nothing is listed by hex id. Ruling: `reviews/lgt68-ruling.md`.

**Read first.** The ruling. `reviews/p5/lgt66-ruling.md`. `euc_lighting_bake/src/{lighting_payload,command,cell}.rs`;
`euc_world/src/static_mesh.rs`; `euc_world_cook/src/{world_command,statics,hlod_atlas}.rs`; the tests
`euc_lighting_bake/tests/{world_folder,cell_bake,fuzz}.rs` and `euc_world_cook/tests/world_command.rs`.

**Change.**

| File | What |
|---|---|
| `euc_world/src/static_lighting.rs`, new | The `MSLG` format, moved; `StaticCapture` |
| `euc_lighting_bake/src/lighting_payload.rs` | What needs lighting's types: `point_light`, `area_light`, `capture_desc`, `static_capture` |
| `euc_lighting_bake/src/cell.rs` | `gather` finds lights by the ground |
| `euc_lighting_bake/src/command.rs` | `DirContent::material` reads `.bake_material` files |
| `euc_world_cook/src/lights.rs`, new | `build_static_lighting` |
| `euc_world_cook/src/material_colour.rs`, new | `bake_colour` |
| `euc_world_cook/src/world_command.rs` | The two lists, the payloads, the colours, the report |
| Tests of these crates and of `euc_world_render` that make a `StaticLight` | The constructors' new names |

**API.**

    // euc_world::static_lighting: StaticLight, StaticLightShape, StaticLighting, STATIC_LIGHTING_NAME, _KIND, _MAGIC,
    // _VERSION and MAX_STATIC_LIGHTS as they are in euc_lighting_bake, with WorldError for BakeError, and:
    /// A reflection capture as its level places it: where it is seen from, its box, how far inside of
    /// the box its weight reaches 1, and its face's texels.
    pub struct StaticCapture {
        pub position: WorldPos,
        pub centre: WorldPos,
        pub half_extents: Vec3,
        pub rotation: Quat,
        pub blend_m: f32,
        pub face_size: u32,
    }
    impl StaticLight {
        /// `rgb`, linear, scaled to luminance 1; black stays black.
        pub fn unit_color(rgb: [f32; 3]) -> [f32; 3];
    }

    // euc_lighting_bake
    pub fn point_light(position: WorldPos, common: &LightCommon, light: &PointLight) -> StaticLight;
    pub fn area_light(position: WorldPos, rotation: Quat, common: &LightCommon, light: &AreaLight) -> StaticLight;
    pub fn capture_desc(capture: &StaticCapture) -> CaptureDesc;
    pub fn static_capture(desc: &CaptureDesc) -> StaticCapture;

    // euc_world_cook
    /// One `static_lighting` payload a cell that has a light or a capture, in manifest order.
    pub fn build_static_lighting(
        grid: &GridDesc,
        world: AssetId,
        interiors: &[InteriorDesc],
        lights: &[StaticLight],
        captures: &[StaticCapture],
    ) -> Result<StaticLightingBuild, String>;
    /// What a cooked material is to a light bake: linear colour and emission, and whether its back is
    /// the inside of something.
    pub struct BakeColour { pub albedo: [f32; 3], pub emission: [f32; 3], pub one_sided: bool }
    pub fn bake_colour(material: &HlodMaterialBytes) -> Result<BakeColour, String>;
    // WorldHlodReport gains `static_lights`, `static_captures` and `colourless: Vec<String>`.

The world file, both lists optional:

    lights: [
        // Lumens; a bulb has 800 to 1,600. `color` is linear, white when left out; only its hue counts.
        (position: (21.0, 2.4, 5.0), kind: Point(lumens: 800.0), color: (1.0, 0.8, 0.55)),
        // Nits. It shines along its own -Z; `rotation` is optional, `two_sided` false when left out.
        (position: (21.0, 2.9, 5.0), rotation: (-0.70710677, 0.0, 0.0, 0.70710677),
         kind: Rect(width: 1.2, height: 0.3, nits: 3000.0)),
        (position: (29.0, 3.0, 9.0), kind: Disc(radius: 0.2, nits: 8000.0), two_sided: true),
    ],
    captures: [
        // `centre` is the position when left out; `rotation`, `blend_m` (1.0) and `face_size` (128) are optional.
        (position: (21.0, 1.5, 5.0), half_extents: (3.0, 1.5, 3.0)),
    ],

**Steps.**

1. **Move the format.** The payload's bytes, its checks and its one order stay. The order needs lumens:
   `PI * nits * area * sides`, in the same order of `f32` operations as `units::area_lumens`. `StaticCapture`'s check
   has `CaptureDesc::check`'s rules. `euc_lighting_bake` exports the moved names, so
   `euc_lighting_bake::STATIC_LIGHTING_KIND` still works. Land this step as a commit of its own, with every old test
   green.
2. **Lights by the ground** (`gather`). A cell's `static_lighting` is read when its content's bounds meet the reach on x
   and z, whatever their heights, or when it hosts a room near by, as now. `static_meshes` stay with the full test. What
   lies in the reach is still decided light by light.
3. **The lists.** Each light goes to the host cell (`GridDesc::assign`) of the smallest interior, by volume, whose
   bounds hold it, the lower id among equals; else to `CellId::from_world(position, 0, grid)`. Each capture goes to
   the leaf cell. The payload's asset is `AssetId::derive(world, "static_lighting/<cell>")`, its file
   `<asset>.static_lighting`. Refused, with the list's name and the entry's number from 0, before anything is cooked:
   a position outside of `GridDesc::world_bounds`; what `StaticLight` or `StaticCapture` refuses. A world without the
   two lists gives the manifest and the files of before, byte for byte, with step 4's beside them.
4. **The colours.** For each material that is some object's first one, objects in layers and interiors too, take
   `cooked_material` and `bake_colour`, and with `--out` write
   `(albedo: (..), emission: Some((..)), one_sided: ..)` to `<material>.bake_material` with `write_atomic`. Colours are
   clamped to 0 to 1, emission to 0 and above. Texels are read with `level_rgba8`, sRGB ones made linear, and summed as
   `f64` in row order. Under a mask each texel weighs its alpha; if all are 0, the mean without weights. UV sets, vertex
   colours, metal and roughness do not count. What cannot be read goes to `colourless` as "material <path>: <why>".
5. **The report.** After the static meshes: "N static lights, M captures", when there are any. For each `colourless`
   entry a line that ends "list it in the bake file's `materials`".
6. **The bake.** `DirContent::material`: the bake file's entry; the default grey for `AssetId::NONE`; the folder's
   file, read as an entry of `materials`; else the error of today, which now also says "and the world's folder has no
   colour for it". The files count among those that are found by id, so no two of one id.

**Tests.**

| Test | Shows | By hand, must fail |
|---|---|---|
| `euc_lighting_bake/tests/cell_bake.rs`, `fuzz.rs`: the payload tests there are, and one with its bytes written out | The move changed no byte | One field moved |
| `the_worlds_lights_are_lightings`: `unit_color` against `LightCommon::linear_color`, `StaticLight::lumens` against `units`, `StaticCapture`'s check against `CaptureDesc`'s, over a table of good and bad ones | `euc_world`'s copies of three rules | Another weight for green; faces up to 2,048 |
| `a_lamp_high_over_its_cell_lights_its_neighbour` in `cell_bake.rs`: content 0 to 1 m, a lamp at 8 m, 1 m from the border; the neighbour's content at 7 to 9 m, a margin of 2 m | Step 2 | The old test of the height |
| `lights_find_their_cells` in `euc_world_cook`: one outside, one in a room whose host is a level 1 cell, one in a room in that room, one just out of the bounds; a capture in the room | D3, D4 | The leaf cell for a room's lamp; the larger room; the host for a capture |
| `a_world_without_lights_is_as_before`: the folder and the manifest | Step 3 | An empty payload written |
| `a_light_leaves_the_height_alone`: a lamp at 8 m over a box of 1 m | D5 | `include_height` for the lamp |
| `bad_lights_are_named`: outside of the world, no radius, `nan` lumens, a face of 100 | Step 3 | |
| `a_materials_one_colour`: factors alone, exact; a texture half black and half white, 0.5 within 0.02; masked green on clear black, the green within 0.02; an emissive texture; two sided | D7, D8 | The mean of the sRGB bytes (0.21); no weight by alpha; another slot's texture |
| `a_room_is_lit_by_its_lamp` in `world_folder.rs`, the gate | See below | No lights written; the colours not read (grey for all) |
| `the_bake_file_wins`: a colour in the bake file over the folder's; a material without either refused by name | D9, D10 | The folder's first |

**The gate.** A project whose objects have an OBJ's own materials: a closed room, 4 m by 3 m by 4 m, of white slabs with
one red wall, and nothing in the bake file but one key without sun and with a black sky. `world hlod --out`, then
`light bake --list`, both through their functions. With a lamp of 800 lm in the middle of the room:
- every probe of the room is above 0 in all channels;
- the probe nearest the red wall has at least 1.2 times the ratio of red to green of the one nearest the wall across;
- the leaf cell's probes outside of the walls are at 0.
Without the lamp every probe is at 0. A second run is all cached and leaves every file the same.
If 1.2 is not reached, send the two ratios and do not move the line yourself.

**Bench.** None at run time. Give the time of `world hlod` on the test's folder with and without step 4, and the size of
what it adds.

**Settings, goldens, formats.** None. `MSLG` stays version 1. The files `.static_lighting` and `.bake_material` are
new in a cooked world's folder.

**The rest.** `world_command.rs`'s and `command.rs`'s heads: the two lists, the new files, and that `materials` is
only needed to set a colour by hand. LGT-66's two **Still open** bullets on materials and lamps: "Done: LGT-68", with
LGT-71 for the UVs. The lighting spec ("Baked fallback", Implementation status), the world partition spec's list of
what `world hlod` writes, `progress.md`. The guide, `lighting-3d.md`: a section "Bake a world's lamps" with the
example above, that the game still sets the same lamps with `set_light` until LGT-72, and how
`WorldBakedLighting::sync` asks for them.

**Limits to write down.**
- One colour a material: a wall half red and half white bounces pink. Metal bounces as if it were painted.
- A masked or clear material stops light as a solid one does.
- A lamp in a data layer, a spot light and a colour temperature have no place in the file.
- A cell that holds only a lamp has the height range 0 to 0.
- Two lamps in one place are two lamps.

**Not in it.** Lightmap UVs (LGT-71). Lamps at run time (LGT-72). Lights read from entity payloads. Cones in the tracer.
The light of lamps in the HLOD.

**If it grows past an M:** steps 1 to 3 land first as they are, with the gate without its red wall; steps 4 to 6 follow
under the same number.

**Done when.** The tests and the gate pass, with each control tried by hand; the tests of `euc_world`,
`euc_world_cook`, `euc_terrain_cook`, `euc_lighting_bake` (with `tools`) and `euc_world_render`; `doc_freshness`;
`xtask check-deps`, `check-server`, `check-settings`, `check-plan`; and the merge check.

**Review.** Step 1's diff as a move; the gate's probes in a table; one picture of the room with the lamp, drawn by
`euc_world_render`'s test, if a device is there.

**Built, and what differs.** As written, in four files of their own: `euc_world/src/static_lighting.rs`,
`euc_lighting_bake/src/lighting_payload.rs` (what needs lighting's types), `euc_world_cook/src/lights.rs` and
`material_colour.rs`.

- **The renderer's emission is in nits,** as the ruling asked to check: `pbr_from_ir` hands `MaterialIr::emissive`
  over as it is, the G-buffer keeps it, and the resolve adds it to the light a surface sends back. So the bake's factor
  is 1.
- **A point light with a `rotation` or `two_sided` is refused too.** Neither means anything on it.
- **The error of the payload is `WorldError::BadStaticLighting`,** a new variant, since a payload does not name its cell.
- **A light's own fault is found before the cook** also by `terrain shelter`, which reads the same file.
- **The file's extension is a constant,** `BAKE_MATERIAL_EXTENSION`, that both crates use. A file of another extension
  by a material's id is no colour.
- **From the review (`reviews/lgt68-review.md`):** the texts say that only a point light is set again at run time
  (`only_an_area_lights_direct_light_is_baked`), and the cook removes the colour file of a material that has none any
  more. Beside the package: a release build wrote a cell's zero height as -0.0, since the compiler dropped an addition
  in front of `min` and `max`.
- **An HDR texture's texels count as 1 at most,** since `level_rgba8` clamps them.
- `BAKE_MATERIAL_EXTENSION`, `static_lighting_asset_id`, `StaticLightingBuild::add_to_manifest`, `StaticLight::check`
  and `StaticCapture::check` are public beside what the ruling lists.

The gate's room, 512 rays a probe and a metre apart: every probe above 0 with the lamp and at 0 without it, and those of
the leaf cell outside of its walls at 0.

| Red over green, the probe nearest to the middle of | |
|---|---|
| the red wall | 3.26 |
| the white wall across | 1.61 |

That is 2.03 times, against the 1.2 asked for. In a room of the same size with a table in it, drawn with the lamp at run
time too, the table's shaded side has 10.0, 5.7 and 5.7 nits, and none without the lamp in the world file. By hand: 800
lm over the room's 68 m² of white and red give 12 and 5 nits (`measure_a_room_lit_from_a_world_file` writes the
pictures).

| `world hlod` on the gate's folder, all cached, median of 21, two rounds, ms | |
|---|---|
| With the colours | 2.73, 2.95 |
| Without | 2.78, 2.89 |

The two colours are 154 bytes. One textured material takes 0.6 ms at 2048² and 0.2 ms at 256².

**By hand, all fail as told:** a field of the payload moved; another weight for green; faces up to 2,048; the old test of
the height; the leaf cell for a room's lamp, the larger room, the host for a capture; an empty payload; the lamp's height
in its cell's; the mean of the stored bytes, no weight by alpha, another slot's texture; no lights written; grey for all;
the folder's colour first.

### LGT-71 Lightmap UVs from the mesh's own cook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-68 | review |

**Goal.** A static mesh whose source asks for it has lightmap UVs after its own cook, under its own asset id. The two
commands `world hlod` and `light bake --list` then give it a lightmap, and the running world draws it, with no other
step. Ruling: `reviews/lgt71-ruling.md`.

**Read first.** The ruling. LGT-20, LGT-21, LGT-22 and LGT-23 in this file. `layout_charts` in
`euc_geometry_build/src/charts.rs`; `mesh.rs`, `mesh_lod.rs`, `cook_scene`'s mesh loop in `cook.rs` and
`load_scene_as` in `content.rs`, all in `euc_asset_pipeline`; `mesh.rs` and `Loader` in `cell.rs` of
`euc_lighting_bake`; `paper_rig` in `euc_world_render/tests/baked_lighting.rs`.

**Change.**

| File | What |
|---|---|
| `euc_asset_pipeline/src/lightmap_uvs.rs`, new | The setting, the layout and the split of the vertex streams |
| `euc_asset_pipeline/src/ir.rs` | `MeshIr::lightmap_resolution` |
| `euc_asset_pipeline/src/mesh.rs` | `MSH2` version 4; the field through `optimize_mesh` and `simplify_mesh` |
| `euc_asset_pipeline/src/mesh_lod.rs` | No sloppy pass for such a mesh |
| `euc_asset_pipeline/src/cook.rs`, `content.rs` | Both call the one function |
| `euc_lighting_bake/src/mesh.rs`, `cell.rs` | The split is the pipeline's; the bake reads the size |
| `euc_lighting_bake/src/command.rs` | The report's line |

**API.**

    // euc_asset_pipeline, with the feature `mesh`
    /// Part of a scene's cache key where its source asks for lightmap UVs.
    pub const LIGHTMAP_UVS_VERSION: u32 = 1;
    /// A source's importer setting `lightmap_uvs`.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct LightmapUvSettings {
        /// Texels a metre the layout is made for, in the mesh's own metres; `None` lays out none.
        pub texels_per_m: Option<f32>,
    }
    impl LightmapUvSettings {
        pub fn from_importer(importer: Option<&ImporterMeta>) -> Result<Self, AssetError>;
    }
    /// `mesh` with lightmap UVs in its second UV set, its vertices split where two charts meet. As it
    /// is when none are asked for, when it has a second set already, and when it has joints or morphs.
    pub fn with_lightmap_uvs<'a>(mesh: &'a MeshIr, settings: &LightmapUvSettings)
        -> Result<Cow<'a, MeshIr>, AssetError>;
    impl MeshIr {
        /// Each vertex copied from `remap`'s, with these triangles and this second UV set.
        pub fn split_for_uv1(&self, remap: &[u32], indices: &[u32], uv1: &[[f32; 2]], resolution: u32)
            -> Result<MeshIr, AssetError>;
    }
    // MeshIr gains:
    /// The side in texels that `uv1` was laid out for as lightmap UVs; 0 for a source's own.
    pub lightmap_resolution: u32,

**Steps.**

1. **The split.** Move the body and the checks of `LightmapUvs::apply_to_mesh` to `MeshIr::split_for_uv1`, and let
   `apply_to_mesh` call it. Its tests stay where they are and stay as they are.
2. **The setting.** `from_importer` reads `false`, `true` (4 texels a metre) or a number from 0.25 to 64. Anything
   else is an error that names the key, as `lods` does. Padding is 2 texels and the largest layout 1024, as
   `LightmapSettings::uv_settings` has them.
3. **The cook.** In the mesh loop, `with_lightmap_uvs` runs on the imported mesh and `optimize_mesh` on what it gives.
   `cook_collider` still gets the imported mesh. The mesh processors get the imported mesh and the cooked bytes, as
   today. The scene's key gains the input `lightmap-uvs` with `LIGHTMAP_UVS_VERSION`, only where the setting is on, so
   no other key moves.
4. **The loose folder.** `load_scene_as` reads the source's `.meta`, as `load_folder_texture` does, and runs the same
   function on each mesh after the import. `SourceLoader::load_mesh` in `lib.rs` imports sources too, but reads no
   `.meta` and gives a source's first mesh alone: it stays as it is, and its comment says that it lays out no lightmap
   UVs. Look for any other place that draws an imported source (hot reload, previews, `euc_client`), and say in the
   Built text what each does.
5. **The format.** `encode_mesh` writes version 4 when `lightmap_resolution` is not 0, with that number as a `u32`
   after the morph targets; else version 3, byte for byte as now. The reader takes both. It refuses a size over 8192,
   a size of 0 in version 4, and a version 4 without a second UV set. `optimize_mesh` and `simplify_mesh` carry the
   field. `SceneIr`'s wire form does not hold it, since UVs are laid out after it; say so there.
6. **LODs.** `cook_mesh_lods` passes `force_count: false` for a mesh with a `lightmap_resolution`. The rule that stops
   at a level no smaller than the last one stays.
7. **The bake.** `LightmapMesh::from_mesh` loses its second argument and takes the size from the mesh. A rect is then
   never under half the layout's side, which keeps a texel between charts. A source's own UVs give 0, as now, so bakes
   of worlds that have them keep their keys.
8. **The report.** For each cell and room the command says how many objects have a lightmap, how many texels they take
   and the atlas side. If nothing in the world has lightmap UVs, one line names the setting.

**Tests.**

| Test | Shows | By hand, must fail |
|---|---|---|
| `lightmap_uvs.rs`: each kind of value, and the bad ones | Step 2 | |
| A box, a mesh of two materials, one with its own second UV set, a skinned one, one with morphs | Steps 1, 2; D3, D4. Every triangle has the same corners, material and streams | The source's set written over |
| No two triangles of the cooked mesh overlap in UV, read back from its bytes, for a box, a tube and the L-shaped wall of a door | The layout outlives weld and sort | The field or `uv1` not carried |
| `a_mesh_without_the_setting_cooks_as_before`: the scene's key and its bytes against pins taken before the change; the collider's bytes with and without the setting | D5, D6 | Version 4 for every mesh; the collider from the split mesh |
| Version 4 there and back; a damaged one of each kind; the fuzz target's corpus gains one | Step 5 | |
| `a_loose_scene_has_the_uvs_of_its_cook`: the same source read from a folder and from a package: each triangle, found by its corners, has the same `uv1` | Step 4 | The loose folder left out |
| LODs of a bumpy mesh with the setting: each triangle of each LOD lies within one chart | Step 6 | `force_count: true` |
| `light_command.rs`: an OBJ with the setting, through both commands: a receiver for each object, the size in the bake's input, the second run all from the cache | Steps 3, 7 | The size left at 0 |
| `a_listed_room_has_a_lightmap`, the gate | See below | The setting off |

**The gate.** `paper_rig` with two closed rooms and one 800 lm lamp, its two sources with `lightmap_uvs: true`. Draw
each mesh from the world folder's own `.mesh` files and not from the test's cube: that is what the package is about.
Under `r.gi.method` `baked` and `r.shadow.method` `cascaded`:
- Each object of both rooms has a rect, and a view of the floor and one of the far wall read a lightmap in every pixel
  but for 1 % at edges.
- The dark room's far wall stays at 0.01 nits or less. So the walls' lightmaps let no light through.
- With the lamp out (`set_scale` 0), so that only bounced light is left, the mean over the lit room's far wall, floor
  and ceiling is within 10 % of what the probes give.
- The bake does not warn of buried texels.
- With the lamp on, the floor under it is within 5 % of LGT-72's figure: nothing is counted twice.

Then once with `r.shadow.method` `baked`: the dark room again at 0.01 nits or less, and the floor in the table's
shadow darker than the open floor.

These limits are estimates. If one is not reached, send the figures and the picture and do not move it yourself.

**Measure, and send the figures.**
- Pictures of LGT-73's lit room and doorway, 1024 rays: probes, then lightmaps at 4 and at 8 texels a metre, under
  `cascaded`; and one at 4 under `baked`.
- How even the light is. With the lamp out, take 64 patches of the far wall, and a bake of the same room at 16 texels
  a metre with 1024 samples as the truth. Give the mean and the largest difference from it for probes, 4 and 8. I
  expect lightmaps to have at most half the probes' mean difference; if not, tell me before you go on.
- The cost: vertices, cooked bytes and cook time with and without the setting, for the paper cube, a mesh of some
  5,000 triangles and one of some 100,000; the room's bake time and payload bytes with and without.
- `lighting.resolve` and the lightmap pass for the lit room, on lavapipe, with probes alone and with lightmaps.
- `xtask web-3d` if a path of it changes: it settles.

**Settings, goldens, formats.** No project setting. One importer setting, in the asset pipeline spec beside `lods` and
in the guide. `MSH2` version 4, only for meshes with the setting. No golden should move; one that does is sent for a
look and not recorded. `layers.ron` and the supply chain do not change. The package's build id does not name the mesh
format, so it does not change.

**The rest.** The asset pipeline spec: the setting, the format, and **Done** lines as for `lods`. The lighting spec:
**Built**, and the limit "Only meshes with a second UV set in their source get lightmaps" becomes the ones below. The
guide, `lighting-3d.md`: when to ask for a lightmap (walls, floors, ceilings, large still things), how, in which order
to cook and bake, and that small, thin or many-leaved things are better left to the probes. `progress.md`.

**Limits to write down.**
- A mesh that the world scales unevenly has uneven texels: a wall made of a stretched cube is coarser on its large
  side than the density says. Model walls in their own size where it shows.
- The bake makes no rect smaller than half its layout. A dense layout in a coarse bake wastes room.
- Under `r.shadow.method` `baked` a lamp that the lightmap's mask holds throws static shadows as coarse as its texels.
  `cascaded` keeps the shadow map.
- A mesh with lightmap UVs may get fewer LODs than it asks for.
- A curved or many-sided mesh is cut into many charts, and each has more vertices at its edge.
- A cell whose lightmaps do not fit `r.gi.lightmap_max_size` fails its bake, as before.
- After the setting is changed the world is cooked and baked again, in that order.

**Not in it.** UVs by default or by a rule. A switch for one object of the world file. Terrain. Lightmaps on HLOD
proxies. Several atlases for one cell. Smoothing across chart seams.

**If it grows past an M:** do not split off step 4; without it a game that draws from loose files has wrong light. The
report (step 8) may follow under the same number.

**Done when.** The tests and the gate pass, with each control tried by hand; the tests of `euc_asset_pipeline`,
`euc_lighting_bake` (with `tools`), `euc_world_cook`, `euc_world_render` and `euc_client`; a cluster mesh with the
setting drawn once, to see that it has its lightmap or is told as a limit; `doc_freshness`; the `xtask` checks; and
the merge check.

**Review.** The figures, the pictures, and what step 4's look at other importers found.

**Built, and what differs.** As written, in `euc_asset_pipeline/src/lightmap_uvs.rs` and the files named above.

- **Who reads the setting.** The scene cook and a loose content folder (`Content::scene`), by one function; `euc_client`
  draws worlds from a package or through `Content`, so it has the UVs. `SourceLoader::load_mesh`, which the agent
  tools' previews use, reads no `.meta` and lays out none. Cluster meshes have no second UV set in their format, and
  nothing draws them at run time yet.
- **Dark lines where two wall pieces meet,** found in the doorway's picture and older than this package (LGT-21). The
  end of a piece stands against the next one, so its texels are black, and at the piece's edges the depth bias let that
  end through. `lighting.lightmap` now draws the faces turned away first and the faces seen over them: two pipelines,
  the same shader, no measurable cost. `the_ends_of_a_wall_piece_draw_no_line_at_its_edges` reads 0 of 1,257 without
  it and 728 at the least with it. An instance that its
  scale turns inside out has the two the other way round, and the test draws one. The same line stood along the foot of
  the table at 8 and 16 texels a metre, where the underside's texels are black, and is gone. The gate's room has 4,
  where they are filled from lit neighbours, so the gate did not see it.
- **The bake warns of buried texels in the gate's room,** about 580 of them: its slabs stand inside each other at the
  ends. So the gate does not ask for a bake without that warning.
- **"Under the lamp" compares the lamp's own light,** lamp on less lamp out. The gate's probes trace 64 rays, and their
  noise alone is more than 5 % of the total.

The gate, 64 rays a probe: 100 % of the floor's and the far wall's pixels read a lightmap; the dark room at 0.0000 nits
under `cascaded` and `baked`; bounced light 12.60 nits by lightmaps and 12.78 by probes; the lamp's own light under it
3.77 and 3.78; under `baked` 12.35 in the table's shadow and 13.89 beside it.

How even the far wall is with the lamp out: 64 patches against a bake of 16 texels a metre with 1,024 samples a texel.
A wall made of a stretched cube has about half the texels it asks for.

| | Mean difference, % | Largest, % | The wall as a whole |
|---|---|---|---|
| Probes, 1,024 rays (the default) | 3.18 | 9.63 | 0.998 |
| 4 texels a metre, 256 samples (the default) | 3.47 | 10.02 | 1.004 |
| 8 texels a metre, 256 samples | 2.74 | 8.47 | 0.987 |
| Probes, 4,096 rays (`high`) | 1.93 | 4.69 | 0.992 |
| 4 texels a metre, 1,024 samples (`high`) | 2.23 | 6.30 | 1.000 |
| 8 texels a metre, 1,024 samples (`high`) | 1.84 | 6.10 | 0.993 |

So the lightmaps do not halve the probes' difference here, as the plan expected, and the Decision Maker withdrew that as
a condition (`reviews/lgt71-review.md`). These patches are the middle of an evenly lit wall, without its corners, and
most of what is left there is the bake's noise, which falls with the samples for probes and lightmaps alike. Elsewhere
it is not only noise. From the pictures, `cascaded`, the mean difference from the truth in %, for each pixel (8 bits,
after tonemapping, so compare columns; drawn before the dark lines were fixed):

| | Whole view | The right wall with its corners | The table's sides and the floor at its foot |
|---|---|---|---|
| Probes | 3.20 | 2.40 | 6.79 |
| 4 texels a metre | 3.05 | 3.04 | 4.28 |
| 8 texels a metre | 2.48 | 2.41 | 2.09 |
| Probes, `high` | 2.62 | 2.09 | 5.78 |
| 4 texels a metre, `high` | 2.57 | 2.94 | 3.93 |
| 8 texels a metre, `high` | 1.75 | 1.41 | 1.33 |

At the table the light changes within a probe's spacing, and there lightmaps win whatever the rays. In the corners 4
texels a metre are too coarse, and more samples do not help. The truth is itself a lightmap with noise of its own, which
favours the lightmaps a little.

| Release, lavapipe, the lit room at 640 x 480 | Probes | 4 texels a metre |
|---|---|---|
| Bake, s | 15.2 | 17.0 |
| World folder, bytes | 598,010 | 795,426 |
| `lighting.resolve`, ms, `cascaded` and `baked` | 62.1, 61.8 | 64.5, 72.3 |
| `lighting.lightmap`, ms | none | 101 |

| Cook of one mesh, release, without and with the setting | Vertices | Bytes | ms |
|---|---|---|---|
| The paper cube, 12 triangles | 8, 24 | 553, 1,357 | 0.1, 0.1 |
| A tube, 5,000 | 5,000, 5,018 | 160,896, 201,432 | 3.1, 46.6 |
| A bumpy sheet, 5,000 | 2,601, 3,436 | 108,727, 153,825 | 4.6, 11.3 |
| A bumpy sheet, 100,352 | 50,625, 54,705 | 2,150,459, 2,672,519 | 104, 258 |

### LGT-72 A world's lamps light it at run time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-68 | review |

**Goal.** A game lists its static point lamps once, in the world file. The bake gives their bounced light, and
`WorldLamps` gives the light that falls straight from them, with the right baked shadows, for as long as their cell or
room is there. Ruling: `reviews/lgt72-ruling.md`.

**Read first.** The ruling. `euc_world_render/src/{baked_lighting,streamed_captures}.rs`;
`euc_world/src/static_lighting.rs`; `euc_world_cook/src/lights.rs`; `LightingHandle::set_light` and `LightDesc` in
`euc_lighting`; the rig in `euc_world_render/tests/baked_lighting.rs`.

**Change.**

| File | What |
|---|---|
| `euc_world/src/static_lighting.rs` | `room_of`, the cook's rule |
| `euc_world_cook/src/lights.rs` | `light_cell` uses it |
| `euc_lighting/src/feature.rs` | `LightingHandle::light`; `clear_lights`' comment names the world's lamps |
| `euc_world_render/src/lamps.rs`, new | `WorldLamps`, its payload kind and its counters |
| `euc_world_render/src/baked_lighting.rs` | `mixed` for both files; the example in the head |
| `euc_world_render/src/lib.rs` | The exports, and the wiring in the head |
| `euc_world_render/tests/{lamps,baked_lighting}.rs` | The tests |

**API.**

    // euc_world
    /// The smallest room, by volume, that holds `position`; the lower id among equals.
    pub fn room_of(
        position: WorldPos,
        rooms: impl IntoIterator<Item = (InteriorId, DAabb)>,
    ) -> Option<InteriorId>;

    // euc_lighting
    impl LightingHandle {
        /// The light set under `key`.
        pub fn light(&self, key: u64) -> Option<LightDesc>;
    }

    // euc_world_render
    /// A listed lamp: its place in its cell's `static_lighting` payload.
    pub struct LampId { pub cell: CellId, pub index: u32 }
    pub struct WorldLamp {
        pub id: LampId,
        pub light: StaticLight,
        pub room: Option<InteriorId>,
        /// Its cell, or its room, is active.
        pub live: bool,
        pub scale: f32,
    }
    /// The key lighting has a lamp under.
    pub fn world_lamp_key(id: LampId) -> u64;
    impl WorldLamps {
        pub fn new() -> Self;
        pub fn register<B: AsRef<[u8]>>(&self, partition: &mut WorldPartition<B>) -> Result<(), WorldError>;
        /// Once a tick, after the partition's update.
        pub fn sync<B: AsRef<[u8]>>(&self, partition: &WorldPartition<B>, lighting: &LightingHandle);
        /// The run-time light of a baked shadow channel: what `WorldBakedLighting::sync` asks for.
        pub fn light_key(light: &BakedChannelLight) -> LightKey;
        /// The point lamps of the loaded cells, by id.
        pub fn lamps(&self) -> Vec<WorldLamp>;
        /// The nearest of them within `max_m`.
        pub fn nearest(&self, position: WorldPos, max_m: f32) -> Option<LampId>;
        /// 1 is as listed, 0 is out. Kept while the cell is away. False for a value that is not finite or below 0.
        pub fn set_scale(&self, id: LampId, scale: f32) -> bool;
        pub fn scale(&self, id: LampId) -> f32;
        pub fn counters(&self) -> WorldLampCounters;
    }
    // WorldLampCounters: staged cells, lamps known, lamps set now, and area lamps left to the bake.

**Steps.**

1. **The rule.** `room_of` moves from `light_cell`, which then takes that room's host. The cook's bytes do not change.
   A commit of its own.
2. **The kind.** `static_lighting`, not for servers. It stages the decoded payload on load, drops it on unload, and
   keeps wanted or not, as `BakedLightingKind` does. A data layer's payload is passed over. A payload that does not
   decode fails the cell, as the other kinds do. Captures are ignored. A lamp's `index` counts all lights of the
   payload, area ones too, as `BakedChannelLight::index` does.
3. **Rooms.** When a staged cell is first seen, `sync` finds each lamp's room with `room_of` over the interiors that
   the cell hosts. That gives the cook's answer: a lamp in any room is in that room's host.
4. **Lights.** A lamp is on when its cell is active, its room if any is `CellState::Active`, and its scale is above 0.
   Then it is set under its key as `LightDesc::point` with its colour as it is in the payload, shadows on, and a range
   of `sqrt(cd / 0.5)`, from 1 to 64 m. The range is worked out from the listed lumens. The scale multiplies
   `intensity` alone. A lamp that is off is removed, not set to 0. Only changes are sent, but a lamp that is on and
   that `LightingHandle::light` does not know is set again.
5. **Shadow channels.** `light_key` gives `LightKey::User(world_lamp_key(..))` from the cell and the index alone,
   whether the lamp is on or not. A game with lamps of its own in the bake may still answer for them. Lighting finds
   the light each frame.
6. **The texts,** below.

**Tests.**

| Test | Shows | By hand, must fail |
|---|---|---|
| `room_of` in `euc_world`: a room in a room, two of one size, a point on a wall, none | Step 1 | The larger room |
| `lights_find_their_cells` and the other tests of `lights.rs`, not changed | The cook's bytes stay | |
| `lamps_come_and_go_with_their_cell`: no device, scripted reads; the lights in lighting after load, activate, leave, come back | Steps 2, 4 | Set on load |
| `a_rooms_lamp_waits_for_the_room`: the host is active and the room is not, then both, then the room goes | D3 | The room not asked for |
| `an_area_lamp_is_left_to_the_bake`: a disc between two points; it is not set, it is counted, and the second point has index 2 | D2; the index | Points counted alone |
| `a_lamp_keeps_its_scale`: 0.5, 0, away and back at 0, then 1; the range is the same in all; `nan` and -1 refused | D7 | The scale dropped on unload; the range from the scaled light |
| `lamps_come_back_after_clear_lights` | D10 | No look at lighting |
| `the_range_is_where_half_a_lux_is_left`: 800 lm 11.28 m within 0.01, 1 lm at 1 m, 1,000,000 lm at 64 m | D5 | Lumens for candela |
| `lamp_keys_are_the_streamers_and_differ`, like the receivers' | D9 | |
| `a_world_lamp_draws_what_a_hand_set_one_draws`: the lit cell of the rig, `baked` for light and shadow, once with `WorldLamps`, once with the same `LightDesc` under key 7 and the old closure; the same bytes, for the lamp in either order with the cell's bake | Steps 4, 5 | `light_key` with the index moved by one |
| `a_room_is_lit_by_its_listed_lamp`, the gate | See below | The lamp not synced; an area lamp set too |

**The gate.** LGT-68's room (`measure_a_room_lit_from_a_world_file`), cooked and baked by the two commands with one
point lamp, and drawn with `WorldLamps` and no `set_light` at all. The room's setup moves to a helper that both tests
use.
- The floor right under the lamp, with the bake's probes taken out: `candela / distance² × albedo / π` within 5 %, the
  window of the range counted in.
- The table's side in the shade, with the bake: above 0.
- With the scale at 0 the floor is darker and not black: the bounced light stays.

If 5 % is not reached, send the figure and do not move the line yourself.

**Measure, and send the figures.** An ignored test, `measure_lamps_through_a_wall`: two closed rooms side by side, a
lamp of 800 lm in one, nothing in the other, no lightmaps, both rooms active. The mean of the dark room's far wall, in
nits, with `r.shadow.max_local_lights` at 0 and at 4, beside the lit room's mean. Also the time of `sync` with 1,000
lamps that do not change; the aim is below 0.1 ms on the test machine.

**Settings, goldens, formats.** None.

**The rest.**
- The guide, "Bake a world's lamps": register `WorldLamps`, call `sync`, give the bake's `sync`
  `Some(WorldLamps::light_key(light))`; do not set a listed lamp yourself. "Your own light keys leave the top bit
  clear." A short example of a flicker with `nearest` and `set_scale`. A lamp that is put out leaves its bounced
  light. What it says of `Rect` and `Disc` stays.
- `world_command.rs`'s head: "so the game sets the light itself too" becomes "`WorldLamps` sets that at run time".
- The lighting spec: a **Built** paragraph, and in the list of limits "until LGT-72" goes out and the limits below
  come in. The world partition spec's list of payload kinds, and `progress.md`.

**Limits to write down.**
- A lamp without a shadow map shines through walls: LGT-73.
- A lamp comes and goes in one step with its cell. If that is seen, load the cells farther out.
- A lamp reaches 64 m at most, and 0.5 lux is its end; the bake has no end.
- A lamp put out leaves its bounced light. A listed lamp shines at noon too.
- `LampId` holds until the world is cooked again with other lamps, so do not save it.
- A rectangle or a disc has no direct light where GI comes from `sdf`: LGT-74.

**Not in it.** Area lamps at run time. Spot lamps. A bake per lamp. Lamps that follow a clock. A shadow for lamps
without a map.

**If it grows past an M:** the scale and `nearest` go into a package of their own; the rest lands.

**Done when.** The tests and the gate pass, with each control tried by hand; the tests of `euc_world`,
`euc_world_cook`, `euc_lighting` and `euc_world_render`; `doc_freshness`; `xtask check-deps`, `check-server`,
`check-settings`, `check-plan`; and the merge check.

**Review.** The two figures of the measurement, and one picture of the gate's room.

**Built** (2026-12-31). As planned, with these additions. The partition takes a cell from loaded to active in one
tick, so `a_loaded_cells_lamps_wait_until_it_is_active` calls the payload kind by hand for "set on load". A cell on
its way out keeps its lamps until it is told, as it keeps its meshes. The lamp in
`a_world_lamp_draws_what_a_hand_set_one_draws` stands in the lit cell beside the room of WPART-46, whose post throws
the shadow that the baked channel holds. An object of a world file casts a shadow only with `flags: 1`: the room of
LGT-68's measurement had none, so its lamp shone through the table and the walls. It has them now, and the guide says
so.

**Figures** (lavapipe).

| | |
|---|---|
| Floor under the lamp, no bake, nits: drawn, by the lumens | 3.78, 3.67 (3.1 % over; the material's highlight is in it) |
| The same with the bake, the lamp on and out, 4,096 rays | 19.5, 15.8 |
| The table's side in the shade | 10.2 red, 5.9 green and blue |
| Two rooms, a lamp in one, `r.shadow.max_local_lights` 0: the dark room's far wall, the lit room's | 0.517, 18.5 red and 13.6 green |
| The same with 4 | 0.000, 18.5 and 13.6 |
| `sync` with 999 lamps that do not change | 0.03 ms (`--release`) |

`r.shadow.method` `baked` and `cascaded` give the same through the wall, so LGT-73 is needed. With 4,096 rays a probe
in place of 1,024 the blotches of LGT-68's picture are gone: they were the noise of the rays.

**By hand, all fail as told:** set on load; the room not asked for; points counted alone; the scale dropped on unload;
the range from the scaled light; no look at lighting; lumens for candela; the larger room; the key's second bit left;
the lamp not synced; `light_key` with the index moved by one. An area lamp set as well was not tried in the gate,
which lists none; `an_area_lamp_is_left_to_the_bake` holds it.

### LGT-73 A lamp without a shadow map stops at walls

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-72 | review |

**Goal.** A static lamp of the world file does not shine through walls when it has no shadow map, on any tier and
under any shadow method. Ruling: `reviews/lgt73-ruling.md`.

**Read first.** The ruling. LGT-23, LGT-37, LGT-67 and LGT-69 in this file.
`euc_lighting/src/{lightmap_pass,probe_pages,lights}.rs`; `probe_shadow`, `paged_visibility`, `lightmap_mask` and the
local lights' loop in `shaders.rs`; `gather` in `euc_lighting_bake/src/cell.rs`; `paper_rig` in
`euc_world_render/tests/baked_lighting.rs`.

**Change.**

| File | What |
|---|---|
| `euc_lighting/src/components.rs` | `LightPlace`; `LightDesc::place`, `with_place` |
| `euc_lighting/src/lights.rs` | A point light's place in `dir_kind.x` |
| `euc_lighting/src/lightmap_pass.rs` | `probe_lights` names lamps with `CHANNEL_UNMAPPED` |
| `euc_lighting/src/probe_pages.rs` | A page's place in its header; the CPU twin |
| `euc_lighting/src/feature.rs` | Which lamps may be named; when the probes' shadows are read |
| `euc_lighting/src/shaders.rs` | The rule, in the resolve and in the lighting volume |
| `euc_renderer/src/{forward_light,shaders}.rs` | The header's layout; the twins' text |
| `euc_lighting_bake/src/cell.rs` | The order of the lamps |
| `euc_world_render/src/lamps.rs` | Each lamp's place |

**API.**

    // euc_lighting
    /// Where a light hangs. One whose place is known and that has no shadow map in a view lights only
    /// its own place, but for what the baked probes know of it.
    #[derive(Default)]
    pub enum LightPlace {
        #[default]
        Unknown,
        Outside,
        /// The key of `LightingHandle::set_probe_room`.
        Room(u64),
    }
    impl LightDesc {
        pub fn with_place(self, place: LightPlace) -> Self;
    }
    // euc_renderer::forward_light
    /// A place as a number below 2^24: 0 not known, 1 outside, else a room's.
    pub fn place_number(room: Option<u64>) -> u32;

**Steps.**

1. **Channels.** `probe_lights` gets the slots of this frame's shadowed lamps (`shadow_candidates`). A point channel's
   code is the slot plus one where `masked` holds the light, as today; the same with `CHANNEL_UNMAPPED` (the top bit)
   where it does not and the lamp casts shadows; else 0. The sun's channel does not change, and its code, all bits
   set, is looked for before the bit. Pages and the flat volume alike. `FLAG_PROBE_SHADOW` is set when any code is
   there and no longer asks for `r.shadow.method` `baked`. The forward sun still asks for the sun's code alone.
2. **Places.** `GpuLight::pack` writes the place's number to a point light's `dir_kind.x`, or 0 if it casts no shadow.
   First look for every reader of a point light's direction, in the shaders and on the CPU; if there is one, say so
   and take another free number. `page_header` writes the page's place to bits 8 to 31 of the flags word, 1 for a
   cell's page. The number of a room is a mix of its key, folded to 2 and up. `WorldLamps` gives `Room` with the
   interior's id, or `Outside`.
3. **The shader.** One function decides for a local light, and the resolve and the lighting volume both call it in
   place of `lightmap_mask`:
   - a channel with the light's plain code: its mask;
   - else, if the light has a map in this view: 1;
   - else a channel with its code and the bit: its mask;
   - else, for a light with a place and where probes are paged: 1 if the pixel's page has that place and 0 if not,
     blended by `own.w` with the other side's page; 1 where there is no page.
   Before the channels are read, a code with the bit is set to 0 if the light has a map or the point is beyond its
   range. So the read costs only where it is needed. It stays one call in one loop, written into an array (LGT-65,
   LGT-69).
4. **A page without the channel.** In `pages_visibility` the value for a page without a channel for the code is
   `channel_missing(page, code)`: the place's answer for a code with the bit, else 1. The forward shaders ask only for
   the sun, so theirs gives 1, and the text of the two stays one.
5. **Lightmapped pixels.** They read the probes' channels when they have no lightmap, or when `FLAG_LIGHTMAP_SHADOW`
   is off.
6. **The bake.** `gather` sorts the points by: the owner's own lamps first (`room_of` gives the owning room, or no
   room for a cell's own); then candela over the squared distance to the owner's box, at least 1 m; then position and
   source as today. A capture's scene keeps today's order. No step version changes: a scene whose order changes has
   another key by itself.

**Tests.**

| Test | Shows | By hand, must fail |
|---|---|---|
| `lightmap_pass.rs`: codes for a masked lamp, an unmasked one, one without shadows, the sun | Step 1 | The bit on a masked lamp; the sun taken for a lamp with the bit |
| `lights.rs`, `probe_pages.rs`: place numbers of 10,000 rooms from 2 up and below 2^24; the header keeps the seam's bit | Step 2 | A shift by one |
| The CPU twin against the shader on the paged layout: a listed lamp, an unlisted one, in its room, next door, outside, at a door half open | Steps 3, 4 | 1 for a missing channel |
| `the_shaders_choose_a_room_alike` | The twins' text | |
| `a_rooms_own_lamps_come_first` in `cell_bake.rs`: five bright lamps next door and a dim one in the room; a street lamp far off and a dimmer one near by, for a cell | Step 6 | Today's order |
| A cell without rooms and with its lamps inside: the same scene bytes as before | Step 6 | |
| `a_lamp_with_a_map_is_as_before`: LGT-72's lit cell with 4 maps, `cascaded` and `baked`, byte for byte against the lamp with its place not known | Steps 1, 3 | The bit read although there is a map |
| `a_lamp_without_a_map_stops_at_the_wall`, the gate | See below | Each of steps 1, 3 and 4 left out |

**The gate.** `paper_rig` with two rooms, `r.shadow.max_local_lights` 0, under `baked` and `cascaded`:
- The dark room's far wall is at most 0.01 nits (0.517 today).
- The lit room's far wall is within 3 % of what it has with 4 maps.
- The floor in the table's shadow is darker than the open floor beside it.

Then a row of six rooms, five with a lamp and the last one dark, with lumens that grow with the distance from the dark
room: the dark room is at most 0.01 nits too, with a new bake and with one in the old order. If a line is not reached,
send the figures and do not move it yourself.

**Measure, and send the figures.**
- `measure_probe_pages`, with no lamp and with lamps that all have maps: at most 3 % over LGT-72 on lavapipe and 5 %
  on SwiftShader. Then 8 lamps without a map in one room.
- `xtask web-3d` before the pull request: it settles, and the picture is as on main.
- Pictures: the gate's room with 0 and 4 maps; and an open door between a lit and a dark room with 0 and 4 maps, seen
  from the dark side.

**Settings, goldens, formats.** No setting. The probe files do not change. The four pins of the forward materials move
with the twins' text. A golden that moves is sent for a look and not recorded.

**The rest.** `FORWARD_PROBES`' and `GpuLight`'s layouts in their comments. The lighting spec: **Built**, and the
limit of LGT-72 becomes the ones below. The guide: "The others shine through walls (until LGT-73)" becomes "The others
are stopped by the baked probes, with a soft shadow, and by the walls of their room". Say there too that a world must
be baked for it, and that a lamp the game sets itself can be given a place. `progress.md`.

**Limits to write down.**
- Without a map a lamp's shadow is as coarse as the probes, and moving things cast none.
- A listed lamp beyond the page's three or four channels lights only its own room, not through a window.
- Glass, particles and other translucent things take every lamp unshadowed.
- Without baked probes nothing stops a lamp that has no map.
- A light that the game sets shines as before, unless it is given a place.

**Not in it.** More maps. A fade between map and probe. Spot lights and area lights. Local shadows on translucent
surfaces.

**If it grows past an M:** steps 1 to 5 land first, with the row of rooms only in the old order; step 6 follows under
the same number.

**Done when.** The tests and the gate pass, with each control tried by hand; the tests of `euc_lighting`,
`euc_lighting_bake` (with `tools`), `euc_renderer`, `euc_materials`, `euc_env_render`, `euc_vfx` and
`euc_world_render`; the Windows shader check of LGT-65 if it can run; `doc_freshness`; the `xtask` checks; and the
merge check.

**Review.** The figures, the four pictures, and what the doorway looks like.

**Built** (2026-12-31). As planned, with these additions.

- No reader of a point light's direction was found, in the shaders or on the CPU.
- The places of a pixel (its page's and that of the page behind an opening) are read once and not once a lamp
  (`places_at`).
- The frame lists every candidate for a shadow map and gives maps to the first `r.shadow.max_local_lights`, so that it
  knows whether a lamp of the view goes without. Only then are the probes' channels read under `cascaded`.
- A lamp in a room that has no page (baked without probes, or none read yet) counts as outside, since the room reads the
  outdoor page; in a room that some leaf cell's full list left out, its place counts as not known. The review found
  that such a room went dark.
- `a_lamp_with_a_map_is_as_before` has a second, tiny lamp without a map, or the bit would never be looked at. The gate
  takes the lamp's own light on the floor, with less without, since the white walls send far more back. The old order of
  a bake is had with lumens that grow faster than the square of the distance, so that both orders put the far lamps
  first.
- Fog and translucent things do not ask for this rule: LGT-75.

**Figures** (lavapipe, except where it says so).

| | |
|---|---|
| Two rooms, a lamp in one, no maps, `baked` and `cascaded`: the dark room's far wall, nits (0.517 before) | 0.0000, 0.0000 |
| The lit room's far wall, no maps against 4 | 18.756 to 18.784, 18.759 to 18.785 |
| The lamp's own light on the floor, in the table's shadow and beside it | 0.99, 1.74 |
| Six rooms, five lamps, the near ones in the dark room's channels: the dark room, the one beside it | 0.0000, 18.4 |
| The same with the far ones, where the lamp beside it has 50 lm and not 800 | 0.0000, 1.09 |
| A room without probes, a lamp the bake does not know: its far wall with no maps, with 4, the next room | 4.62, 4.62, 0.0000 |

`lighting.resolve` against LGT-72, in turn, ms: lavapipe with a 256² view, SwiftShader with a 128² one.

| | lavapipe before | after | SwiftShader before | after |
|---|---|---|---|---|
| Paged, no lamps | 5.94 to 6.08 | 5.99 to 6.08 | 128.9 | 129.3 |
| 4 lamps, all with maps | 22.1 to 22.5 | 22.4 to 22.7 | 173.5 | 174.0 |
| 8 lamps, none with a map | 8.2 to 8.5 | 13.6 | 177.6 | 190.6 |
| The same, behind the doors of 16 rooms | 11.6 to 11.8 | 15.0 to 15.3 | 187.3 | 201.2 |

Eight lamps without maps cost 62 % more than before on lavapipe, when their light was wrong; such a lamp costs about a
quarter of one with a map. One run of an earlier form gave 24.4 against 22.2 ms for the 4 lamps, the others 22.5 to
22.9 against 22.1 to 22.5: taken for noise. `xtask web-3d` settled in 264 s with its colours right; its picture is blank
in this container, so nobody has seen the page yet.

**By hand, all fail as told:** the sun taken for a lamp with the bit; the place shifted by one; 1 for a missing
channel; a lamp that is not listed not blended at an opening; the bit read although there is a map, in the twin's test
and in the picture; the bake's order of before; the brightest first; no channel for a lamp without a map; no place in
the shader; a room without a page keeping its place, and one left out of a list. Review: `reviews/lgt73-review.md`.

### LGT-74 Area lamps where light comes from ray tracing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-72 | todo |

**Scope.** Outline, filed by `reviews/lgt72-ruling.md`; do not start before streamed worlds register GI instances. A
listed rectangle or disc is baked whole and not set at run time. Under `r.gi.method` `sdf` the screen probes take the
place of the baked ones near the camera, and there its light is missing. To settle when expanding: whether the bake
leaves the lamp's direct light out, as it does a point's, by letting a path's first ray and a texel's lamp sample pass
over it; what a low tier then pays for many panels, and which of them cast shadows; whether captures still show the
lamp; and that worlds baked before must be baked again.

### LGT-75 Fog and glass stop a lamp at walls

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | LGT-73 | todo |

**Scope.** Outline, filed by `reviews/lgt73-review.md`. The volumetric fog (`fog_gpu.rs`, `cs_fog_light`) and the
forward shading of glass and particles take every local light unshadowed, so a lamp lights the fog of the closed room
next door, with a shadow map or without. Both read the probe pages already for their ambient light, and the packed
light has its place. To settle when expanding: whether they ask for the place alone or for the channels too; what a
lamp with a map does there, since its map is not bound; a fog cell that reaches through a wall; the cost for each
froxel; and which goldens move.

### LGT-76 What the lightmap pass costs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | LGT-71 | todo |

**Scope.** Outline, filed by `reviews/lgt71-review.md`. `lighting.lightmap` takes 101 ms on lavapipe at 640 x 480 in a
room where every pixel has a lightmap, and the resolve 62. It draws every receiver in view again, at every LOD it may
have and with both faces, and drops what the G-buffer does not hold. To settle when expanding: first a figure on a real
GPU, and where the time goes (the vertices, the dropped pixels, the texture reads, the four-word target); whether the
draw can take only the LOD that the cull chose; whether the mask's words are needed when no lamp is `baked`. If a real
GPU shows a small share of the frame, close it with that figure.
