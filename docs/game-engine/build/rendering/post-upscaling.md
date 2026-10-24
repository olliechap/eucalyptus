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
  rule winning (POST-04, review). 9 of 30 settings live.
- **Missing:** TAAU and `r.post.scale`, the `Upscaler` trait and plugins, ML upscaling, frame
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

### POST-03 TAAU and render scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | todo |

**Goal.** TAA upsamples from `r.post.scale` (50% to 100%) to the output, so the slice holds frame rate
on lower GPUs.

**Tests.** Quality goldens at 67% and 50%; `scale_one_matches_native_taa`.

**Settings.** `r.post.scale` live.

**Done when.** `cargo test -p euc_post -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.** Competitive rules (67% floor) still enforced.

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

## Module rules for implementers

1. Every GPU effect has a CPU reference and a GPU test against it.
2. Competitive rules are enforced in code; settings cannot bypass them.
3. Accessibility thresholds are approved by a person, never by an agent.
