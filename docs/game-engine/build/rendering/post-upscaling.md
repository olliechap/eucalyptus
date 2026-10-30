# Post and upscaling build spec (`euc_post`)

| | |
|---|---|
| Module spec | [rendering/post-upscaling.md](../../modules/rendering/post-upscaling.md) |
| Crates | `euc_post` (L3); `euc_post_ml` is specified, not built |
| Level now | v1 plus the P3 competitive profile, sharpening and accessibility |
| Next level | v1 gaps (M1, P3a), upscalers and DRS (P4), ML upscaler (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `PostFeature`: jitter contract, native TAA, histogram exposure, bloom, CPU-baked LUT grade with
  three tonemappers, CAS sharpening, colour-vision correction and simulation, the flash limiter,
  profile rules with the competitive profile and its hash. Sharpening runs before the grade, one
  LUT read a pixel, and `post_get_stack`, `post_pass_timings` and `post_capture` are in the engine
  MCP server (POST-01, review). The reduced-motion profile and profile combining, the stricter
  rule winning (POST-04, review). TAAU from `r.post.scale` with a thin-feature lock, a bilinear
  fallback and a 67% competitive floor; the renderer's render-scale hook (POST-03, review). 11 of
  30 settings live.
- **Missing:** the `Upscaler` trait and plugins, ML upscaling, frame
  generation, DRS, DOF, motion blur, lens effects, HDR output, wider-gamut grading and a GPU LUT
  bake, post volumes, the rest of the `post.*` surface (`set_stack`,
  upscalers, DRS, latency, goldens, profile validation). A person still has to review the flash
  limiter against the Harding test and the colour-vision matrices, from the
  [review packet](../../modules/rendering/reviews/post-accessibility.md) (POST-02, review).

## Work packages

### POST-01 One grade read for sharpening, and the agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** Sharpening reads its neighbours before the grade (one LUT read a pixel), and `post.*` tools
read the stack, exposure and pass timings and capture a stage.

**Tests.** CAS golden unchanged within tolerance; GPU time of the tonemap pass recorded; contract tests.

**Done when.** `cargo test -p euc_post -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** CPU reference `cas_sharpen` updated if the order changes.

### POST-02 Accessibility review packet

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | XS | — | review |

**Goal.** A short document in the module spec's folder with test clips and numbers so a person can
review the flash limiter against the Harding test and the colour-vision matrices. The WP prepares the
review; a person does it.

**Done when.** The document exists and is linked from the module spec's status; `cargo run -p xtask -- ci`.

**Review.** No claim of compliance is written by an agent.

Still open:
- Person check: a person reviews the flash limiter's threshold against the Harding test (it limits
  rises of the mean only, not local flashes or falls) and the colour-vision matrices, using the
  packet `docs/game-engine/modules/rendering/reviews/post-accessibility.md` with its clips and
  questions. Record the reviewer, the verdict and any threshold change here. No agent writes a
  compliance claim, so a delegated review cannot close this.

### POST-03 TAAU and render scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | review |

**Goal.** TAA upsamples from `r.post.scale` (50% to 100%) to the output, so the slice holds frame rate
on lower GPUs.

**Tests.** Quality goldens at 67% and 50%; `scale_one_matches_native_taa`.

**Settings.** `r.post.scale` live.

**Done when.** `cargo test -p euc_post -p euc_renderer`; `cargo run -p xtask -- ci`.

**Notes (implementer).** Built to two binding design reviews, on render scale and on TAAU quality, kept with the project's review notes outside the repository and summarised here.

- The renderer owns the sizes: during a frame `View::width/height` are the render size and `output_width/height` the output size, and features answer `RenderFeature::render_scale` before jitter. Post answers it from `r.post.scale` for main and editor views; the renderer never reads the key. `PostStack`'s own default stays 1.0, so tests, previews and captures that apply no settings stay native; games get the catalogue's 0.67 through `apply_settings`.
- TAAU runs at the output size: a Gaussian filter of the 3x3 render samples in output pixels, history weight scaled by how near the nearest sample came, and `ceil(8 / ratio²)` jitter phases (8 to 32). Without TAA a scaled view is upscaled bilinearly (`post.upscale`).
- Two fixes were needed for TAAU to beat bilinear, both only under render scale:
  - **A nearer surface than last frame is not a disocclusion.** When a jittered sample hit a thin wire it missed last frame, the depth test reset the history, so 4 to 15% of pixels had a history of one frame even with a still camera. TAAU now keeps that history and clips it.
  - **A thin-feature lock.** A ridge in the render samples locks the pixel's history against clipping and against reading a missed feature as a disocclusion. The lock decays 1/8 a frame and ends when the pixel's motion differs from the motion it was set with by over half an output pixel, so it does not trail a moving wire.
- Native TAA is bit-for-bit unchanged: it is its own entry point (`fs_taa`) with the scale steps compiled out; TAAU is `fs_taau`. The lock lives in `post.taa_lock` (Rgba16Float), created only for a scaled view: 66 MB extra at a 4K output.
- Before and after the fixes, mean FLIP over the last 8 frames (each against its own 16x supersampled pose), TAAU against bilinear:

  | Scene | Scale | Before | After |
  |---|---|---|---|
  | ThinWires | 67% | 0.032 / 0.0375 | 0.0142 / 0.0375 |
  | ThinWires | 50% | 0.046 to 0.049 / 0.0552 | 0.0270 / 0.0552 |
  | Pan | 67% | 0.037 to 0.042 / 0.040 to 0.042 | 0.0269 / 0.0396 |
  | Pan | 50% | 0.040 to 0.051 / 0.054 | 0.0350 / 0.0540 |
  | MovingWire, ghost share | 67% | 2.1% / 0.8% | 0.69% / 0.81% |

- **For a person to confirm:** the test bounds are the lavapipe measurements plus about 30% (each is commented in `taau_quality_at_67_percent`, `taau_quality_at_50_percent` and `taau_does_not_trail_a_moving_thin_wire`), well inside the spec's 0.08 at 67%. The spec has no TAAU 50% bound, so 0.10 is proposed in its test table. The rules hash of the competitive profile changes, because it now keeps `r.post.scale` at 0.67 or more (also a settings rule). The "TAAU details" list in the spec does not yet name the thin-feature lock; a person may add it as step 6.
- Out of scope: DRS (POST-05), the `Upscaler` trait and FSR (POST-06), mip bias, per-view scale overrides, and the same fixes at native resolution (POST-14).

**Review.** Competitive rules (67% floor) still enforced.

Still open:
- Person check: approve the TAAU thresholds. These are the test bounds in
  `taau_quality_at_67_percent`, `taau_quality_at_50_percent` and
  `taau_does_not_trail_a_moving_thin_wire` (the lavapipe measurements plus about 30%, inside the
  spec's 0.08 FLIP at 67%), the 0.10 FLIP bound at 50% proposed in the spec's test table, and the
  competitive profile's changed rules hash. Whoever approves the bounds also records whether the
  spec's "TAAU details" list gains the thin-feature lock as step 6. Under Ollie's delegation a
  delegated reviewer can give this approval, because nothing here is relaxed: the test bounds are
  new and tighter than the spec's ceiling, the 50% bound is new, and the rules-hash change tightens
  the competitive floor. Loosening any of these later, or any existing gate, baseline or test bound,
  needs a person (`agents/protected-areas.ron`: "Relaxing a gate needs a person"; verification spec,
  Baselines: "human approval for any relaxation"). Record the approval, or the bounds to use
  instead, here.

### POST-04 Reduced-motion profile

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | review |

**Goal.** A reduced-motion profile (no motion blur, no camera shake from post, limited bloom flicker)
selectable in player settings.

**Tests.** Profile rule tests like the competitive profile's.

**Done when.** `cargo test -p euc_post -p euc_settings`; `cargo run -p xtask -- ci`.

**Review.** Profiles combine predictably (the stricter rule wins).

### POST-05 Dynamic resolution

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POST-03, DIAG-05 | todo |

**Scope.** A pure DRS controller tested with simulated load, then wired to GPU timings. Gate: DRS
tests.

**Spec.** Task slicing step 6.

### POST-06 Upscaler trait and FSR

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | POST-03 | todo |

**Scope.** `Upscaler` trait, an FSR plugin, then optional vendor plugins each behind a licence check.

**Spec.** Task slicing step 7.

### POST-07 Depth of field, motion blur and lens effects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | — | todo |

**Scope.** DOF, motion blur, lens effects; all off in the competitive profile. Gate: goldens, perf.

**Spec.** Task slicing steps 4 and 9.

### POST-08 HDR output and wide-gamut grading

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | todo |

**Scope.** HDR10 and scRGB output, grading in a wider working space, a GPU LUT bake, authored LUTs in
log space.

**Spec.** Task slicing step 10.

### POST-09 Post volumes and cinematic overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | todo |

**Scope.** Volumes that blend post settings by position and per-camera overrides for cinematics.
Gate: blending tests.

**Spec.** Task slicing step 8.

### POST-10 ML upscaler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | POST-06 | todo |

**Scope.** `euc_post_ml`: dataset tool, inference through `euc_inference`, evaluation. Training is
outside the engine.

**Spec.** Task slicing step 12.

### POST-11 Frame generation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | POST-06, RHI-07 | todo |

**Scope.** Frame generation plugins with latency accounting; forbidden in competitive.

**Spec.** Task slicing step 13.

### POST-12 v3: joint reconstruction

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | POST-10 | todo |

**Scope.** Joint denoise and upscale with lighting's guide buffers, HUD-aware interpolation,
perceptual DRS.

**Spec.** Evolution path v3.

### POST-13 Move the `post_*` agent surface into `euc_post`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | review |

**Scope.** The `post_*` tools live in `euc_engine_mcp/src/post.rs` today. Move them into `euc_post`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

### POST-14 TAA thin features and disocclusion at native resolution

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | POST-03 | review |

**Scope.** Run TAAU's nearer-surface rule, thin-feature lock and motion-divergence release at
native resolution too, with one pipeline. Add the spec's temporal-stability test (still camera,
per-pixel luminance spread after 30 frames) on the thin-wires scene. End locks where the reactive
mask is set, with a reactive-mask rig. Re-check the moving-wire scene at native, which regressed
slightly when the gates were removed in a probe (FLIP 0.0071 to 0.0083, ghost 0.45% to 0.54%).
The probe measured native thin wires at 0.0285 to 0.0155 FLIP (flicker 0.0066 to 0.0008) and the
pan at 0.0246 to 0.0205, with the existing native TAA tests still passing.

**Spec.** TAAU details; Testing.

**Built.** One `fs_taa` entry point for both paths; only the reconstruction filter depends on
render scale. The lock history is kept at native too, and the reactive mask ends locks and sets
none. Native thin wires 0.0157 FLIP and 0.00067 flicker, pan 0.0207, moving wire 0.0070 with
0.54% ghosted pixels, all on lavapipe; the temporal-stability test, a reactive-mask rig and the
native moving-wire and pan checks are in `tests/gpu.rs`.

## Module rules for implementers

1. Every GPU effect has a CPU reference and a GPU test against it.
2. Competitive rules are enforced in code; settings cannot bypass them.
3. Accessibility thresholds are approved by a person, never by an agent.
