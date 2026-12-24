# ENV-07 Ocean: expansion ruling (2026-12-23)

Decision Maker (delegated by the project owner). ENV-07 is an outline (P5, L, todo; ENV-02 is done).
Checked by reading `main` at `8e78c6522`; nothing was built or run. Highest environment id in use:
ENV-31 (PR 1138). This ruling and `env09-ruling.md` file ENV-32 to ENV-35.

**Ready: yes**, on `main`, in a four-core container with lavapipe, after the split below.

## Findings that shape the ruling

- `WaterQuery::sample` is a pure function of the bodies, the ocean settings and the tick. The ocean is
  a Gerstner sum, inverted by two Newton steps to a height over `(x, z)`; while a change of sea
  blends in, two heights are mixed. Nothing draws it. The sea answers only where a
  `WaterShape::Ocean` body exists, and that body is everywhere.
- The outline bundles three risks: a renderer, a GPU FFT, and a change to what gameplay reads. The
  module puts the third under "Human review required" (`WaterQuery` semantics, ocean determinism).
- No FFT crate is in `Cargo.toml`, `Cargo.lock` or `deny.toml`. The spec's `rustfft` row is not a
  decision in `AGENTS.md`, and that crate picks SIMD kernels at run time, so two machines need not
  get the same bits.
- The spec contradicts itself on order: "Everything needed" puts water after fog apply; "Threading"
  puts water before the sky and fog composite.
- The translucency queue holds a read-only depth, cannot sample it, and gives its surfaces no
  height fog or aerial perspective ("Still to do" says so). A sea out to the horizon needs both, and
  its waves must hide each other.
- `fwd_direct(p, n, v, pixel, base, roughness, metallic)` with `base = vec3(0.0204)` and
  `metallic = 1` is water's specular (F0 of n = 1.333) with no diffuse. No shared shader changes.
- `EnvironmentFeature` builds after lighting in `InsertionPoint::Lighting`, so a pass it adds
  before its sky pass gets the sky's fog, volumetric fog and clouds for free.

## Decisions

D1. **Split.** ENV-07 draws the sea `WaterQuery` already answers: grid, waves, shading, no FFT.
ENV-32 adds the GPU detail cascades. ENV-33 adds the CPU cascade. Each is one session and one
commit. ENV-08 keeps its dependency on ENV-07 only.
D2. **`WaterQuery` does not change in ENV-07.** No bit of any answer, no bench row. ENV-07 only adds a
read-only accessor for the renderer.
D3. **The drawn surface is the queried surface.** The shader evaluates the same function: height
over world `(x, z)`, the same two Newton steps, the kernel's own polynomial sine and cosine, and
the same blend of two seas. Vertices move only vertically. Waves arrive in a uniform buffer (32
waves, two sets). Each wave's phase at a camera-near anchor, snapped to whole metres, is formed and
reduced in `f64` on the CPU, so precision does not fall with distance from the origin.
D4. **Render path: not the translucency queue.** Two passes at `InsertionPoint::Lighting`, after
lighting's resolve and before `env.sky_fog` or the atmosphere's passes:
`env.ocean_copy` copies `scene.hdr` and `gbuffer.depth` to transients `env.ocean_scene` and
`env.ocean_depth` (`R32Float`); `env.ocean` (raster) reads both, composites refraction in the
shader, and writes `scene.hdr` opaque with `gbuffer.depth`, `gbuffer.normal` and `gbuffer.motion`.
Everything later (sky and fog, clouds, translucents, particles, TAA) sees the sea as a surface.
"Threading" is the order that holds; correct the "Everything needed" line. Accepted limits:
translucents under the surface are hidden; `gbuffer.ids` and `gbuffer.albedo` keep the sea bed's;
motion is the camera's, not the waves'.
D5. **Views.** Every perspective view but shadows. An orthographic view draws no sea (recorded).
D6. **Geometry.** A projected grid of 192 rows by 128 columns on the sea's plane, a constant, with
Johanson's lifted projector when the eye is near or under the crests, out to 50 km. A wave
fades out of the geometry as its wavelength falls from 4 to 2 grid cells, and out of the pixel
normal from 4 to 2 pixel footprints; the slope variance that leaves the normal goes into roughness.
"Adaptive tessellation" in the spec is met by the projection; no tessellation stage.
D7. **Shading.** Direct light from `fwd_direct` as above. Reflection: the environment's own
prefiltered `sky_cubemap()` when there is one, else its analytic sky function, weighted by
`fwd_env_brdf`. Do not read lighting's sky functions: PR 1138 changes them. Transmission: one
refracted lookup in the scene copy (rejected to the straight one when it lands in front of the
water), Beer-Lambert along the refracted path, plus single scattering. No screen-space reflection,
no caustics or underwater view (ENV-10), no shoreline waves (ENV-11), no foam (ENV-32). From below,
the surface draws two-sided with no underwater fog.
D8. **Home.** Inside `EnvironmentFeature`, in new files, with short hooks in `feature.rs`: it owns the
order against the sky passes. A second feature would need a new ordering contract. New peer edge
`("euc_env_render", "euc_env_water")` in `engine/layers.ron`, a protected file: a Person check.
`euc_env_water` never depends on a renderer (ENV-D5 stands). A crate that must not link
`euc_env_render` (`xtask` `LEAN`) is unaffected; the implementer runs `check-deps` and
`check-server` first.
D9. **No FFT crate, on either side.** Both transforms are in house (ENV-32, ENV-33). Correct the
spec's `rustfft` rows (Open source, Testing, Evolution v2) in ENV-33.
D10. **How the CPU cascade adds to the queried surface** (binding on ENV-33):
1. Opt-in: a new field on `OceanSettings`, `None` by default. `None` gives today's bits at every
   point and tick, and the existing `WaterQuery` bit and bench tests pass unedited.
2. A height field only: 64² by default (`r.env.water.cpu_fft_res`) on a 250 m periodic tile, no
   horizontal displacement, added after the Gerstner Newton steps. So no
   extra inversion, and the answer stays one height per `(x, z)`.
3. Height by bicubic Catmull-Rom of 16 texels; slope by that interpolant's own derivative.
   Wavelengths under 4 texels (15.6 m at 64²) are zero. The drawn Gerstner waves above the split frequency
   give way to it, and the total height variance stays within 5% of the all-Gerstner sea's.
4. The transform is a small radix-2/4 complex FFT using IEEE add, subtract and multiply and the
   kernel's own sine: no FMA, no `std` trigonometry, no runtime SIMD choice.
5. Per-tick tables sit in a small ring filled by `prepare(tick)`. A tick not held is computed on the
   spot to the same bits, so a cache is never visible in an answer, and rollback works.
6. ENV-07's renderer uploads that same table and reads it with the same bicubic, so the GPU and
   the CPU agree by construction, not by two transforms that happen to match.
7. Cost: 4 swell waves plus the cascade is no slower than the 12-wave sea in the same bench run, for
   one sample and for the 64-point batch; a table build within the spec's 0.05 ms target and 0.1 ms
   limit on the reference machine (VER-20). One 64² complex transform is about 0.2 M flops.
D11. **GPU detail never reaches gameplay.** ENV-32's cascades add at most 0.15 m, drawn only
(invariant in the spec). ENV-07's own bound does not use that allowance.
D12. **What needs a real GPU.** The look goes to VER-23, the millisecond rows (water shading, FFT) to
VER-20. Neither blocks `review`.

## Replacement text: ENV-07 Ocean: the queried sea, drawn

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ENV-02 | todo |

**Goal.** A client draws the sea its `WaterWorld` answers: the same height at the same tick, on a
projected grid to the horizon, lit by the scene's lights and sky, with fog over it.

**Read first.** `reviews/p5/env07-ruling.md`; module spec "Water", "Threading", Invariants, Budgets,
Human review required; `euc_env_water/src/{waves,kernel,world}.rs`;
`euc_env_render/src/{feature,clouds_gpu,atmosphere_gpu}.rs`; `ForwardLightReads` in `euc_renderer`.

**Change.** `euc_env_water`: `world.rs`, `waves.rs`, `lib.rs` (the accessor). `euc_env_render`:
`ocean.rs` (new: look, uniform data, CPU twin), `ocean_gpu.rs` (new: WGSL, pipelines, targets),
`feature.rs` (hooks), `lib.rs`, `Cargo.toml`, `tests/ocean.rs` (new), `tests/goldens/` (new files
only). `engine/layers.ron` (one edge). `engine/ci/web-storage-targets.ron` through
`xtask web-storage --update` if it asks. No change in `euc_renderer`, `euc_lighting`,
`euc_materials` or `euc_post`.

**API** (binding names).
```rust
// euc_env_water
/// The sea at one tick, for a renderer: what `sample` evaluates, before it is evaluated.
pub struct OceanSurface { pub now: OceanWaveState, pub from: Option<(OceanWaveState, f64)> } // share of `from`
pub struct OceanWaveState { pub sea_level_m: f64, pub waves: Vec<GerstnerWave>, pub time_s: f64 }
impl WaterWorld { pub fn ocean_surface(&self, tick: u64, alpha: f64) -> Option<OceanSurface> }
// `waves` is the list the set was built from. None without an Ocean body.
// alpha 0 is `tick`; up to 1 is the way to the next tick, clamped.
// euc_env_render
pub struct OceanLook { pub absorption_per_m: [f32; 3], pub scattering_per_m: [f32; 3], pub roughness: f32 }
impl EnvironmentHandle { pub fn set_ocean(&self, surface: Option<OceanSurface>);
    pub fn set_ocean_look(&self, look: OceanLook); }
```
`OceanLook::default()` is clear sea water: absorption 0.34, 0.0565, 0.0092 per metre (pure water
near 650, 550 and 450 nm), scattering 0.002, 0.003, 0.004, roughness 0.05. Non-finite or negative
values are clamped to 0; roughness to 0.02..=1. A sea with non-finite numbers is not drawn.

**Steps.**
1. The accessor, with tests, and the layer edge.
2. `ocean.rs`: phases anchored in `f64`, the uniform block, and a CPU twin of the shader.
3. The WGSL surface function, proved by a compute test before anything is drawn.
4. The copy pass, the grid, depth, normal and motion.
5. Shading, then the goldens. Free per-view state in `forget_view` and all of it in `destroy`.

**Tests.** `euc_env_water`: `the_ocean_surface_is_what_a_sample_reads` (evaluating the returned waves
gives `sample`'s height to the bit at `alpha` 0, during a blend too); `no_ocean_body_no_surface`;
every existing test unedited.
`euc_env_render/tests/ocean.rs`:
- `the_shader_sea_is_the_queried_sea`: a fully developed 10 m/s sea, 10,000 seeded points within
  1 km of the anchor, waves not faded: `|GPU - WaterQuery| <= 1e-3 m x
  (1 + sum of amplitudes)`. Basis: its shortest wave is about 12 m, so phases stay under 1,000 rad, where `f32` rounds to 6e-5 rad; a few roundings and
  the Newton steps' gain of at most `1 / (1 - 0.9)` stay under 1e-3 rad.
- `the_drawn_sea_is_the_queried_sea`: read back depth from an eye 20 m up, pixels within 60 m:
  height error 0.15 m at p99 and 0.25 m at most (the spec's row). Basis: rows are about 1 m apart
  there, so the chord error of a wave is under `A k^2 / 8`.
- `a_blending_sea_agrees_too`: the first test, half way through a change.
- `the_sea_at_90_km_is_the_sea_at_the_origin`: the same view, waves given phases that match: FLIP mean at
  most 0.01, heights within 1e-3 m.
- `no_ocean_draws_the_same_bits`: image bit for bit, and no `env.ocean*` pass, with none set.
- `flat_water_follows_beer_lambert`: a calm sea over an emissive bed at 1, 5 and 20 m seen straight
  down: transmitted light within 2% of `(1 - F) x exp(-(a + s) x path)`.
- `grazing_water_reflects_and_steep_water_does_not`: Fresnel at 0 and 85 degrees within 0.02 of the exact
  dielectric value for the flat sea under a uniform sky (allowing `fwd_env_brdf`'s fit: assert
  against that function's CPU twin, and record its gap from the exact value in `Built`).
- `the_sea_hides_and_is_hidden`: a box above the surface shows; one below shows only through it; depth
  and motion hold the sea's; a crest hides the trough behind it.
- `fog_covers_the_sea`: with height fog, a sea pixel at 2 km differs from the no-fog one by the CPU
  fog twin's amount within 2%.
- `an_eye_under_water_draws_without_a_hole_or_a_nan`; `an_orthographic_view_draws_no_sea`;
  `forgotten_views_free_the_sea` (counts return to the start).

**Goldens.** Three new files only, in `euc_env_render/tests/goldens/`: `ocean_noon.png`,
`ocean_sunset.png`, `ocean_shore.png` (a sloping bed), written with `EUC_ENV_BLESS=1` and compared at
FLIP mean 0.01 on the software driver, like the sky's. Each has a check that holds on any GPU: noon,
the sun's glitter is the brightest part of the sea; sunset, the sea under the sun is redder than the
sea away from it; shore, blue over red rises with depth. **No existing golden may be re-blessed.** If
one moves, the no-ocean path is wrong: fix the code.

**Settings.** None. `r.env.ocean_cascades` is ENV-32's and `r.env.water.cpu_fft_res` is ENV-33's;
both stay without `live: true`.

**Docs.** Spec: Implementation status, "Still to do", the "Everything needed" order line;
`progress.md` row 21; `docs/guide/water.md` (how to draw the sea; its FFT note now names ENV-33);
ENV-30's route that names "ENV-07's cascade" now names ENV-33.

**Done when.** `cargo test -p euc_env_water -p euc_env_render`; `cargo run -p xtask -- ci`.

**Review.** `git diff` on `kernel.rs` and `sample*` is empty. The shader's sine is the kernel's
polynomial. No storage buffer in the new stages. No golden changed but the three added.
Still open:
- Person check: approve `ocean_noon.png`, `ocean_sunset.png` and `ocean_shore.png`.
- Person check: the new edge in `engine/layers.ron` (and the web storage targets, if touched).
- Person check: the sea on a real GPU (carried to VER-23). Water shading time is VER-20's.

## New outlines (filed in `docs/game-engine/build/rendering/environment.md`)

### ENV-32 Ocean detail cascades and foam

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ENV-07 | todo |

**Scope.** In-house Stockham compute FFT, 256², tiles of 250 m, 37 m and 5 m, for waves shorter than the
Gerstner and ENV-33 sea carries, so none is drawn twice. Clamped to 0.15 m in total. Drawn only: a test
holds `WaterQuery`'s bits with it on and off. Foam where the Jacobian folds. Within 8 storage buffers
a stage. Makes `r.env.ocean_cascades` live and
draws the `ocean_cascades` debug view. Gates: the GPU transform against a direct DFT on the CPU,
relative error at most 1e-5 RMS; Parseval; height never past the clamp. Re-blesses only ENV-07's
three goldens, each a Person check. Timing: VER-20.
**Spec.** What to build 6; Budgets "Ocean FFT". Decisions: `reviews/p5/env07-ruling.md` D9, D11.

### ENV-33 The wind sea's CPU cascade

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-07 | todo |

**Scope.** `reviews/p5/env07-ruling.md` D10 in full: the opt-in 64² cascade on the queried surface,
identical bits on every target, the per-tick ring, and the renderer reading the same table. Makes
`r.env.water.cpu_fft_res` live (16, 32, 64, 128 or 256; other values are refused). Corrects the
spec's `rustfft` rows. Gates: forced bit hashes of the table and samples, the same on x86-64 and
wasm32; a cold tick equals a prepared one bit for bit; the drawn-sea test of ENV-07 with the cascade
on; D10's cost rule. Person check: the change to what `WaterQuery` answers when it is on, and
ocean determinism (module "Human review required"), before a game turns it on.
**Spec.** "Water"; Budgets "Server water update"; Evolution path v2.

## Edits to other packages

- **ENV-10**: drop "In-house deterministic CPU FFT for networked boats" (now ENV-33) from title and Scope;
  add ENV-33 to its dependencies. **ENV-30**: its cascade route is ENV-33.
- **ENV-24** is held by another thread; the only shared file is `feature.rs`. Whoever lands second
  rebases; the sea's hooks stay in one block before the sky pass.

## The implementer must not

Change `WaterQuery`, `kernel.rs` or a water bench row; add an FFT or any other crate; draw the sea
through `TranslucentQueue`; edit `euc_renderer` shaders; add a storage buffer to a render stage;
re-bless a golden; set a setting live that nothing reads; put a level, name or asset of a game in a
fixture; or set the package past `review`.
