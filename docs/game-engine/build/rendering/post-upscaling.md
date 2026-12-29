# Post and upscaling build spec (`euc_post`)

| | |
|---|---|
| Module spec | [rendering/post-upscaling.md](../../modules/rendering/post-upscaling.md) |
| Crates | `euc_post` (L3); `euc_post_ml` is specified, not built |
| Level now | v1 plus the P3 competitive profile, sharpening, accessibility and the camera effects |
| Next level | v1 gaps (M1, P3a), upscalers and DRS (P4), ML upscaler (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `PostFeature`: jitter contract, native TAA, histogram exposure, bloom, CPU-baked LUT grade with
  three tonemappers, CAS sharpening, colour-vision correction and simulation, the flash limiter,
  profile rules with the competitive profile and its hash. Sharpening runs before the grade, one
  LUT read a pixel, and `post_get_stack`, `post_pass_timings` and `post_capture` are in the engine
  MCP server (POST-01, done). The reduced-motion profile and profile combining, the stricter
  rule winning (POST-04, done). TAAU from `r.post.scale` with a thin-feature lock, a bilinear
  fallback and a 67% competitive floor; the renderer's render-scale hook (POST-03, review).
  Depth of field, motion blur, chromatic aberration, vignette, flare ghosts, lens dirt and grain,
  each off by default (POST-07, done).
  scRGB and HDR10 output, the grade baked on the GPU, log LUTs and a Rec. 2020 working space
  (POST-08, review).
  Post volumes and per-camera overrides, with a stack, parameters and grading LUT a view
  (POST-09, review). Post-process materials from `euc_materials`
  before the grade, named by a view's stack and blended by its volumes (MAT-17, done).
  Dynamic resolution: a latency-matched controller on the renderer's whole-frame GPU time
  picks the render scale within `r.post.drs_*` bounds (POST-05, done), and a step allocates
  nothing: render-size targets at the largest scale, drawn in a rectangle (POST-18, done).
  The `Upscaler` trait with post's TAAU built in and an FSR 1 plugin (EASU and RCAS ported
  from AMD's MIT source), selected by `r.post.upscaler` (POST-06, review). 27 of 30 settings live.
- **Missing:** the temporal FSR and vendor plugins (POST-19, POST-20), ML upscaling, frame
  generation, a wide-gamut display transform, the rest of the `post.*` surface (`set_stack`,
  upscalers, DRS, latency, goldens, profile validation). Ollie accepted the flash limiter's limits
  (tightened by POST-16, done: a rise limit per unit of time and at most three flashes a second)
  as written, from the
  [review packet](../../modules/rendering/reviews/post-accessibility.md) (POST-02, done); a
  Harding-type analyser run on a calibrated display waits on hardware (VER-23).

## Work packages

### POST-01 One grade read for sharpening, and the agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** Sharpening reads its neighbours before the grade (one LUT read a pixel), and `post.*` tools
read the stack, exposure and pass timings and capture a stage.

**Tests.** CAS golden unchanged within tolerance; GPU time of the tonemap pass recorded; contract tests.

**Done when.** `cargo test -p euc_post -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** CPU reference `cas_sharpen` updated if the order changes.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-c.md` C8, with the spec's "measured 0.044, bound 0.06" nit applied; record `reviews/done-sweep/POST-01.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### POST-02 Accessibility review packet

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | XS | — | done |

**Goal.** A short document in the module spec's folder with test clips and numbers so a person can
review the flash limiter against the Harding test and the colour-vision matrices. The WP prepares the
review; a person does it.

**Done when.** The document exists and is linked from the module spec's status; `cargo run -p xtask -- ci`.

**Review.** No claim of compliance is written by an agent.

**Done (2026-12-08).** Ollie, the owner, reviewed the packet and accepted the limits as written
("Yes to all", project chat, 2026-12-08, cmsg_01LTfZgig7JEGHXLqUk7Vi14VwUJE3Y7E7oCd6sQfqfsEd), answering a summary that listed the 10% rise per
frame, at most three flashes a second and unlimited falls. No threshold changed and no display was
used. An agent wrote it into the packet's [reviewer's record](../../modules/rendering/reviews/post-accessibility.md#the-reviewers-record);
no agent claims compliance.

Still open:
- Carried to VER-23 (hardware): a Harding-type analyser run on a calibrated display, with the
  packet's clips 1 to 8 on the GPU path at 60 fps and at 144 fps or more, limiter on and off. Ollie
  did not rule on whether the run is needed, so it waits on hardware, not on this WP.
- The packet's numbers are POST-16's (since 2026-11-22): a rise limit of 10% per sixtieth of a
  second, never more than 10% in one frame, and at most three flashes a second, counted from changes
  of 12.5% or more. Falls, local flashes and saturated-red flashes are not limited, and the limiter
  meters the scene-referred mean before the tonemapper. The earlier note about a 10%-a-frame
  relative limit that let 5 Hz through at 60 fps (1.78:1) described the pre-POST-16 limiter and
  no longer applies (`reviews/done-sweep/batch47-ruling-b.md` B6).
- The colour-vision matrices (the packet's question 7): ruled by delegated review (Decision Maker,
  2026-12-08, `reviews/done-sweep/post02-q7-post16-ruling.md` part 1). Machado full severity and the 0.7 shift kept; follow-ups POST-28
  (range, severity, tritan check, citations) and POST-29 (a test with people who have each kind).

### POST-03 TAAU and render scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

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
- TAA and TAAU are one `fs_taa` since POST-14; scale 1.0 matches native bit for bit (`scale_one_matches_native_taa`). The lock lives in `post.taa_lock` (Rgba16Float), kept for every TAA view since POST-14, native included: 66 MB more at a 4K output.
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
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-22): run the TAAU and native thin-feature lock bounds on a real GPU; the bounds in `euc_post/tests/gpu.rs` are lavapipe measurements (POST-03 and POST-14).
- Person check (delegated, Decision Maker, 2026-11-20): approved (`reviews/done-sweep/layer0-ruling.md`,
  question 3). On main, `euc_post/tests/gpu.rs`:
  - At 67% the bounds are 0.020 (thin wires, measured 0.0142) and 0.035 (pan, measured 0.0269).
  - At 50% they are 0.036 (0.0270) and 0.047 (0.0350).
  - Each TAAU result must also beat bilinear by 20%, and the thin-wire test holds the spec's
    ghosting bound.
  - Every bound is new and below the spec's ceilings: 0.08 at 67%, and 0.10 at 50%, which is
    accepted as proposed in the spec's test table.
  - The competitive profile adds `r.post.scale` and `r.post.drs_min_scale` in 0.67 to 1.0
    (`profile.rs`:71 to 72). That tightens the floor, so the rules hash changes by design.
  - The "TAAU details" list gains step 6, "thin-feature locks with motion-divergence release", as
    `post03-taau-quality.md` asked. It describes built and tested behaviour, and no Open section
    changes.

  Loosening any of these needs a person.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/post03-ruling.md`, ruled on its own (the two-entry-point design is superseded by POST-14, which owns that departure), with `reviews/done-sweep/layer0-ruling.md` S2 and its delegated person check; record `reviews/done-sweep/POST-03.md`, on `main` c9d37374 (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; c9d37374 adds docs only); the real-GPU run of its bounds carried to VER-23. It has no dependencies.

### POST-04 Reduced-motion profile

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Goal.** A reduced-motion profile (no motion blur, no camera shake from post, limited bloom flicker)
selectable in player settings.

**Tests.** Profile rule tests like the competitive profile's.

**Done when.** `cargo test -p euc_post -p euc_settings`; `cargo run -p xtask -- ci`.

**Review.** Profiles combine predictably (the stricter rule wins).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B3 (sample, passed), with the module spec's stale `ui.reduced_motion` sentence fixed; record `reviews/done-sweep/POST-04.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### POST-05 Dynamic resolution

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POST-03, DIAG-05 | done |

**Goal.** The render scale follows the GPU's load: a frame that runs long lowers the scale of
the frames after it, and room to spare raises it again, within bounds the game and the profile
set, so the GPU frame stays near its target (15 ms at 60 fps, 7.5 ms competitive). A pure
controller decides the scale from frame numbers and GPU times, so its tests feed it scripted
load and every machine gets the same answer; the post feature feeds it the renderer's
whole-frame GPU time.

**Read first.**
- Module spec: [Dynamic resolution](../../modules/rendering/post-upscaling.md#dynamic-resolution),
  What to build item 6, `DynamicResolution` and `FrameCostHint` in the API sketch, the DRS rows
  of Performance budgets and Testing, invariant 4 ("DRS never reallocates render targets") and
  the known trap ("controllers that oscillate because they ignore the 2-frame timestamp
  delay"), task slicing step 6, POST-D4.
- POST-03's Built notes (the render-scale hook; TAA histories are at the output size).
- `euc_post/src/feature.rs` (`prepare`, `render_scale`, `Shared`), `stack.rs` (`SETTINGS`,
  `apply_unchecked`, `enforce`), `profile.rs` (`COMPETITIVE_RULES`' `r.post.drs_min_scale` and
  `r.post.drs_target_ms` ranges).
- `euc_renderer`: `Renderer::render` (render scale, `PassTimer`, the submit),
  `RenderFeature::render_scale`, `PrepareContext`, `graph.rs`'s `ResourcePool`.
- DIAG-05 (GPU spans on the shared timeline): the RHI's timestamps and
  `Device::read_timestamps_async`.

**Change.**
- New `euc_post/src/drs.rs`: the settings, the controller and its tests.
- `stack.rs`: `PostStack::drs`, five setting keys, the competitive ranges in `enforce`.
- `feature.rs`: the controller in `Shared`, updated in `prepare`; `render_scale` answers with
  its scale while DRS is on; `PostHandle::hint_frame_cost` and `drs_report`; a camera cut
  (`reset_history`) reaches the controller.
- `euc_renderer` (the minimal hook): `GpuFrameTime`, `RenderFeature::wants_gpu_frame_time`,
  `PrepareContext::gpu_frame`, `Renderer::set_frame_timing`, `timing_frames`,
  `gpu_frame_time` and `wait_gpu_frame_time`; two timestamps a frame in command lists of their
  own around the frame's.
- `tests/gpu.rs` in both crates, `post-upscaling.settings.ron`, docs.

**Decisions made here** (delegated; none marks an Open section Decided).
- **A latency-matched controller in log space, not the sketch's textbook PID.** The spec's
  formula integrates the error of frame N−2 into the scale of frame N+1; with the timing three
  frames late that counts each slow frame three times, which is the oscillation the spec warns
  of. Here a GPU time `t` of a frame drawn at scale `s` gives the scale that frame would have
  needed, `s·√(T/t)` (cost follows the pixel count, `s²`). Falls take that at once; rises move a
  quarter of the way a measured frame (`rise_rate`). Because each estimate is judged against the
  scale its own frame was drawn at, the frames still in flight after a drop do not drop it
  again. With a fixed cost on top of the per-pixel cost the update still converges on the scale
  that meets the target, from either side and without overshoot (its gain is
  `1 − k·s²/T`, in 0..1). In PID terms it is an integral controller on `ln(T/t)` with a gain the
  pixel-cost model sets; POST-D4's "PID on GPU timestamps with predictive hints" is otherwise
  kept, and `PidGains` is not built.
- **Steps, rounding and hysteresis.** The scale handed out is a multiple of 1/32 (17 sizes from
  0.5 to 1) or a bound, rounded down so a step never asks for more than the estimate, and it
  moves only when the estimate is `r.post.drs_hysteresis` (0.02 of scale, absolute) or more away.
  Timing noise of ±4% then moves nothing.
- **The GPU time is the whole frame**: from a timestamp in a command list submitted before the
  frame's lists to one in a list submitted after them, read back without blocking like the pass
  timings. Pass timing is not used: it forces one command list a frame, and the sum of passes
  misses the gaps between them. A feature asks for the stamps through
  `RenderFeature::wants_gpu_frame_time`; post asks while DRS is on. Adapters without timestamps
  inside encoders get no time, and DRS then holds its starting scale.
- **One scale for every main and editor view.** There is one GPU frame time a frame, so the
  spec's "scale per view" is one scale shared by the views that render scaled; capture and
  shadow views stay native as before.
- **`r.post.scale` is where DRS starts**; while DRS is on its bounds rule, and when it is
  turned off the fixed scale applies again. `PostStack`'s own DRS is off, like its scale of 1, so
  previews, captures and tests that apply no settings are unchanged; games get the catalogue's
  default (on) when they apply settings.
- **Hints.** `HeavyAhead { expected_extra_ms }` is for the frame being chosen: the scale drops
  by what the extra cost needs at the current cost, at most 10% (`max_hint_drop`), and timings
  of frames before it cannot raise it again until the hinted frame's own timing lands.
  `CameraCut` (also sent by `PostHandle::reset_history`) discards timings of frames drawn before
  the cut.
- **Render targets are reallocated on a size change.** Invariant 4 is not met: the renderer's
  graph textures and per-view history pairs are sized by the render size, so each scale step
  takes new textures from the pool (kept 8 frames, so a step back is free for 8 frames), and
  render-size histories of other features (lighting's denoiser, culling's HZB) restart. Post's
  TAA histories are at the output size and survive. The steps and the hysteresis keep changes
  rare; drawing every view into targets of its largest size with a viewport touches the
  renderer and every scene feature, and is POST-18.

**API.**
```rust
// euc_post::drs, re-exported at the crate root
pub const DRS: &str;            // "r.post.drs", and DRS_TARGET_MS, DRS_MIN_SCALE,
                                // DRS_MAX_SCALE, DRS_HYSTERESIS
pub const DRS_STEP: f32 = 1.0 / 32.0;
pub const DRS_TARGET_SHARE: f32 = 0.9;
pub struct DrsSettings { pub enabled: bool, pub target_gpu_ms: f32, pub min_scale: f32,
    pub max_scale: f32, pub hysteresis: f32, pub rise_rate: f32, pub max_hint_drop: f32 }
impl DrsSettings { pub fn bounds(&self) -> (f32, f32); pub fn target(&self) -> f32;
    pub fn budget_ms(&self) -> f32; }
pub enum FrameCostHint { None, HeavyAhead { expected_extra_ms: f32 }, CameraCut }
pub struct GpuFrameSample { pub frame: u64, pub gpu_ms: f32 }
pub struct DrsSample { pub frame: u64, pub scale: f32, pub measured: Option<GpuFrameSample> }
pub struct DrsReport { pub enabled: bool, pub scale: f32, pub estimate: f32,
    pub target_gpu_ms: f32, pub budget_ms: f32, pub samples: Vec<DrsSample>,
    pub over_budget_frames: u32, pub longest_over_budget_run: u32, pub scale_changes: u64 }
pub struct DynamicResolution { /* … */ }
impl DynamicResolution {
    pub fn new(settings: DrsSettings, start: f32) -> Self;
    pub fn configure(&mut self, settings: DrsSettings, start: f32);
    pub fn update(&mut self, frame: u64, sample: Option<GpuFrameSample>, hint: FrameCostHint)
        -> f32;
    pub fn scale(&self) -> f32;
    pub fn estimate(&self) -> f32;
    pub fn scale_of(&self, frame: u64) -> Option<f32>;
    pub fn report(&self) -> DrsReport;
}
pub fn step_down(scale: f32) -> f32;

// euc_post
pub struct PostStack { /* … */ pub drs: DrsSettings }
impl PostHandle {
    pub fn hint_frame_cost(&self, hint: FrameCostHint);
    pub fn drs_report(&self) -> DrsReport;
}

// euc_renderer
pub struct GpuFrameTime { pub frame: u64, pub gpu_ms: f64 }
pub trait RenderFeature { /* … */ fn wants_gpu_frame_time(&self) -> bool { false } }
pub struct PrepareContext<'a> { /* … */ pub gpu_frame: Option<GpuFrameTime> }
impl Renderer {
    pub fn set_frame_timing(&mut self, on: bool);
    pub fn timing_frames(&self) -> bool;
    pub fn gpu_frame_time(&self) -> Option<GpuFrameTime>;
    pub fn wait_gpu_frame_time(&mut self) -> Option<GpuFrameTime>;
}
```

**Steps.**
1. `drs.rs`: the controller as above, with a simulated GPU in its tests (a fixed cost plus a
   cost per full-resolution frame times `scale²`, timings landing a set number of frames late,
   optional seeded noise).
2. `PostStack::drs` and the keys; `enforce` pulls the DRS bounds and target inside the profile's
   ranges (competitive: lowest scale 0.67 or more, target 7.5 ms or less).
3. The renderer's frame stamps and `PrepareContext::gpu_frame`.
4. `PostFeature`: configure and update the controller in `prepare` (before the renderer asks
   for render scale), answer `render_scale` with it, ask for the frame time while on.
5. Settings, docs.

**Tests.**
- `drs.rs`, on a simulated GPU whose timings land three frames late (the spec's "scale(N+1)
  from frame N−2"):
  - `a_steady_load_settles_under_the_target_and_stays` (from above and from below);
  - `timing_noise_moves_the_scale_by_less_than_two_percent` (the spec's `test_drs_steady`:
    ±3% noise on three load shapes, amplitude over 240 frames);
  - `a_spike_is_over_budget_only_until_its_timing_lands` (the spec's `test_drs_spike`: 40% more
    work is over the frame budget for exactly the three frames drawn before its timing lands,
    within the hard limit of 4; the two frames still in flight do not drop the scale again; the
    same spike hinted with `HeavyAhead` is never over budget);
  - `a_ramp_is_followed_one_way_without_overshoot`;
  - `the_timing_delay_does_not_make_it_oscillate` (delays of 1, 3 and 6 frames: monotone
    climbs and at most two steps down after a jump in load);
  - `the_scale_stays_in_its_bounds_and_on_steps`, `small_changes_are_held_by_the_hysteresis`,
    `the_same_inputs_give_the_same_scales` (bit for bit, with noise, hints and cuts),
    `a_heavy_frame_hint_drops_the_scale_by_at_most_its_limit`,
    `a_camera_cut_ignores_timings_from_before_it`, `unusable_timings_are_ignored`,
    `reconfiguring_keeps_the_scale_inside_the_new_bounds`, `steps_round_down`.
- `stack.rs`: `drs_settings_apply_by_key_and_the_competitive_rules_bound_them`.
- `euc_renderer/tests/deferred.rs`: `frame_timing_measures_the_whole_frame_a_feature_asks_for`
  (off unless asked for; the frame's own command list count unchanged; the whole frame spans
  the sum of its timed passes; a feature sees only earlier frames' times).
- `euc_post/tests/gpu.rs`, on whatever adapter is present:
  - `dynamic_resolution_follows_the_gpu_frame_time` (an impossible target drives the render size
    to the lowest scale from the first frame with a timing; a generous one climbs back to
    native without passing it);
  - `dynamic_resolution_at_full_scale_draws_what_native_draws` (texel for texel);
  - `the_competitive_profile_keeps_dynamic_resolution_at_67_percent`.

**Settings.** `r.post.drs`, `r.post.drs_target_ms`, `r.post.drs_min_scale`,
`r.post.drs_max_scale` and `r.post.drs_hysteresis` get `live: true`.

**Done when.**
- `cargo test -p euc_post --features tools`
- `cargo test -p euc_renderer`
- `cargo run -p xtask -- check-settings`
- `cargo run -p xtask -- ci`

**Review.**
- The controller reads no clock, device or global: its scale is a function of the calls made.
- A timing is judged against the scale its own frame was drawn at.
- With DRS off (the stack's default) nothing changes: no frame stamps, the fixed scale.
- The competitive rules and their hash are unchanged (`COMPETITIVE_RULES` is not edited); the
  existing ranges now bound the controller.
- The renderer change is the hook only: it never reads a `r.post.*` key.

**Follow-ups (named, not in this WP).**
- POST-18: render targets at their largest size with a viewport, so a scale change allocates
  nothing (invariant 4).
- `post_drs_stats` on the agent surface and the DRS graph overlay (`DrsReport` holds the data).
- Per-view budgets when several views render scaled.
- An upscaler's `caps` bounding the scale (POST-06).

**Built (review).** As above. On lavapipe at a 64-pixel view the timing of each frame lands for
the next (the test waits for it): an impossible target takes the render width from 64 to 32 on
the first frame with a timing and holds it there; a generous one climbs 40, 46, 50, 52, 56, 58,
60, 62 and reaches 64 by the 22nd frame. In the simulation a 40% spike is over budget for three
frames with timings three frames late, and the scale holds still under ±3% noise.

Provisional on: DIAG-05 (done; its GPU timestamps under the frame stamps).

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): carried to VER-20, reviews/done-sweep/batch31-ruling.md P2, the target unchanged. The spec's spike target ("≤ 2 consecutive" frames over budget) cannot be met
  without a hint when timings land two frames after the frame they measure; the tests hold the
  measured three, inside the hard limit of 4. Confirm the target or the measurement delay.
- Person check (delegated, Decision Maker, 2026-11-29): carried to VER-23, reviews/done-sweep/batch31-ruling.md P1. Run a real scene on a real GPU with DRS on, at 60 and 120 fps targets, and look
  for popping as the scale steps and for the restarts of render-size histories (lighting's
  denoiser, culling's HZB) noted under invariant 4; nothing here was measured above 64 pixels.
- Person check (delegated, Decision Maker, 2026-11-29): decided as built, reviews/done-sweep/batch31-ruling.md P7. The departure from the sketch's PID (`PidGains`) and the defaults (1/32 steps,
  0.02 hysteresis, a quarter of the way up a frame, 10% largest hint drop).
- Person check (delegated, Decision Maker, 2026-11-29): moot: the marking records the status. The board was not updated; the `eucalyptus` MCP server did not connect.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 5; the controller and its defaults decided as built (P7); `cargo test -p euc_post --features tools` run in `ci-logs/done-sweep/extra-b31.log`; carries: the spike row, target unchanged, to VER-20 (P2), DRS on a real GPU to VER-23 (P1); record `reviews/done-sweep/POST-05.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### POST-06 Upscaler trait and FSR

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | POST-03 | done |

**Goal.** Every way of rebuilding the output from a lower render size sits behind one
`Upscaler` trait with the same inputs, post's TAAU built in and always there, and an FSR
plugin ported into the engine as the first plugin, selected by `r.post.upscaler`. Vendor SDK
plugins (DLSS, XeSS) and the temporal FSR line are split out (POST-19, POST-20): each needs a
decision this WP cannot make.

**Read first.**
- Module spec: What to build items 3 and 15 (upscaler plugins, sharpening per upscaler),
  [Pass order](../../modules/rendering/post-upscaling.md#pass-order) ("upscale early"), the
  `Upscaler`, `UpscaleInputs`, `UpscaleCaps` and `UpscalerRegistry` sketch, invariant 5,
  Open-source starting points (the FidelityFX row), task slicing step 7, the agent surface's
  `post.list_upscalers` and `post.set_upscaler`, the known trap "shipping vendor SDKs in the
  default build without licence approval", POST-D2.
- POST-03's and POST-05's Built paragraphs (render scale, DRS).
- `euc_post/src/feature.rs` (`build`'s TAA and bilinear upscale, `jitter`, `render_scale`,
  `params_bytes`), `shaders.rs` (`TAA_WGSL`'s `resolve`), `stack.rs` (`UpscaleSettings`),
  `profile.rs` (the competitive rules forbid `r.post.upscaler = "ml"`).
- AGENTS.md "Licences" and `engine/deny.toml`; CONTRIBUTING on `engine/licence_texts/`.
- `ffx_fsr1.h` v1.20210629 and `license.txt` in GPUOpen-Effects/FidelityFX-FSR (MIT).

**Change.**
- New `euc_post/src/upscaler.rs`: the trait, caps, inputs, `UpscalerInfo`, `select`.
- New `euc_post/src/fsr.rs`: EASU, RCAS and the reversible tonemapper as CPU references, the
  same in WGSL (`FSR_WGSL`), and `FsrUpscaler`.
- `stack.rs`: `UpscaleSettings::upscaler` and `r.post.upscaler`.
- `feature.rs`: the plugins (FSR registered by default, `PostFeature::with_upscaler` for more),
  their caps per device, selection per frame, TAA at the render size before a spatial plugin,
  a temporal plugin in place of TAA, the scale and DRS bounds kept inside the active caps,
  post's sharpening stepping back for an upscaler that sharpens, `PostHandle::upscalers` and
  `active_upscaler`.
- `shaders.rs`: TAA can resolve at the render size (`params.taa.w`).
- `engine/licence_texts/fidelityfx-fsr.txt`: AMD's MIT notice, which the ported code keeps.
- Settings, docs.

**Decisions made here** (delegated; none marks an Open section Decided).
- **FSR 1, ported, not a crate.** FSR 1 (EASU and RCAS, `ffx_fsr1.h` v1.20210629) is MIT,
  which `deny.toml` allows; no crate wraps it, and its two passes are about 300 lines of
  shader, so they are ported to WGSL and Rust with AMD's notice kept in the file and in
  `licence_texts/`. FSR 2 and 3 (temporal, MIT in the FidelityFX SDK) are about ten passes and
  their own history; a faithful port is its own WP (POST-19). FSR 4 is not open source. So the
  "FSR plugin" built here is FSR 1, under the name `fsr`.
- **The trait fits this engine's graph.** Inputs are named graph textures and post's exposure
  buffer, not the sketch's `RgTexture` handles; `add_passes` writes a texture post created.
  `caps` takes the RHI `Device`; `UpscaleCaps` gains `temporal` and `sharpens` and leaves out
  `vendor` (no plugin needs it yet). `frame_dt_s` is left out until a temporal plugin reads it.
- **TAAU stays post's own code, listed as the built-in `taau`.** Its pass shares post's
  exposure, reactive mask, thin-feature lock, history debug view and parameters; moving it
  behind the trait would route post's internals through the public inputs for no consumer. It
  is always available, `auto` picks it, and any name that is not registered or cannot run on
  the device falls back to it.
- **Spatial plugins get anti-aliased input**: post runs its TAA at the render size first (the
  FSR 1 integration guide's order), with jitter at the native phase count; a temporal plugin
  would replace post's TAA and get the jittered colour, depth, motion and reactive mask.
- **HDR through the reversible tonemapper.** EASU and RCAS are made for 0..1 perceptual input;
  the plugin exposes the image with post's exposure, maps it with FSR's own SRTM, upscales and
  sharpens there, and maps back, as the header advises for linear HDR.
- **Sharpening per upscaler.** An upscaler that sharpens (`caps.sharpens`) gets
  `r.post.sharpen` as its strength (RCAS's `2^-stops`, 0 skipping its pass) and post's CAS
  steps back for that view, so the image is sharpened once.
- **The scale stays inside the active upscaler's range**: FSR's 50% floor clamps
  `r.post.scale` and dynamic resolution's lowest scale while FSR is selected.
- **Vendor SDKs are not added.** DLSS and XeSS need SDKs under vendor licences, a person's
  decision (module spec "Human review required", AGENTS.md). POST-20 says what each needs so a
  person can decide; until then `dlss` and `xess` fall back to TAAU.

**API.**
```rust
// euc_post::upscaler, re-exported at the crate root
pub const TAAU: &str = "taau";
pub const AUTO: &str = "auto";
pub struct UpscaleCaps { pub min_scale: f32, pub max_scale: f32, pub temporal: bool,
    pub sharpens: bool, pub needs_exposure: bool, pub added_latency_ms: f32 }
pub const TAAU_CAPS: UpscaleCaps;
pub struct UpscaleInputs { pub view: ViewId, pub color: String, pub depth: Option<String>,
    pub motion: Option<String>, pub reactive: Option<String>, pub exposure: Buffer,
    pub exposure_name: &'static str, pub jitter_px: [f32; 2], pub camera_cut: bool,
    pub render_size: [u32; 2], pub output_size: [u32; 2], pub sharpness: f32 }
pub trait Upscaler: Send {
    fn name(&self) -> &'static str;
    fn caps(&self, device: &Device) -> Option<UpscaleCaps>;
    fn jitter_phases(&self, base: u32, ratio: f32) -> u32 { base }
    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> { Ok(()) }
    fn add_passes(&mut self, device: &Device, graph: &mut RenderGraph,
        inputs: &UpscaleInputs, output: &str);
    fn reset_history(&mut self, view: Option<ViewId>) {}
}
pub struct UpscalerInfo { pub name: &'static str, pub available: bool,
    pub caps: Option<UpscaleCaps> }
pub fn select(wanted: &str, available: &[(&'static str, Option<UpscaleCaps>)]) -> Option<usize>;

// euc_post::fsr, re-exported at the crate root
pub struct FsrUpscaler;                     // name "fsr"; FsrUpscaler::new()
pub const FSR_CAPS: UpscaleCaps;
pub fn easu(load: &dyn Fn(i32, i32) -> [f32; 3], input: [u32; 2], output: [u32; 2],
    ip: [u32; 2]) -> [f32; 3];
pub fn rcas(load: &dyn Fn(i32, i32) -> [f32; 3], ip: [i32; 2], sharpness: f32) -> [f32; 3];
pub fn srtm(c: [f32; 3]) -> [f32; 3];
pub fn srtm_inv(c: [f32; 3]) -> [f32; 3];
pub fn fsr_upscale(image: &[[f32; 3]], input: [u32; 2], output: [u32; 2], exposure: f32,
    sharpness: f32) -> Vec<[f32; 3]>;
pub const FSR_WGSL: &str;

// euc_post
pub struct UpscaleSettings { pub scale: f32, pub upscaler: String }   // r.post.upscaler
impl PostFeature { pub fn with_upscaler(self, upscaler: Box<dyn Upscaler>) -> Self; }
impl PostHandle {
    pub fn upscalers(&self) -> Vec<UpscalerInfo>;
    pub fn active_upscaler(&self) -> &'static str;   // the last view's
}
```

**Steps.**
1. `upscaler.rs` and `fsr.rs`'s CPU references, with unit tests.
2. `FSR_WGSL` (formula for formula, the header's bit-trick reciprocals included) and
   `FsrUpscaler`.
3. `r.post.upscaler` on the stack; the plugin list on the feature; caps per device at register.
4. `build`: select; for a spatial plugin under render scale, TAA at the render size then the
   plugin into `post.upscaled`; for a temporal plugin, the plugin in place of TAA; else as
   before. `jitter`, `render_scale` and the DRS bounds follow the selection.
5. Licence text, settings, docs.

**Tests.**
- `upscaler.rs`: `selection_falls_back_to_taau`.
- `fsr.rs`: `the_reciprocals_are_the_headers`, `srtm_round_trips_and_keeps_the_ratio`,
  `easu_keeps_flat_colour_and_stays_inside_its_four_nearest` (a hard edge stays monotone,
  within its neighbours and sharper than bilinear), `rcas_at_zero_changes_nothing_and_never_overshoots`
  (all-black and all-white neighbourhoods stay finite), `fsr_upscale_keeps_flat_hdr_colour`.
- `stack.rs`: `upscaler_setting_applies_and_the_competitive_profile_refuses_ml`.
- `tests/gpu.rs`:
  - `fsr_matches_its_cpu_reference` (a 32-pixel HDR image upscaled to 64, TAA off, with and
    without sharpening, against `fsr_upscale`, within 1% plus a half-float step);
  - `fsr_beats_bilinear_against_the_full_resolution_image` (an edge-rich image rendered at 64,
    box-filtered to 32, upscaled back: mean FLIP of FSR below bilinear's);
  - `fsr_at_full_scale_is_native_taa` (texel for texel: no FSR pass at scale 1);
  - `fsr_runs_taa_at_the_render_size_and_keeps_the_scale_in_range` (the passes and their sizes;
    `r.post.scale = 0.33` renders at 50%);
  - `unknown_upscalers_fall_back_to_taau` (`dlss`, `xess`: the TAAU passes, `active_upscaler`
    is `taau`).
- Every earlier test passes unchanged: with the default `auto` nothing changes. `euc_settings`'
  `menu_lists_live_player_rows_and_draws_with_ui_widgets` used `r.post.upscaler` as its
  example of a row the engine does not read; it now expects the upscaler row in the menu and
  uses `settings.brightness` for the hidden and the greyed row.

**Settings.** `r.post.upscaler` gets `live: true` (`auto`, `taau`, `fsr`; `dlss`, `xess` and
`ml` fall back to TAAU until their plugins exist).

**Done when.**
- `cargo test -p euc_post --features tools`
- `cargo run -p xtask -- check-settings`
- `cargo run -p xtask -- ci`

**Review.**
- With `auto` (the default) every earlier output is unchanged.
- `FSR_WGSL` and the CPU functions are the header's formulas, constant for constant; the
  engine's additions (clamped loads, the SRTM around both passes, the guards on RCAS's
  limiters) are marked as such.
- AMD's notice is in `fsr.rs` and `licence_texts/fidelityfx-fsr.txt`; no new crate, so
  `Cargo.lock` and `deny.toml` are unchanged.
- No vendor SDK, binary or header is added.
- The competitive rules and their hash are unchanged.

**Follow-ups (named, not in this WP).**
- POST-19: the temporal FSR line as a temporal plugin. POST-20: vendor plugins, after a
  person's licence decision.
- `post_list_upscalers` and `post_set_upscaler` on the agent surface (`PostHandle::upscalers`
  and the setting hold the data).
- Under dynamic resolution a spatial plugin's TAA history is at the render size, so each scale
  step restarts it; POST-18 keeps render-size targets at their largest size.
- The player-facing help still lists `dlss`, `xess` and `ml` choices; they fall back to TAAU.

**Built (review).** As above. On lavapipe a 32-pixel HDR image upscaled to 64 matches
`fsr_upscale` within 38% of the bound (1% plus a half-float step) without sharpening and
within 87% of it with RCAS at 0.6. Against the full-resolution image of an edge-rich scene
(box-filtered to half size, upscaled back), mean FLIP is 0.140 with FSR and 0.209 bilinear. At
scale 1 FSR adds no pass and the output is native TAA's texel for texel; at `r.post.scale` 0.33
the scene renders at 50%; `dlss` and `xess` fall back to TAAU. The header's approximate
reciprocal in RCAS's resolve dims by up to 0.4% even at zero sharpness, so the pass is skipped
at 0.

Differences from the text and limits:
- Everything under "Decisions made here"; in particular the plugin is FSR 1 (spatial), not the
  temporal FSR 2/3 the spec's starting-points row names, and TAAU is not itself a trait object.
- Measured at 64 pixels on lavapipe only; no timing against a budget (the spec has no FSR row).

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch27-ruling-B.md P-POST-06a. Run FSR on a real GPU at 1080p to 4K and compare it with TAAU at 67% and 50%,
  and approve or change the CPU-reference bound (1% plus a half-float step: the sharpened case
  used 87% of it on lavapipe) and the FLIP comparison; no stored picture was approved.
- Person check (delegated, Decision Maker, 2026-11-28): the licence confirmed; the packaging half fails and is PKG-25, a release blocker, reviews/done-sweep/batch27-ruling-B.md P-POST-06b and C1. The licence read: FSR 1 is MIT (AMD, 2021), ported with its notice in
  `fsr.rs` and `engine/licence_texts/fidelityfx-fsr.txt`; no crate or binary was added. Confirm
  the notice ships with packaged games (`euc-package --licence-texts`).
- Person check (delegated, Decision Maker, 2026-11-28): accepted, reviews/done-sweep/batch27-ruling-B.md P-POST-06c. The choice of FSR 1 for "the FSR plugin" and the split of FSR 2/3 (POST-19)
  and of DLSS and XeSS (POST-20, a licence decision for a person).
- Not a person check (reviews/done-sweep/batch27-ruling-B.md P-POST-06d): the board was not updated; the `eucalyptus` MCP server did not connect.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #627 retro-reviewed (`reviews/done-sweep/retro-POST-06.md`); the FSR 1 choice accepted (P-POST-06c); S1 filed as PKG-25, a release blocker for any game linking `euc_post` (C1); carry: the real GPU comparison to VER-23; record `reviews/done-sweep/POST-06.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### POST-07 Depth of field, motion blur and lens effects

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | — | done |

**Goal.** A camera can blur what is out of focus, smear what moves, and show its lens: depth of
field from a physical lens, motion blur along the motion vectors, and chromatic aberration,
vignette, flare ghosts, lens dirt and film grain. Each is off by default, costs nothing while off,
and the competitive and reduced-motion profiles turn off what they forbid.

**Read first.**
- Module spec: [Pass order](../../modules/rendering/post-upscaling.md#pass-order), What to build
  items 7 and 9 to 11, the `PostStack` part of the API sketch, the competitive profile
  (item 17) and task slicing steps 4 and 9.
- `euc_post/src/feature.rs` (`PostFeature::build`, the bloom chain, `params_bytes`, `Stage`),
  `shaders.rs` (`COMMON_WGSL`, `TAA_WGSL`'s `view_distance` and `camera_motion`,
  `TONEMAP_WGSL`), `stack.rs` (`apply_unchecked`, `enforce`, `set_quality`), `profile.rs`
  (`COMPETITIVE_RULES`, `REDUCED_MOTION_RULES`), `exposure.rs` (`PhysicalCamera`),
  `tests/gpu.rs` (`Rig`, `HdrSource`).
- `euc_renderer`'s `GBUFFER_DEPTH` (reverse Z) and `GBUFFER_MOTION` (screen-UV motion since the
  last frame, at the render size).

**Change.**
- New `euc_post/src/effects.rs`: the settings and the CPU references.
- `stack.rs`: three fields on `PostStack`, eight setting keys, the profile enforcement,
  `set_camera`, the depth of field quality per tier.
- `shaders.rs`: five `vec4`s on `PostParams`, the grain in the tonemap pass, and `DEPTH_WGSL`,
  `DOF_WGSL`, `MOTION_BLUR_WGSL`, `LENS_WGSL`.
- `feature.rs`: the passes, the lens dirt texture and `PostHandle::set_lens_dirt`, the frame
  counter for the grain.
- `agent_surface.rs`: `post_get_stack` reports the three groups.
- `tests/gpu.rs`: the GPU tests below.
- `post-upscaling.settings.ron`: eight keys go live.
- Docs: the module spec's Implementation status, `progress.md`.

**Decisions made here** (delegated; none marks an Open section Decided).
- **Settings are structs with `enabled`**, like `BloomSettings`, not the sketch's
  `Option<DofSettings>`: a toggle setting then maps to one field and the tuned values survive
  being switched off.
- **Depth of field is one half-resolution gather for every quality.** `gaussian`, `gather` and
  `bokeh` are 1, 2 and 3 rings of taps (9, 25 and 49 with the centre); `bokeh` also weighs a
  sample brighter than the centre up, so highlights keep a disc. The spec's tile-classified
  gather and sprite scatter for bright bokeh are not built: a pixel finds how far to gather
  from its own circle of confusion and a 16-tap probe for nearer, blurrier neighbours.
- **A sample counts where its own circle reaches** (scatter as gather). A sample behind the pixel
  blurs no further than the pixel does, so a blurred background does not spread over a sharp
  foreground; behind a blurred foreground it shows through, so the foreground's edge is soft on
  both sides.
- **Motion blur follows McGuire et al. 2012**: per-pixel blur vectors, the longest per 16 pixel
  tile, the longest of each tile's neighbours, then a gather along it weighted by depth order.
  The camera's and objects' shares of the motion have their own scales, the camera's found by
  reprojecting depth.
- **The shutter is an angle** on `MotionBlurSettings`. `angle_from_shutter` gives a physical
  camera's angle for a frame time; post does not know the frame time, so the caller sets it.
- **Flare is screen-space ghosts only**, read from the bloom chain's second level, which the
  flare and the dirt build even with bloom off. Sprite flares at light positions need the light
  list and wait for a consumer.
- **Lens dirt has a built-in mask** (fixed smudges) and `PostHandle::set_lens_dirt` for a game's
  own. A mask is one byte a texel, not an asset reference: post has no asset edge.
- **Grain is applied in the tonemap pass** on the display-linear image, scaled by
  `2·sqrt(l·(1−l))` of the luminance, so black and white take none, nothing clips and the mean
  holds. Its noise is an integer hash of the pixel and the frame, the same on the CPU.
- **Camera effects run on main and editor views only**, never on capture or shadow views.
- Rain on the lens and underwater distortion need environment's inputs and are not built.

**API.**
```rust
// euc_post::effects, re-exported at the crate root
pub enum DofQuality { Gaussian, Gather, Bokeh }       // key(), parse(), rings(), taps()
pub struct DofSettings { pub enabled: bool, pub quality: DofQuality, pub focus_distance_m: f32,
    pub camera: PhysicalCamera, pub max_coc: f32 }
impl DofSettings {
    pub fn coc_at_infinity(&self) -> f32;             // diameter, share of the view height
    pub fn coc(&self, distance_m: f32) -> f32;        // signed: negative in front of focus
}
pub struct MotionBlurSettings { pub enabled: bool, pub shutter_angle_deg: f32, pub max_blur: f32,
    pub samples: u32, pub camera_scale: f32, pub object_scale: f32 }
impl MotionBlurSettings {
    pub fn shutter_fraction(&self) -> f32;
    pub fn angle_from_shutter(shutter_s: f32, frame_s: f32) -> f32;
    pub fn blur_radius_px(&self, motion_px: f32, height_px: f32) -> f32;
}
pub struct LensSettings { pub chromatic_aberration: bool, pub chromatic_strength: f32,
    pub vignette: bool, pub vignette_intensity: f32, pub vignette_falloff: f32,
    pub grain: bool, pub grain_intensity: f32,
    pub flare: bool, pub flare_intensity: f32, pub flare_threshold: f32, pub flare_ghosts: u32,
    pub dirt: bool, pub dirt_intensity: f32 }
impl LensSettings {
    pub fn pass_needed(&self) -> bool;
    pub fn needs_blur(&self) -> bool;
    pub fn vignette_gain(&self, uv: [f32; 2]) -> f32;
    pub fn chromatic_red_uv(&self, uv: [f32; 2]) -> [f32; 2];
    pub fn ghost_uv(uv: [f32; 2], index: usize) -> [f32; 2];
}
pub fn grain_noise(x: u32, y: u32, frame: u32) -> f32;
pub fn apply_grain(color: [f32; 3], noise: f32, intensity: f32) -> [f32; 3];
pub fn default_lens_dirt(size: u32) -> Vec<u8>;

// euc_post
pub struct PostStack { /* … */ pub dof: DofSettings, pub motion_blur: MotionBlurSettings,
    pub lens: LensSettings }
impl PostStack { pub fn set_camera(&mut self, camera: PhysicalCamera); }
impl PostHandle {
    pub fn set_lens_dirt(&self, width: u32, height: u32, mask: Vec<u8>) -> Result<(), PostError>;
}
pub const DOF_COLOR: &str = "post.dof";
pub const MOTION_BLUR_COLOR: &str = "post.mblur";
pub const LENS_COLOR: &str = "post.lens";
```

**Steps.**
1. `effects.rs`: the settings, their defaults (all off) and the CPU references. The circle of
   confusion is the thin lens's: `f² / (N (s − f))` over the sensor height at infinity, times
   `(d − s) / d` at distance `d`, signed and capped at `max_coc`.
2. `PostStack`: the fields; `r.post.dof`, `r.post.dof_quality`, `r.post.mblur`, `r.post.grain`,
   `r.post.chromatic_aberration`, `r.post.vignette`, `r.post.lens_flare` and `r.post.lens_dirt`
   in `SETTINGS` and `apply_unchecked`; `enforce` turns off every toggle the rules forbid;
   `set_quality` picks the rings (Low one, Medium and High two, Ultra and up three with bokeh).
3. `PostParams` grows from 176 to 256 bytes (`dof`, `mblur`, `lens0`, `lens1`, `fx`); a switch
   that is off writes 0, which each shader reads as off.
4. Passes, after TAA or the upscale and before bloom, all at the output size except where said:
   - `post.dof.prefilter` (half size: the mean of four texels with the nearest one's circle of
     confusion in alpha), `post.dof.blur` (half size), `post.dof.composite`.
   - `post.mblur.velocity`, `post.mblur.tiles` and `post.mblur.neighbors` (a sixteenth of the
     size, rounded up), `post.mblur.gather`.
   - After the bloom composite: `post.lens` (chromatic aberration, flare, dirt, vignette).
   - The grain in `post.tonemap`, after the colour-vision filter and before the encoding.
   A pass and its textures exist only while its effect is on. `Stage::PostUpscale` stays the
   image before the camera effects; `Stage::PreGrade` is after them.
5. `post_get_stack` gains `dof`, `motion_blur` and `lens`.
6. Settings and docs.

**Tests.**
- `effects.rs`: `coc_follows_the_thin_lens`, `dof_quality_keys_and_taps`,
  `shutter_angle_sets_the_blur_length`, `vignette_darkens_toward_the_corners_only`,
  `chromatic_aberration_parts_red_and_blue_radially`, `ghosts_mirror_through_the_centre`,
  `grain_is_centred_changes_each_frame_and_never_clips`, `the_default_dirt_is_fixed_and_uneven`.
- `stack.rs`: `camera_effects_apply_by_key_and_are_off_by_default`,
  `profiles_turn_forbidden_camera_effects_off` (competitive and reduced motion).
- `tests/gpu.rs`, on whatever adapter is present, checking measured properties, not stored
  pictures:
  - `dof_blurs_what_is_out_of_focus_and_keeps_the_focus_plane` (stripes over a near box and a
    far wall; focus on either; off is the source texel for texel);
  - `dof_blur_follows_the_aperture_and_every_quality_blurs`;
  - `dof_spreads_a_blurred_foreground_but_not_a_sharp_one`;
  - `motion_blur_smears_along_the_motion_only` (edges across the motion stay as they were);
  - `motion_blur_follows_the_shutter_and_leaves_a_still_scene_alone` (a still scene is
    unchanged texel for texel);
  - `motion_blur_separates_the_cameras_motion_from_objects`;
  - `the_vignette_matches_its_cpu_reference`;
  - `chromatic_aberration_parts_red_and_blue_and_leaves_green`;
  - `flare_ghosts_mirror_a_bright_area_through_the_centre`;
  - `lens_dirt_lights_up_where_the_mask_is_marked`;
  - `grain_matches_its_cpu_reference_and_changes_every_frame`;
  - `camera_effects_add_passes_only_when_on` (and the competitive profile removes them).
- Every existing `euc_post` test passes unchanged, but for one line of
  `settings_apply_by_key`, which used `r.post.dof` as its example of a key post does not read
  and now uses `r.post.framegen`. `euc_settings`' `menu_lists_live_player_rows_and_draws_with_ui_widgets`
  used `r.post.grain` as its example of a row the engine does not read; it now expects grain in
  the menu and uses `r.post.upscaler` for the hidden and the greyed row.

**Settings.** `r.post.dof`, `r.post.dof_quality`, `r.post.mblur`, `r.post.grain`,
`r.post.chromatic_aberration`, `r.post.vignette`, `r.post.lens_flare` and `r.post.lens_dirt` get
`live: true`.

**Done when.**
- `cargo test -p euc_post --features tools`
- `cargo test -p euc_settings -p euc_renderer` (the session locks and the settings path)
- `cargo run -p xtask -- check-settings`
- `cargo run -p xtask -- ci`

**Review.**
- With every effect off, the graph has no `post.dof`, `post.mblur` or `post.lens` texture and
  the output is what it was: every earlier GPU test passes with its bounds unchanged.
- The competitive rules' hash is unchanged (`COMPETITIVE_RULES` is not edited).
- Each shader constant has its CPU twin in `effects.rs` (the ghost scales, the grain hash, the
  vignette curve).
- No budget row is added; the spec's "DOF cinematic (4K)" row has no bench yet.
- The grain's frame counter is the only state that changes a still image between frames, and
  reduced motion forbids it.

**Follow-ups (named, not in this WP).**
- Tile classification and sprite scatter for depth of field, and its 4K budget bench, when a
  cinematic consumer exists.
- Sprite lens flares from the light list; rain on the lens and underwater distortion from
  environment.
- An authored lens dirt texture through the asset pipeline (today a game hands the mask in).
- Sharpening stepping back under motion blur and depth of field is not built.

**Built (review).** As above: `effects.rs`, the passes in `feature.rs` through one `effect_pass`
helper, the four shader sources, and the eight settings. Measured on lavapipe at a 64 by 64
view. Depth of field: an 85 mm f/1.2 lens focused at 2 m leaves 0.030 of the contrast of
two-pixel stripes on a wall 20 m away and all of it on the focus plane (0.017 and all of it
the other way round); f/2.8 leaves 0.238 and f/8 0.996; one, two and three rings leave 0.064,
0.030 and 0.012, each keeping the mean within 0.013. A sharp bright box puts 0.011 of its
light two pixels into the blurred wall beside it; a blurred one puts 0.59 one pixel past its
edge and keeps 0.71 one pixel inside. Motion blur: a box moving 8 pixels a frame gets ramps of
about 8 pixels at a fully open shutter, with the edges across the motion unchanged to a
half-float step; the frame's total light rises 11% at 360 degrees and 4% at 180. The test
bounds are these with a margin.

Differences from the text and limits:
- The first wall pixel beside a sharp foreground takes 0.28 of the foreground's light, and the
  foreground's own edge pixel drops to 0.96: the two share a half-resolution texel's filter.
- A blurred foreground's spread stops about two pixels short of its circle of confusion at
  this size, where the probe reads a half-resolution texel that straddles the edge.
- Motion blur is not energy-conserving for a bright mover over a dark ground (the 11% above):
  a nearer tap is weighted by its own motion, as in the paper.
- Nothing was measured above 64 pixels or on real hardware, and no budget is checked.

Still open:
- Person check, done (Ollie, 2026-12-01): he looked at depth of field, motion blur and the
  lens effects on a Surface Pro (Intel Iris Xe, Windows) and wrote "Seems to work", with nine
  screenshots (`evidence/post07-ollie-2026-12-01/` in the project files, `01` to `09`). This
  is his visual approval of POST-07, and with it the test bounds above stand unchanged. No
  stored picture was approved as a golden.
- Person check (delegated, Decision Maker, 2026-12-02): Carried to VER-20 (reviews/done-sweep/batch34-ruling.md P2). Time `post.dof.*` at 4K on the reference GPU against the spec's 0.8 ms target
  (1.2 ms limit) for the cinematic tier, and `post.mblur.*`, which has no budget row yet.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 7 and Q2: the look approved by Ollie (#909); carry: the 4K timing to VER-20 (P2); record `reviews/done-sweep/POST-07-b34.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### POST-08 HDR output and wide-gamut grading

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | review |

**Goal.** The graded image can be sent to an HDR display, as scRGB on a float target or HDR10 on
a 10-bit one, with white at paper white and highlights up to the display's peak. The grade is
baked on the GPU, so a grade that changes every frame costs one compute dispatch; an authored
LUT can work on scene light in log space; and contrast and saturation can work in Rec. 2020.

**Read first.**
- Module spec: [Exposure and colour](../../modules/rendering/post-upscaling.md#exposure-and-colour),
  `HdrOutput` and `ColorGrade` in the API sketch, What to build's grade and output items, task
  slicing step 10.
- `euc_post/src/color.rs` (`ColorGrade`, `grade_with_gains`, `bake_lut`, `CubeLut`, the
  tonemappers), `feature.rs` (`prepare`'s LUT upload, `params_bytes`, the tonemap pass),
  `shaders.rs` (`TONEMAP_WGSL`), `stack.rs` (`PAPER_WHITE`).
- `euc_renderer`: `RendererDesc::output_format`, `Renderer::paper_white_nits`, the graph's
  `import_texture` and `TextureWrite::Storage`.

**Change.**
- New `euc_post/src/output.rs`: `OutputMode`, `HdrOutput`, the PQ curve, the primaries matrices.
- `color.rs`: `WorkingSpace`, `LutSpace`, two fields on `ColorGrade`, `fit_rec709`, the grade's
  GPU parameters.
- `shaders.rs`: `LUT_BAKE_WGSL`; the output transform and `pq_encode` in the tonemap pass; one
  `vec4` on `PostParams`.
- `feature.rs`: the bake pipeline and pass, the authored LUT as a 3D texture, the LUT as an
  imported graph texture, the output encoding per target format.
- `stack.rs`: `PostStack::output`; `r.post.hdr_mode`, `r.post.hdr_peak_nits` and
  `r.post.paper_white`.
- `agent_surface.rs`: `post_get_stack` reports the output.
- `post-upscaling.settings.ron`: `r.post.hdr_mode` and `r.post.hdr_peak_nits` go live.
- Docs: the module spec's Implementation status, `progress.md`.

**Decisions made here** (delegated; none marks an Open section Decided).
- **The mode follows the target.** HDR10 needs an `Rgb10a2Unorm` output and scRGB a float one;
  asking for a mode the target cannot carry gives SDR, unchanged. Post never picks the target's
  format: the client that owns the swapchain does.
- **HDR is the SDR picture with its highlights expanded.** The grade and tonemapper still make a
  display-linear image in 0..1. For HDR that image sits at paper white and is multiplied by
  `1 + (headroom − 1)·m⁴` of its largest channel `m`, with `headroom` the peak over paper
  white. So the dark and middle of the image are the SDR image exactly (middle grey moves by
  under half a percent at a headroom of five), SDR white reaches the peak, hue holds, and "the
  grade is the same in every mode" stays true. The spec's separate display-referred tone curve
  is not built: none of the three tonemappers has an HDR form, and a second curve would make
  the HDR and SDR pictures diverge in the midtones.
- **The picture's gamut stays Rec. 709**, inside the Rec. 2020 container for HDR10. A
  wide-gamut display transform needs a tonemapper that works in the wider space.
- **The peak** is `r.post.hdr_peak_nits`, or the display's when that is 0. The RHI does not
  report a display's HDR range yet, so `HdrOutput::display_peak_nits` is 1000 until whoever
  owns the swapchain sets it.
- **The LUT is baked only on the GPU.** `bake_lut` stays as the CPU reference and the test
  oracle. The bake is a graph pass that writes the LUT as an imported texture, so the graph
  orders it before the tonemap pass and culls nothing.
- **A log LUT is log in, log out** over the grade's own shaper (−10 to +6.5 stops around middle
  grey), applied before the tonemapper; a display LUT stays as it was, after it. The `.cube`
  file does not say which it is, so `ColorGrade::lut_space` does.
- **The wide working space is Rec. 2020**, not ACEScg: same white point as the scene and the
  HDR10 container, so greys stay grey with no adaptation. Coming back, a colour outside
  Rec. 709 is drawn to the gamut's edge along its own hue (`fit_rec709`) instead of each
  channel clipping. The default stays Rec. 709, so every existing picture is unchanged.

**API.**
```rust
// euc_post::output
pub enum OutputMode { Sdr, Hdr10Pq, ScRgb }           // key(), parse(), fits(Format)
pub struct HdrOutput { pub mode: OutputMode, pub peak_nits: f32, pub paper_white_nits: f32,
    pub display_peak_nits: f32 }
impl HdrOutput {
    pub fn mode_for(&self, format: Format) -> OutputMode;
    pub fn peak(&self) -> f32;
    pub fn paper_white(&self) -> f32;
    pub fn headroom(&self) -> f32;
    pub fn expand(&self, c: [f32; 3]) -> [f32; 3];
    pub fn nits(&self, c: [f32; 3]) -> [f32; 3];
    pub fn encode(&self, mode: OutputMode, c: [f32; 3]) -> [f32; 3];
}
pub fn pq_encode(nits: f32) -> f32;
pub fn pq_decode(signal: f32) -> f32;
pub const REC709_TO_REC2020: [[f32; 3]; 3];
pub const REC2020_TO_REC709: [[f32; 3]; 3];

// euc_post::color
pub enum WorkingSpace { Rec709, Rec2020 }
pub enum LutSpace { Display, Log }
pub struct ColorGrade { /* … */ pub lut_space: LutSpace, pub working_space: WorkingSpace }
pub fn fit_rec709(c: [f32; 3]) -> [f32; 3];

// euc_post
pub struct PostStack { /* … */ pub output: HdrOutput }
pub const GRADE_LUT: &str = "post.grade_lut";
```

**Steps.**
1. `output.rs` with the CPU reference of the output transform.
2. `ColorGrade`: the two fields (defaults keep today's behaviour), the log LUT before the
   tonemapper, the wide space around contrast and saturation with `fit_rec709` on the way back.
3. `LUT_BAKE_WGSL`: `grade_color` in WGSL, one compute dispatch of `ceil(n / 4)³` groups into a
   3D `Rgba16Float` storage texture; the authored LUT is a 3D texture sampled between texel
   centres. `ColorGrade::gpu_params` fills its uniform.
4. `PostFeature`: when the grade or the LUT size changes, `prepare` readies the textures and
   parameters and the first view built adds `post.lut_bake`; the tonemap pass reads the LUT
   through the graph. `PostStats::lut_bakes` counts bakes as before.
5. The tonemap pass's encoding becomes a code: linear, sRGB, scRGB or HDR10, from the output's
   format and `HdrOutput::mode_for`.
6. Settings, `post_get_stack`, docs.

**Tests.**
- `output.rs`: `pq_matches_the_standards_reference_points_and_round_trips`,
  `the_primaries_matrices_keep_white_and_invert_each_other`,
  `modes_parse_and_fall_back_to_sdr_on_a_target_that_cannot_carry_them`,
  `the_expansion_keeps_the_middle_and_reaches_the_peak`, `each_mode_encodes_for_its_target`.
- `color.rs`: `a_log_lut_works_on_scene_light_before_the_tonemapper` (one stop up in a log LUT is
  twice the exposure), `the_wide_working_space_clips_saturated_colours_later`,
  `fit_rec709_holds_luminance_and_leaves_colours_in_gamut_alone`, `gpu_params_carry_the_grade`.
- `stack.rs`: `hdr_output_settings_apply_by_key`.
- `tests/gpu.rs`:
  - `the_gpu_bake_matches_the_cpu_grade`: six grades (each tonemapper, white balance, lift,
    gamma and gain, a display LUT, a log LUT, the wide space) over swatches of four hues,
    against the CPU bake of the same table, within 0.01 in sRGB;
  - `the_lut_is_baked_only_when_the_grade_changes`;
  - `scrgb_output_puts_white_at_paper_white_and_highlights_at_the_peak` (a float target);
  - `hdr10_output_is_rec2020_with_the_pq_curve` (a 10-bit target, its texels unpacked in the
    test);
  - `hdr_asked_for_on_an_sdr_target_changes_nothing` (texel for texel), with the settings path.
- Every earlier test passes unchanged, the grade test against the direct CPU grade included.

**Settings.** `r.post.hdr_mode` and `r.post.hdr_peak_nits` get `live: true`
(`r.post.paper_white` already is; post now reads it too).

**Done when.**
- `cargo test -p euc_post --features tools`
- `cargo run -p xtask -- check-settings`
- `cargo run -p xtask -- ci`

**Review.**
- With the defaults (SDR, Rec. 709, a display LUT) the output is what it was.
- The WGSL grade and the Rust grade are the same formulas, constant for constant.
- The bake runs only when the grade or the size changes, never every frame for a steady grade.
- No budget row changes: the spec's LUT bake figure (0.05 ms) has no bench yet.

**Follow-ups (named, not in this WP).**
- The UI on an HDR10 target: the renderer gives the UI a paper white only on a float output,
  so the UI would be drawn un-encoded over a PQ image. Until the UI composite encodes for PQ, a
  game should use scRGB.
- The display's reported peak and primaries from the swapchain (the spec's interface request
  to the RHI); `min_nits` and `display_primaries` on `HdrOutput`.
- A wide-gamut display transform and tonemapper, and the spec's `GradeCurves`.
- An HDR calibration page in player settings reads `HdrOutput`; nothing here draws one.

**Built (review).** As above. The tonemap pass and the CPU reference agree on a float target
within 0.03 plus 6% of the value across swatches from deep shadow to four stops over middle
grey, and on a 10-bit target within 0.02 of the PQ signal; the brightest swatches reach between
5 and 12.5 in scRGB (paper white is 2.5) and a PQ signal near the 1000 nit peak's 0.752. The
GPU bake is within 0.01 (sRGB) of the CPU bake of the same table for all six grades.

Differences from the text and limits:
- Everything under "Decisions made here"; in particular HDR is highlight expansion of the SDR
  picture, not a separate tone curve, and the gamut is Rec. 709.
- The LUT is still one for the feature, shared by every view; a grade per view is POST-09's.
- Run on lavapipe only. No HDR display has shown this output.

Still open:
- Person check: look at scRGB and HDR10 output on a real HDR display against the SDR picture,
  and confirm the highlight expansion (its power of 4) or ask for a display-referred curve.
- Person check (delegated, Decision Maker, 2026-11-20): the bounds of the HDR tests: met, euc_post/tests/gpu.rs:2069 to :2165 at be3f0f3a (scRGB within 0.03 + 6%, HDR10 within 0.02 of the PQ signal, the bake within 0.01 sRGB); each bound fails a wrong paper white, peak, curve, matrix or expansion (reviews/done-sweep/batch8-ruling-b.md B8). A change to the expansion re-opens it; loosening needs a person.

### POST-09 Post volumes and cinematic overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POST-07, POST-08 | review |

**Goal.** The look changes with where the camera is and which camera it is: post volumes blend
their settings in as a camera enters them, and a camera carries its own overrides (a
cinematic's lens and grade). Each view gets its own stack, parameters and grading LUT, and the
profile's rules have the last word.

**Read first.**
- Module spec: `PostVolume` and the `PostStack` comment in the API sketch ("blended from
  defaults, post volumes and camera overrides"), [Exposure and colour](../../modules/rendering/post-upscaling.md#exposure-and-colour)
  (volumes blend the grade by baking a new LUT), What to build's volume item, task slicing
  step 8.
- `euc_post/src/feature.rs` as POST-08 left it (`ViewState`, `params_bytes`, `prepare`'s LUT
  readiness, `build`), `stack.rs` (`enforce`), `effects.rs`, `color.rs`.
- POST-07's and POST-08's Built paragraphs.

**Change.**
- New `euc_post/src/volume.rs`: `VolumeShape`, `PostOverrides`, `PostVolume`, `blend_volumes`.
- `feature.rs`: the parameters buffer, the grading LUT, its bake parameters and the authored
  LUT texture move from the feature to each view; `build` blends the view's stack;
  `PostHandle::set_volumes`, `volumes`, `set_view_overrides`, `view_stack`.
- `tests/gpu.rs`: the tests below.
- Docs: the module spec's Implementation status, `progress.md`.

**Decisions made here** (delegated; none marks an Open section Decided).
- **Volumes are plain data handed to the feature**, not ECS components. `euc_post` has no ECS
  edge; whoever owns volumes (entities in a level, a cinematic track, the world editor) gathers
  them and calls `PostHandle::set_volumes`. The spec's `#[derive(Component)]` on `PostVolume`
  and `PostStack` waits for a crate that may hold both.
- **A view's stack is base, then volumes, then the camera, then the rules.** Volumes apply in
  rising priority (ties in list order), each at its weight over the result so far; the view's
  own overrides apply at full weight; `PostStack::enforce` runs last, so neither a volume nor a
  camera can turn on what a game mode forbids or leave a ruled range.
- **Weight is distance outside the shape over the blend distance**, 1 inside. The spec's sketch
  does not say which side the blend is on; outside keeps the authored shape as the region where
  the look is fully the volume's.
- **`PostOverrides` is a struct of options** over the settings a look is made of (exposure
  compensation and a fixed exposure, bloom, the grade and its LUT, sharpening, depth of field,
  motion blur, vignette, chromatic aberration, grain). It does not reach the settings that
  shape the frame (TAA, render scale, the output mode, accessibility filters, the profile):
  those are the player's and the game mode's.
- **An effect that is off blends in from nothing**: a vignette, grain, chromatic aberration and
  a LUT fade in by strength; depth of field by its largest circle of confusion; motion blur by
  its shutter angle. What has no in-between (the tonemapper, a fixed exposure, one authored LUT
  for another) switches at half weight.
- **Each view owns its parameters and its LUT.** Two cameras in one frame can be in different
  volumes. A 33-texel LUT is 0.3 MB, a 65-texel one 2.2 MB, a view. While a camera crosses a
  blend region its grade changes every frame and its LUT is baked every frame, by POST-08's
  one compute pass; a steady view bakes nothing.
- **Only main and editor views blend volumes.** Captures and probes draw with the base stack,
  so a reflection does not take the look of the room its probe sits in.

**API.**
```rust
// euc_post::volume, re-exported at the crate root
pub enum VolumeShape {
    Sphere { center: WorldPos, radius_m: f32 },
    Box { center: WorldPos, half_extents: Vec3, rotation: Quat },
}
impl VolumeShape { pub fn distance(&self, position: WorldPos) -> f32; }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostOverrides {
    pub exposure_compensation_ev: Option<f32>, pub exposure_ev100: Option<f32>,
    pub bloom_intensity: Option<f32>, pub bloom_threshold: Option<f32>,
    pub white_balance_k: Option<f32>, pub tint: Option<f32>,
    pub saturation: Option<f32>, pub contrast: Option<f32>,
    pub lift: Option<[f32; 4]>, pub gamma: Option<[f32; 4]>, pub gain: Option<[f32; 4]>,
    pub lut: Option<(Arc<CubeLut>, LutSpace)>, pub lut_weight: Option<f32>,
    pub tonemapper: Option<Tonemapper>, pub sharpen: Option<f32>,
    pub dof_enabled: Option<bool>, pub dof_focus_distance_m: Option<f32>,
    pub dof_aperture_f: Option<f32>,
    pub motion_blur_enabled: Option<bool>, pub shutter_angle_deg: Option<f32>,
    pub vignette_intensity: Option<f32>, pub chromatic_strength: Option<f32>,
    pub grain_intensity: Option<f32>,
}
impl PostOverrides {
    pub fn is_empty(&self) -> bool;
    pub fn apply(&self, stack: &mut PostStack, weight: f32);
}

pub struct PostVolume { pub shape: VolumeShape, pub priority: i16, pub blend_distance_m: f32,
    pub overrides: PostOverrides, pub unbounded: bool }
impl PostVolume {
    pub fn new(shape: VolumeShape, overrides: PostOverrides) -> Self;
    pub fn weight(&self, position: WorldPos) -> f32;
}
pub fn blend_volumes(base: &PostStack, volumes: &[PostVolume], position: WorldPos,
    camera: Option<&PostOverrides>) -> PostStack;

impl PostHandle {
    pub fn set_volumes(&self, volumes: Vec<PostVolume>);
    pub fn volumes(&self) -> Vec<PostVolume>;
    pub fn set_view_overrides(&self, view: ViewId, overrides: Option<PostOverrides>);
    pub fn view_stack(&self, view: ViewId) -> Option<PostStack>;
}
```

**Steps.**
1. `volume.rs`: the shapes' distance (a box in its own frame, so any rotation), the weight, the
   override blend rules above, and `blend_volumes`.
2. `ViewState` gains the view's `PostParams` buffer, `GradeParams` buffer, grading LUT with the
   grade it holds, and authored LUT texture; the feature keeps none of them. `ready_lut` is
   POST-08's readiness step for one view.
3. `build`: blend the view's stack (skipped when there are no volumes and no overrides for the
   view), ready its LUT, write its parameters, record the stack for `view_stack`, and build the
   passes from that stack. The render-scale and jitter hooks keep reading the base stack.
4. The handle's four methods.

**Tests.**
- `volume.rs`: `shapes_measure_the_distance_outside` (sphere, box, a turned box, far from the
  origin), `weight_is_one_inside_and_falls_over_the_blend_distance`,
  `numbers_blend_by_the_weight_and_no_volume_is_the_base`, `higher_priority_has_the_last_word`,
  `effects_fade_in_from_nothing`, `what_cannot_blend_switches_at_half_weight`,
  `a_lut_fades_in_and_another_lut_switches`,
  `a_cameras_overrides_come_last_and_the_profile_has_the_final_say`.
- `tests/gpu.rs`:
  - `a_volume_blends_in_as_the_camera_enters_it` (the spec's blending gate: the colour drains
    with the weight, the LUT is baked only when the weight changes, leaving restores the base);
  - `two_views_in_one_frame_keep_their_own_stacks` (one inside a volume, one outside, one LUT
    each; a camera's overrides reach its view only and clear again);
  - `a_volume_cannot_turn_on_what_the_profile_forbids` (no effect passes in the competitive
    profile; the same volume adds them in single player).
- Every earlier test passes unchanged.

**Settings.** None.

**Done when.**
- `cargo test -p euc_post --features tools`
- `cargo run -p xtask -- ci`

**Review.**
- With no volumes and no overrides a view's stack is the base stack, cloned, and the output is
  what it was: every earlier GPU test passes with its bounds unchanged.
- `enforce` runs after the last override in `blend_volumes`, and nothing applies overrides
  outside it.
- The competitive rules' hash covers the rules, not the volumes; a volume cannot change it.
- A view that is no longer drawn keeps its state (as its exposure buffer always did); nothing
  frees a view's LUT.

**Follow-ups (named, not in this WP).**
- `PostVolume` and a camera's overrides as components, gathered by an ECS system (the spec's
  shape), and volumes found through world partition's spatial index (WPART-12) once levels
  hold thousands.
- Freeing a view's state when the renderer drops the view.
- `post_set_stack` and a volumes tool on the agent surface.
- Blending two authored LUTs (today the second takes over at half weight).

**Built (review).** As above. On lavapipe a camera half way through a volume's blend distance
shows the colour half drained, with its stack's saturation at 0.5 to four decimal places; a
still camera, or one moving where no volume's weight changes, bakes nothing; two views in one
frame hold one LUT each and are not baked again.

Differences from the text and limits:
- Everything under "Decisions made here"; in particular volumes are a list on the handle, not
  components.
- Blending costs a clone of the stack a view a frame, and a sort of the volumes that reach the
  camera; every volume is weighed for every main view. That is fine for tens of volumes and is
  why the spatial index is a follow-up.
- Exposure adapts per view as before; a volume's fixed exposure switches at half weight and
  auto exposure then adapts from there.

Provisional on: POST-07 and POST-08 (while they are at `review`).

Still open:
- Person check: walk a camera through a blend region on a real GPU and look for banding or
  popping where a tonemapper or a second LUT switches at half weight.

### POST-10 ML upscaler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | POST-06, BEH-15 | blocked: decision (a person approves the ML upscaler under D13, and BEH-15's euc_inference) |

**Ruling (delegated, Decision Maker, 2026-12-19, `reviews/p5-xl-rendering-ruling.md`).**
Blocked until a person approves the ML upscaler as a shipped feature (D13: only through
`euc_inference`, off in deterministic and competitive modes) and BEH-15 builds `euc_inference`.
When it is unblocked, split it before starting:
- the dataset tool (16x supersampled captures of engine-rendered scenes only, with provenance);
- the `euc_inference` integration behind `Upscaler` (name `ml`);
- evaluation on POST-34's scenes against the spec's 0.06 bound at 50%.
Training stays outside the engine.

**Scope.** `euc_post_ml`: dataset tool, inference through `euc_inference`, evaluation. Training is
outside the engine.

**Spec.** Task slicing step 12.

### POST-11 Frame generation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | POST-06, RHI-07 | blocked: trigger (a game asks for frame generation; vendor generators wait on POST-20) |

**Ruling (delegated, Decision Maker, 2026-12-19, `reviews/p5-xl-rendering-ruling.md`).**
Deferred until a game records a need for frame generation, or the flagship 4K/60 target misses
at 50% render scale on reference hardware. When it is unblocked, expand it into:
(a) the `FrameGenerator` trait, a UI-less scene buffer with the HUD composited on generated
    frames, and `added_latency_ms` through the kernel's latency markers (a person reviews the
    markers);
(b) the FSR 3 frame generation port (MIT: record the release, commit and `ported.ron` notice),
    with interpolation quality tested offline against the rendered middle pose, and pacing and
    latency as a person's run on a display.
Vendor generators stay under POST-20. Competitive stays forbidden (POST-D3).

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
| P3a | S | — | done |

**Scope.** The `post_*` tools live in `euc_engine_mcp/src/post.rs` today. Move them into `euc_post`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_post --features tools`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B6, with the Done when line added; record `reviews/done-sweep/POST-13.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### POST-14 TAA thin features and disocclusion at native resolution

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | POST-03 | done |

**Scope.** Run TAAU's nearer-surface rule, thin-feature lock and motion-divergence release at
native resolution too, with one pipeline. Add the spec's temporal-stability test (still camera,
per-pixel luminance spread after 30 frames) on the thin-wires scene. End locks where the reactive
mask is set, with a reactive-mask rig. Re-check the moving-wire scene at native, which regressed
slightly when the gates were removed in a probe (FLIP 0.0071 to 0.0083, ghost 0.45% to 0.54%).
The probe measured native thin wires at 0.0285 to 0.0155 FLIP (flicker 0.0066 to 0.0008) and the
pan at 0.0246 to 0.0205, with the existing native TAA tests still passing.

**Spec.** TAAU details; Testing.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_post`; `cargo run -p xtask -- ci`.

**Built.** One `fs_taa` entry point for both paths; only the reconstruction filter depends on
render scale. The lock history is kept at native too, and the reactive mask ends locks and sets
none. Native thin wires 0.0157 FLIP and 0.00067 flicker, pan 0.0207, moving wire 0.0070 with
0.54% ghosted pixels, all on lavapipe; the temporal-stability test, a reactive-mask rig and the
native moving-wire and pan checks are in `tests/gpu.rs`.

Still open:
- Person check (delegated, Decision Maker, 2026-11-22): approved (`reviews/done-sweep/post03-ruling.md`, POST-14).
  Bounds at `gpu.rs`:1545 to :1551 are the lavapipe measurements plus 27 to 34%, and the ghost
  bound is the spec's 0.01. Loosening any needs a person.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/post03-ruling.md`, POST-14 (class C), with its bounds confirmed by the delegate, the Done when and Person check lines added, and POST-17 filed; record `reviews/done-sweep/POST-14.md`, on `main` f4e6484d (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the engine tree is unchanged since 24a8b6ca). Every dependency is `done`.

### POST-16 Flash limiter: a rise limit per unit of time and a flash count

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | POST-02 | done |

**Goal.** Ollie asked for the flash limiter to be tightened after the POST-02 packet showed its
per-frame limit let a 3 Hz flash through undimmed at 240 fps and five flashes a second through at
60 fps. The limit must hold at every frame rate against the Harding and ITU-R BT.1702 frequency
limit as the packet states it.

**Change.** `FlashLimiter::step(mean, dt)` and `cs_exposure`:
- the rise limit is `FLASH_MAX_RISE` (10%) per sixtieth of a second (`FLASH_RISE_REFERENCE_HZ`),
  `1.1^(60 × dt)` a frame with `dt` capped at `FLASH_MAX_STEP_S` (0.1 s), and never more than 10%
  in one frame, so below 60 fps nothing is looser than before (review F6); a `dt` of 0 or less
  allows no rise on both paths (F3);
- a rise or fall of at least `FLASH_MIN_CHANGE` (12.5%, 20 over 160 cd/m²) since the last turning
  point counts as a change; when five changes fall in the last `FLASH_WINDOW_S` (1 s), a rise is
  held under a change, so at most `FLASH_MAX_PER_WINDOW` (3) flashes a second pass;
- a reset skips the rate limit for one frame but keeps the count; the GPU counts on its own
  clock (`flash_clock`), which only moves forward, so a view clock that goes back keeps the count
  (F4);
- the view's exposure state grows from 32 to 80 bytes (`EXPOSURE_BYTES`) for the count, and
  `ExposureReadout` gains `flash_gain` and `flash_mean`; `params.access.w` carries
  `FLASH_MIN_CHANGE`.

**Tests.** `the_rise_limit_is_the_same_at_every_frame_rate`, `no_more_than_three_flashes_a_second_pass`,
`cutting_back_and_forth_still_counts_flashes`, `a_frame_at_the_same_time_allows_no_rise`,
`the_gpu_limiter_uses_the_same_numbers` (`access.rs`); `the_gpu_flash_limiter_holds_at_every_frame_rate`,
`the_gpu_flash_limiter_allows_no_rise_without_time`, `the_gpu_flash_count_survives_time_going_back_and_cuts`,
`the_gpu_flash_limiter_is_never_looser_than_ten_percent_a_frame` (`tests/gpu.rs`). Review:
`reviews/post16-pr557-review.md`.

**Review.** Module rule 3: the new numbers (10% per sixtieth of a second, 12.5%, three a second)
are proposed, not approved. A person approves them with POST-02's review of the packet, and rules
on whether the 10%-a-frame floor below 60 fps stays (F6). The thresholds are measured before the
tonemapper (F10), which the packet asks the reviewer about.
Local flashes, red flashes, falls, metering weights and absolute cd/m² are unchanged and still in
the packet's "What it does not do".

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08):
`reviews/done-sweep/post02-q7-post16-ruling.md` part 2. Its numbers were approved by Ollie's acceptance of the packet's limits as written
(POST-02, cmsg_01LTfZgig7JEGHXLqUk7Vi14VwUJE3Y7E7oCd6sQfqfsEd): 10% per sixtieth of a second, never more than 10% a frame (the floor below 60 fps
stays, F6), and at most three flashes a second counted from changes of 12.5% or more; F10 stays a
packet question. Built in 284758fd and c1af2c99 against `reviews/post16-pr557-review.md` (F3, F4
and F6 met; F5 fails closed since F3); tests on the full ci at 356e91b5
(`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", GPU tests on llvmpipe). The analyser run is
VER-23's (POST-02).

### POST-15 Post's profile rules below `euc_post`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Scope (as filed).** `euc_settings`' session locks read `euc_post::PostProfileRules` (post's
competitive profile rules), so every client links `euc_post`, including a 2D client built
without the `world` feature, which otherwise has no use for it. Move `PostProfileRules` and the
profile rules' types, which are pure data, below `euc_post` (or behind a gated edge), so
`euc_settings` no longer links `euc_post` and a no-world client can drop it. The rules hash and
the competitive floor do not change. Off the P3b → P4 gate. Filed from the KERN-16 review's
out-of-scope finding (`reviews/kern16-pr242-review.md`, sections 4 and the recheck) by the done
ruling (`reviews/done-sweep/layer0-ruling.md` S4).

**Goal.** A client built without the `world` feature links no `euc_post`, and nothing keeps it
from staying that way; post's profile rules, their hash and the competitive floor are unchanged.

**Read first.** KERN-19 in the runtime-kernel build spec (built after this package was filed);
`euc_settings/Cargo.toml` (the `post` feature) and `src/locks.rs`
(`SessionLocks::from_post_rules`); `euc_client/Cargo.toml` (`world` turns on
`euc_settings/post`); `xtask/src/server.rs` (the client's `LEAN` row); `euc_post/src/profile.rs`.

**What is already true** (found when this package was expanded, on `main` at `d1a5d3e`).
KERN-19 took the outline's second option, the gated edge: `euc_settings` depends on `euc_post`
only through its `post` feature, which gates `SessionLocks::from_post_rules` alone, and only
`euc_client`'s `world` feature turns it on. `cargo tree -p euc_client --no-default-features -e
normal -i euc_post` finds no path, `cargo tree -p euc_settings -e normal -i euc_post` finds none
either, and `xtask check-server` fails the build if one comes back, because the client's `LEAN`
row lists `euc_post`. So the goal holds today.

**Change.** None to code. This package records that the goal is met and why the first option
(moving the types below `euc_post`) is not taken:
- **Nothing would link less.** Every client that turns `post` on draws a 3D world and links
  `euc_post` for `PostFeature` anyway; a 2D client links neither. No server or tool reads the
  profile rules without post.
- **The rules belong with what enforces them.** Post enforces its rules in one place,
  `PostProfileRules::check` (`profile.rs`), and the build spec's module rule 2 has post enforce
  competitive rules in code. Moving the data to a lower crate would split the rule's type from its
  enforcement and add a crate or a layer edge (`layers.ron` is protected) for no gain.
- **When to revisit.** If a server, a matchmaker or a lean client ever needs the rules or their
  hash without post (to compare a client's profile hash, say), move the types then, into a
  crate both sides can link, and leave a re-export in `euc_post` so the API stays.

**API.** Unchanged.

**Steps.** 1. Confirm the gated edge with `cargo tree` and `check-server` (above). 2. Record
the finding here and in the post-upscaling spec's Implementation status.

**Tests.** None new: `check-server`'s `LEAN` row is the test that keeps `euc_post` out of a
no-world client, and `euc_settings`' lock tests (with `--features post`) cover the rules as locks.

**Settings.** None.

**Done when.** `cargo run -p xtask -- check-server`; `cargo run -p xtask -- check-plan`.

**Review.** The `LEAN` row still lists `euc_post`; `euc_settings`' only use of `euc_post` is
behind `post`; the competitive profile's hash is unchanged (no code changed).

**Built (review).** No code change: KERN-19 (done) already delivered the outline's gated-edge
option, checked here with `cargo tree` on `main` at `d1a5d3e` and by `check-server`.

Provisional on: nothing.

Still open:
- Moving the rules into a crate below post, if a consumer without post appears (see "When to
  revisit").

Person check:
- Agree that the gated edge meets the filing's goal and that the types stay in `euc_post`, and
  mark this done; or say which consumer needs the types without post, and the move becomes a
  new package.
- The board was not updated; the `eucalyptus` MCP server did not connect.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-a.md` "POST-15: MARK"; record `reviews/done-sweep/POST-15.md`.
Person checks made (delegated): (architect) the gated edge meets the filing's goal and the types stay in `euc_post`; the "When to revisit" trigger stays Still open.

### POST-17 GPU memory rows for TAA history and the lock

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | POST-14 | done |

**Goal.** Off the P3b → P4 gate. Filed by the POST-14 done ruling (`reviews/done-sweep/post03-ruling.md`, POST-14). When post's
memory budget is set, add GPU memory rows to the module spec's Performance budgets for the TAA
history (`post.taa`, `post.taa_depth`) and the thin-feature lock (`post.taa_lock`, Rgba16Float,
66 MB at a 4K output, kept for every TAA view since POST-14). Optional: a low-tier setting that
skips the lock at native resolution, declared in `post-upscaling.settings.ron`.

**Tests.** The budget rows are enforced or measured as the budgets check requires; with the
optional setting on, a native TAA view creates no `post.taa_lock`.

**Built (review).** Planned in the batch 6b plan ruling (`plans/p4m-batch6-plan.md`, 6b-1).
- `euc_renderer`: `ResourcePool::history_bytes`, each history name's bytes over both halves and
  every view, from `GraphTextureDesc::bytes` (the RHI's size).
- `euc_post`: `taa_history_bytes(output, lock)`; the setting `r.post.taa_lock_native`
  (`TAA_LOCK_NATIVE`, `TaaSettings::lock_native`), declared in `post-upscaling.settings.ron`
  with Low off and the other presets on, and set by `PostStack::set_quality`. Off, a view whose
  render size equals its output makes no lock pair and draws with `fs_taa_nolock` (two
  targets, the zero dummy as the previous lock). A lock pair whose previous half is not yet
  valid binds the dummy and no longer drops the colour history with it.
- Spec Performance budgets: rows for each pair at a 4K output and the three at 1080p. They are
  measured by a test, not a `bench_*`, so `budgets-sync` lists them and needs no baseline file.
- Tests: `tests/gpu.rs` `taa_history_memory_matches_its_budget_and_the_lock_can_be_left_out`
  (the pool equals `taa_history_bytes`, no lock pair at native with the setting off, the lock
  kept at a scale of 0.5); `stack::tests::the_taa_lock_setting_and_its_memory` (the key, the
  presets, and the sizes: 132.7, 66.4 and 132.7 MB at 4K, 33.2, 16.6 and 33.2 MB at 1080p).
- Found: the three pairs come to 332 MB at a 4K output, over the 240 MB hard limit for all of
  post's GPU memory. Filed as POST-22; the limit is unchanged. The four rows record measured
  allocations held to POST-22, not budgets that fit the 240 MB row (PR 710 review S5).
- The PR 710 review's S8: history pairs were freed only on a cut or resize, so turning the
  setting off live freed nothing. `ResourcePool::end_frame` now frees a pair no pass asked for
  within its 8-frame grace. Test `a_live_taa_toggle_frees_its_history` (the lock pair gone 10
  frames after the setting goes off, made again when it comes back, every TAA pair gone 10
  frames after TAA goes off).

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): met, `reviews/done-sweep/batch25-ruling.md` P8. Approve the four TAA memory rows in the module spec's Performance budgets (new
  thresholds), as measured allocations held to POST-22.
- Not tested (PR 710 review N7): the dummy-lock branch for a lock pair made this frame; under
  DRS with the setting off, the lock is made and dropped as the scale crosses 1.0.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md) (Performance budgets).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #17, with the person check on the four TAA rows met (delegated, P8); POST-22 owns the gap to 240 MB; record `reviews/done-sweep/POST-17.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### POST-18 Dynamic resolution without reallocation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | POST-05 | done |

**Goal.** Invariant 4: a dynamic-resolution scale change allocates nothing. Today (POST-05) each
1/32 step takes graph textures of the new size from the pool, rebuilds the fog and cloud views,
and restarts every render-size history (lighting's denoiser, culling's HZB, fog, clouds). Here a
view's render-size targets are allocated once at the largest size its scale can take (its
*allocation size*), the frame draws into the top-left rectangle of the current render size, and
every render-size history survives a step, read back through the previous frame's rectangle. A
scripted sweep through every scale step creates no texture or buffer after the first pass, and
a frame drawn at a given scale is the same whether the scale was reached by the sweep or set
directly.

**Read first.**
- Module spec: [Dynamic resolution](../../modules/rendering/post-upscaling.md#dynamic-resolution)
  ("render targets are allocated at max size; scale changes only viewport"), invariant 4.
- Renderer spec: `View` (`viewport: Viewport`, a pixel rect within the target and render scale),
  the render graph and transient pool.
- POST-05's Built notes and decision "Render targets are reallocated on a size change"; POST-06
  (`Upscaler`, `UpscaleInputs::render_size`).
- `euc_renderer`: `View`, `ViewUniforms`, `VIEW_WGSL`, `Renderer::render` (render scale,
  previous cameras), `graph.rs` (`GraphTextureDesc`, `ResourcePool`, history pairs,
  `PassContext::begin_render_pass`), `visbuffer.rs` (tile counts), `deferred.rs`.
- Every feature that creates or samples a render-size texture: `euc_lighting` (`feature.rs`,
  `denoise.rs`, `reflections.rs`, the SSGI, SSR and temporal shaders, the cluster grid),
  `euc_geometry` (`culling.rs` HZB, `meshlet.rs`, `impostor.rs`), `euc_env_render` (fog grid and
  history, cloud views and history), `euc_vfx` (particle collision, smoke), `euc_materials`
  (decals, forward scene depth, post-material depth), `euc_post` (histogram, TAA before a
  spatial plugin, bilinear upscale, depth of field and motion blur depth reads).

**What each feature assumed** (found when this WP was expanded).
- **The graph and pool.** Textures, alias slots and history pairs are keyed by their desc, so a
  new size is a new texture; a history pair whose desc changes is destroyed and restarts.
  Render passes take wgpu's default viewport, the whole attachment.
- **Shaders.** Nearly every render-size read is a `textureLoad` at pixel coordinates from
  `@builtin(position)` or `u_view.viewport`, which stays right inside a larger texture. The
  exceptions turn `textureDimensions` of a render-size texture into a size or a UV: post's
  histogram and its depth-of-field and motion-blur depth reads, VFX particle collision and the
  smoke composite, materials' decal, forward scene depth and post-material depth reads,
  culling's HZB reduce and test clamp, and the visibility buffer's tile count. Post's bilinear
  upscale samples the scene by UV. A few edge reads in lighting (SSGI march, SSGI history,
  contact shadows) relied on an out-of-bounds load returning 0.
- **Histories.** Lighting's SSGI, SSR and temporal passes, fog and clouds reproject a previous
  UV with this frame's `u_view.viewport`; culling's HZB test uses this frame's size and mips
  for last frame's pyramid. Each was right only because a size change restarted the history.
- **Grids.** The fog froxel grid (16 render pixels a tile), lighting's cluster grid and forward
  volume, and the cloud targets (1/div of the render size) are sized from the render size, so a
  step that crosses a tile rebuilds them.
- **TAA and upscalers.** Post's TAA at the output size and its history survive already; TAA
  before a spatial plugin keeps its history at the render size. FSR's EASU reads its input by
  pixel coordinates with an explicit render size; TAAU likewise.

**Change.**
- `euc_renderer`: `View::alloc_width`/`alloc_height` and `View::alloc_size`, `View::render_desc`;
  `RenderFeature::max_render_scale`; the renderer sets each view's allocation size from it;
  `GraphTextureDesc::viewport` (the drawn rectangle, not part of the pool key, the alias slot or
  the history key); render passes set viewport and scissor to their attachments' rectangle;
  `ViewUniforms` grows to 544 bytes with `alloc` and `prev_viewport`; `VIEW_WGSL` declares them;
  the visibility buffer's tiles count the render size; `ResourcePool::buffers_created`.
- `euc_rhi`: `RhiMemoryReport::textures_created` and `buffers_created` (monotonic counts).
- Every feature above: render-size descs through `View::render_desc`, grids from the allocation
  size, `textureDimensions` of render-size textures replaced by `u_view.viewport`, and histories
  reprojected through `u_view.prev_viewport`.
- `euc_post`: `max_render_scale` answers DRS's upper bound (within the upscaler's caps) while
  DRS is on; the fixed `r.post.scale` keeps allocating at its own size, as before.

**Decisions made here** (delegated; none marks an Open section Decided).
- **The allocation size is the largest scale the view can take, not the output size.** While
  DRS is on it is `scaled_size(output, drs_max_scale)` (within the upscaler's caps), so a game
  that caps DRS at 85% does not pay for native targets. With DRS off the allocation size is the
  render size, and every desc, uniform and pass is what it was: no change to frames that do not
  use DRS, and a DRS view at its top scale draws exactly what a native view draws.
- **The rectangle rides on the desc.** `GraphTextureDesc::viewport` says which top-left
  rectangle of a texture this frame draws; it is `None` unless the allocation is larger than the
  rectangle. The pool, aliasing and history pairs key on the desc without it, so a step reuses
  the same textures. A render pass whose attachments carry a rectangle gets viewport and scissor
  to it (attachments of one pass must agree). Features say which textures are render-size by
  creating them through `View::render_desc`, rather than the graph guessing from sizes: an
  output-size target can have the same size as an allocation.
- **Two vec4s in the view uniforms** rather than spare lanes: `alloc` = (allocation width and
  height, render over allocation per axis) for UV reads of render-size textures, and
  `prev_viewport` = (last frame's render width and height and their reciprocals) for history
  reads. The block grows from 512 to 544 bytes and lighting's per-view slot stride follows it.
  **This edits `VIEW_WGSL`, so every material module hash and PSO key changes; cooked PSO
  payloads must be cooked again.**
- **Histories stay valid across a step and read through the previous rectangle.** A history
  pair now survives a step (its physical desc is unchanged); every reader reprojects a previous
  UV with `u_view.prev_viewport` and clamps to that rectangle. The HZB keeps the size and mip
  count it was built at, and the first cull pass tests against those.
- **Grids are sized from the allocation size.** The fog froxel grid, lighting's cluster grid and
  forward volume, and the cloud targets keep their tile in render pixels and cover the
  allocation; columns past the render rectangle clamp to its edge and cost a little, and nothing
  is rebuilt on a step. The alternative, fractional tiles that keep the grid in screen UV, would
  change the froxel layout every renderer and VFX shader shares and is not needed for the gate.
- **Captures crop** render-size stages to the render rectangle.

**API.**
```rust
// euc_renderer
pub struct View { /* … */ pub alloc_width: u32, pub alloc_height: u32 }
impl View {
    pub fn alloc_size(&self) -> [u32; 2];
    /// A render-size texture: allocated at `alloc_size`, drawn in `[0, width) × [0, height)`.
    pub fn render_desc(&self, format: Format) -> GraphTextureDesc;
}
pub struct GraphTextureDesc { /* … */ pub viewport: Option<[u32; 2]> }
impl GraphTextureDesc {
    pub fn with_viewport(self, viewport: [u32; 2]) -> Self;
    /// The drawn size: `viewport`, or the whole texture.
    pub fn drawn_size(&self) -> [u32; 2];
    /// The desc without its rectangle: what the pool allocates.
    pub fn physical(&self) -> Self;
}
pub trait RenderFeature { /* … */
    fn max_render_scale(&mut self, view: &View, frame: u64) -> Option<f32> { None }
}
pub struct ViewUniforms { /* … */ pub alloc: [f32; 4], pub prev_viewport: [f32; 4] }
impl ResourcePool { pub fn buffers_created(&self) -> u64; }

// euc_rhi
pub struct RhiMemoryReport { /* … */ pub textures_created: u64, pub buffers_created: u64 }
```

**Steps.**
1. `euc_rhi` counters; `GraphTextureDesc::viewport` with the pool, aliasing and history keyed on
   `physical`; viewport and scissor in `begin_render_pass`.
2. `View` allocation size, `max_render_scale`, the uniforms and `VIEW_WGSL`; previous render
   sizes kept with the previous cameras.
3. The renderer's own passes (deferred, visibility buffer, translucency) on `render_desc`.
4. Each feature in turn: lighting, geometry, materials, environment, VFX, post.
5. Post's `max_render_scale`; tests; docs.

**Tests.**
- `euc_renderer`: `a_render_desc_draws_a_rectangle_of_its_allocation` (graph unit test: pool,
  alias slot and history keyed without the rectangle); `uniforms_carry_the_allocation_and_the_previous_viewport`
  (544 bytes); in `tests/deferred.rs`, `a_scale_sweep_allocates_nothing_after_the_first_pass`
  (a feature that answers `max_render_scale` and steps `render_scale` through every 1/32 step
  down and up twice: `ResourcePool::created`, `buffers_created` and the device's
  `textures_created`/`buffers_created` flat after the first pass) and
  `a_scale_reached_by_a_sweep_draws_what_it_draws_when_set` (the output after the sweep equals
  a fresh renderer drawn at that scale).
- `euc_post/tests/gpu.rs`, with DRS driven by a scripted scale:
  - `dynamic_resolution_sweeps_without_allocating` (the full post stack with TAA; device and
    pool counts flat after the first pass; no validation errors; TAA history valid every frame
    after the first);
  - `dynamic_resolution_at_full_scale_draws_what_native_draws` (kept: texel for texel);
  - `a_drs_frame_is_the_same_reached_by_a_sweep_or_set` (TAA off so no history, a fixed
    exposure: the frame at a scale after a sweep that drew larger frames first, so the bilinear
    upscale would see stale texels past the rectangle if it read them, equals the frame at that
    scale set from the start);
  - `dynamic_resolution_sweeps_a_spatial_upscaler_without_allocating` (FSR, TAA at the render
    size into a render-size history).
- The feature crates' own GPU tests, swept through every step: `euc_env_render`'s
  `a_scale_sweep_keeps_the_lit_scene_and_its_histories` (lighting, temporal fog, temporal
  clouds: nothing allocated after the first pass, the cloud history kept at every step) and
  `euc_geometry`'s `the_hzb_survives_every_dynamic_resolution_step` (the hidden cube culled with
  last frame's pyramid at every step).
- Existing tests unchanged, except `STANDARD_OPAQUE_HASH` and lighting's slot stride.

**Settings.** None new. `r.post.drs_max_scale` now also sets the allocation size (its
description says so).

**Done when.**
- `cargo test -p euc_renderer -p euc_post --features euc_post/tools`
- `cargo test -p euc_lighting -p euc_geometry -p euc_materials -p euc_env_render -p euc_vfx`
- `cargo run -p xtask -- check-settings`
- `cargo run -p xtask -- ci`

**Review.**
- With DRS off nothing changes: every desc has no rectangle, the allocation size is the render
  size, and the uniforms' new lanes equal the old size.
- No feature reads `textureDimensions` of a render-size texture for a size or a UV.
- Every history reader uses the previous rectangle; none relies on a size change resetting it.
- The PR says loudly that every material module hash changes.

**Follow-ups (named, not in this WP).**
- Limit the fog, cluster and cloud dispatches to the columns the render rectangle covers. Filed as POST-27.
- Per-view allocation sizes when several views render scaled with different budgets.

**Built.** As above. On lavapipe at a 64-pixel view, a sweep through all 33 steps from
1 down to 0.5 and back, three times, creates no graph texture or buffer and no device texture or
buffer after the first pass: in the renderer alone, in post with TAA and TAAU and with FSR after
TAA at the render size, and in the lit scene with lighting's histories, temporal fog and
temporal clouds (`[27, 0, 55, 49]` made after every pass); the same sweep without a largest
scale allocates on every pass. The HZB culls a cube behind a wall with last frame's pyramid at
every step, the cloud history is kept at every step, and a frame at 75% is byte for byte the same
whether reached by the sweep or set directly, in the renderer and through post.

Choices made, beyond the decisions above:
- **The HZB covers the allocation** rather than tracking a valid size per mip: the G-buffer
  depth is cleared over the whole texture to the far plane, so the texels past the rectangle can
  never hide anything, and the reduce and its odd-edge fold need no change. The cost is building
  the pyramid over the allocation (4× the texels at 50%), which is small next to the frame; the
  test maps NDC with the render size of the frame that built the pyramid (`u_view.prev_viewport`
  for the first cull pass, `u_view.viewport` for the late one), so `CullParams::hzb_width` and
  `hzb_height` are no longer read.
- **Cloud texels past the rectangle are not marched**: the compute returns for them, and the
  apply and the history clamp to the texels over the rectangle (this frame's and last frame's).
- **Post's stage captures** are as large as their source and remember the drawn rectangle,
  which `PostHandle::read_capture` crops, so capturing every frame allocates nothing either.
- **Lighting's edge reads** that relied on an out-of-bounds load returning 0 (the SSGI march
  and history, contact shadows) clamp to the rectangle; an SSGI history UV of exactly 1 is now
  outside, as in the temporal pass.
- **`VIEW_WGSL` helpers** (`render_texel`, `prev_render_texel`, `render_uv`, `prev_render_uv`)
  rather than per-feature arithmetic, so the next reader of a render-size texture has one way
  to do it.
- `ResourcePool::created` now also counts history textures.

Provisional on: POST-05 (done), DIAG-05 (done; the frame timings the post tests drive DRS
with).

Still open:
- (Delegated, Decision Maker, 2026-12-08: accepted; old cooked PSO payloads miss on the new key, batch42-ruling-a R2.) **Every material module's hash and PSO key changed** (`VIEW_WGSL` grew); cooked PSO payloads
  must be cooked again. `STANDARD_OPAQUE_HASH` is updated.
- (Delegated, Decision Maker, 2026-12-08: carried to VER-23, batch42-ruling-a R2.) Person check: run a real scene on a real GPU with DRS on and the scale stepping, and look at
  the right and bottom edges of the image for texels from past the rectangle (bilinear reads in
  features this WP did not find would show there), and at fog, clouds, SSR and SSGI across a
  step; nothing here was measured above 64 pixels or off lavapipe.
- (Delegated, Decision Maker, 2026-12-08: carried to VER-20; the dispatches filed as POST-27, batch42-ruling-a R2.) Person check: the cost of fog, cluster and cloud work over the allocation while the scale is
  low (the dispatches still cover the allocation; a named follow-up limits them).
- (Delegated, Decision Maker, 2026-12-08: decided; the `euc_rhi` counters approved as delegated architect, batch42-ruling-a R2.) Person check: `layers.ron` is unchanged; no new crate edge. `euc_rhi` gained two counters in
  `RhiMemoryReport`.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) Person check: the board was not updated; the `eucalyptus` MCP server did not connect.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-a.md` R2, #656 (`d9e24dcc`) and #702 (`5c55ea4c`) retro read on main; `euc_rhi` counters approved (delegated architect); the Done-when test run in `ci-logs/sweep2/extra-b42.log` (exit 0, L717); real-GPU look carried to VER-23, cost to VER-20; POST-27 filed; record `reviews/done-sweep/POST-18.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### POST-19 Temporal FSR (FSR 2/3) as an upscaler plugin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | POST-06 | blocked: trigger (TAAU misses a quality bound, or a game asks; reviews/p5-xl-rendering-ruling.md) |

**Ruling (delegated, Decision Maker, 2026-12-19, `reviews/p5-xl-rendering-ruling.md`).**
Deferred. On lavapipe, TAAU holds the spec's quality ceilings with room to spare at 67% and 50%,
stays under the 50% ceiling at 33%, and beats FSR 1 on the same scenes (POST-34 keeps this
comparison as a test). Unblock when any one of these happens:
(1) VER-23's real-GPU run or an approved quality golden puts TAAU over a spec ceiling;
(2) a foliage or particle scene shows ghosting over the spec's bound that a reactive or
    transparency mask would fix;
(3) a game records the need in its `docs/engine-improvements.md`;
(4) a person refuses POST-10 under D13 and a 33% to 50% quality gap is measured.
When it is unblocked, the first slice is the lock and accumulation CPU references, plus a
`fsr2` plugin that passes POST-34's comparison. Record the FidelityFX release, its commit and
its licence text, and add a `ported.ron` notice (PKG-25). FSR 4 stays out.

**Scope.** Split from POST-06. Port the temporal FSR upscaler of the FidelityFX SDK (FSR 2.x or
the FSR 3 upscaler; MIT; confirm the licence of the exact release and record its commit) into
WGSL as a temporal `Upscaler` plugin: its reconstruct-and-dilate, depth clip, lock, reactive
and transparency masks, luma pyramid (SPD) and accumulate passes, behind `FsrUpscaler`'s
sibling `fsr2` with `caps.temporal`, so post skips its own TAA for it. CPU references where a
pass is a formula (the lock and the accumulation weights), and quality tests against TAAU on
the thin-wire and pan scenes at 67% and 50% (FLIP against the supersampled pose, as POST-03).
Decide first whether it earns its place beside TAAU: if TAAU holds the spec's bounds, a port
of this size may not be worth it, and POST-10's ML upscaler is the next step instead. FSR 4 is
not open source and is out of scope. Needs `UpscaleInputs::frame_dt_s` and a transparency
mask from translucency.

**Spec.** What to build item 3; Open-source starting points (FidelityFX); POST-D2.

### POST-20 Vendor upscaler plugins (DLSS, XeSS): licence decision

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POST-06 | blocked: decision (vendor SDK licences, a person) |

**Ruling (delegated, Decision Maker, 2026-12-19, `reviews/post20-29-ruling.md`).** Blocked until
a person decides, per SDK, whether the engine may ship the plugin. Accepting a vendor licence is a
legal agreement on the owner's behalf, so no agent and no delegated ruling can make this decision.
Until then no agent downloads, links or wraps either SDK, or adds a `deny.toml` entry or notice
for one. `deny.toml` does not cover a binary vendor runtime, so XeSS needs this decision even if
parts of it are MIT.

**Scope.** Split from POST-06. A person decides, per SDK, whether the engine may ship a plugin;
no agent adds a vendor SDK (module spec "Human review required"; known trap "shipping vendor
SDKs in the default build without licence approval"). What each needs, as found when POST-06
was built (confirm against the current SDK before deciding):
- **DLSS** (NVIDIA): a binary SDK under NVIDIA's own licence (not OSI), redistributable DLLs,
  NVIDIA-only hardware, Vulkan and D3D12 entry points through NGX. A plugin needs the RHI to
  hand out native Vulkan or D3D12 handles (`wgpu` hal access, `unsafe` in `euc_rhi` only), a
  `cfg` feature off by default, its own crate so a default build links nothing, and the SDK's
  attribution and notice terms in the packager.
- **XeSS** (Intel): an SDK whose licence has changed between releases (a proprietary licence
  for the binary runtime, with parts later published under MIT); it runs on other vendors' GPUs
  through DP4a. Same RHI and crate needs as DLSS.
Decide per SDK: allowed or not; if allowed, which release and licence text, the crate name
(`euc_post_dlss`, `euc_post_xess`), the feature flag, `deny.toml` entries or exceptions, and the
notice in `licence_texts/`. Then the build: the plugin behind `Upscaler` with identical inputs,
`caps` returning `None` where the hardware or driver cannot run it (so `select` falls back to
TAAU), and the same quality tests as POST-19 on that hardware (a person's run: the containers
have no GPU).

**Spec.** What to build item 3; Open-source starting points (DLSS, XeSS rows); Human review
required.

### POST-21 Number settings clamp to the settings file's ranges

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | POST-05 | done |

**Goal.** Filed from the review of PR #702 and planned in the batch 6a plan ruling (`reviews/p4m-b6a-plan-ruling.md`, POST-21). `PostStack::apply_setting` clamped each number setting to bounds written in code, which disagreed with `post-upscaling.settings.ron`: `r.post.drs_target_ms` from 1 against the file's 4, and `drs_min_scale` and `drs_max_scale` from 0.33 against the file's 0.5. The settings file is the one source of truth for a range: take the bounds from it, built in with `include_str!` (the kernel's `euc_kernel/src/settings.rs` precedent). The competitive profile's `rules.check` path in `try_setting` does not change (module rule 2).

**Tests.** Every number `r.post.*` key in the settings file, read from the file rather than a hand-kept list, clamps `min - ε` to `min` and `max + ε` to `max`, and keeps a value inside its range.

**Built.** `euc_post::bounds` builds the file in (`POST_SETTINGS`) and reads every `Float` and `Int` range once (`number_ranges`); `bounds::clamp` is the only clamp for `r.post.scale`, `taa_gamma`, the four DRS numbers, `exposure_compensation`, `paper_white`, `hdr_peak_nits`, `sharpen` and `colorblind_strength`, and a key the file gives no range is not applied. `try_setting`'s profile check is unchanged. Test: `stack::tests::every_number_setting_is_clamped_to_the_files_range` (it fails on the old clamps at `drs_target_ms`).

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md) (settings), and its settings file.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row POST-21; record `reviews/done-sweep/POST-21.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### POST-22 Post GPU memory at 4K within its limit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | POST-17 | done |

**Goal.** Filed by POST-17. Post's Performance budgets set its GPU memory at a 4K output to 180 MB
(hard limit 240 MB), but one TAA view's history pairs alone are 332 MB there (`post.taa` and
`post.taa_lock` 132.7 MB each, `post.taa_depth` 66.4 MB), 199 MB with the lock left out at
native resolution. Bring post's GPU memory at 4K within the limit without loosening it, or
bring a measured case for a different limit to a person. Options to weigh: the lock in a
smaller format (its value and two motion components, for example Rg16Float plus an R8 value),
the depth history at half precision where the disocclusion test allows it, and sharing the
lock with the colour history's alpha.

**Tests.** A measured total of post's GPU memory at a 4K output, including the TAA pairs, bloom
and the transients, read from the pool and the RHI, against the budget row; the TAA goldens and
thin-feature tests unchanged or re-approved by a person.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md) (Performance budgets).

**Built (review).** Planned in the batch 15 plan (`plans/p4m-b15-plan.md`, PR C) as amended by
its ruling (`reviews/p4m-b15-plan-ruling.md`, C1 to C5 and Q3).
- Measurement first (C1): `tests/gpu.rs` `post_gpu_memory_at_4k` renders a wall at a 3840x2160
  output with the default stack (TAA and bloom on) and totals post's GPU memory: the `post.*`
  history pairs, both halves (`ResourcePool::history_bytes`, checked against
  `taa_history_bytes`); the transients at their aliased peak, every slot of the compiled graph
  that holds a `post.*` texture, counted whole even when a renderer texture shares it; the
  histogram buffer; and the textures and buffers post makes itself (the grading and look LUTs,
  the exposure state, uniforms, the dummy, the lens dirt), by their `post.` labels through the
  RHI's new `Device::labelled_bytes` (`euc_rhi` test
  `labelled_bytes_sum_live_resources_by_label_prefix`).

  | Case (4K output) | Before | After |
  |---|---|---|
  | Native, lock on | 420.6 MB | 321.1 MB |
  | Native, lock off (Low preset) | 287.9 MB | 254.7 MB |
  | Scale 0.67, lock kept | 420.6 MB | 321.1 MB |

  After, native with the lock: pairs `post.taa` 132.7, `post.taa_depth` 33.2, `post.taa_lock`
  66.4 MB (232.2 MB); transients 88.5 MB (`post.color` 66.4 MB, which shares its slot with
  `gbuffer.normal` at native, and the bloom chain 22.1 MB); the histogram 1 KB; post's own
  resources 0.35 MB. Before, the depth pair was 66.4 and the lock pair 132.7 MB.
- The lock (C2): `post.taa_lock` is a Rg16Float pair holding only the motion a lock was set
  with; the lock value rides in `post.taa`'s alpha with the history length `n`, as
  `n + lock / 2`. Integer-coded: 16 times the alpha is `16 n + 8 lock`, exact in Rgba16Float for
  every whole `n` from 1 to `TAA_MAX_HISTORY` (127) and every lock step of `LOCK_DECAY` (1/8);
  `TaaSettings::max_history` is used clamped to 1..=127 and rounded down. `taa_history_alpha`
  and `taa_history_decode` are the CPU's copy and the WGSL's `taa_history_*` functions the
  shader's; the resolve decodes `n` and the lock, the history-length debug view
  (`tone.w == 1`) decodes `n`, and `fs_taa_nolock` writes a lock of 0. A lock is read only
  while its lock pair is valid (bit 1 of the TAA pass's history flag), as the zero dummy did
  before. `TAA_HISTORY`'s and `TAA_LOCK`'s docs and the spec state the contract. Test
  `stack::tests::the_taa_history_alpha_round_trips_every_length_and_lock` (all 1143 pairs
  through f16, and the WGSL text is the CPU's). `the_reactive_mask_ends_thin_feature_locks`
  now reads the lock from the colour history's alpha; its assertions are unchanged.
- The depth (C3, the linear view distance option): `post.taa_depth` is a R16Float pair holding
  the closest depth's view distance in metres (0 for the sky, a surface held to at least
  1e-4 m and at most 65504 m), and the disocclusion test compares it with the expected
  distance clamped the same way. Past 65.5 km no disocclusion is detected. Test
  `stack::tests::the_taa_depth_history_keeps_view_distance_within_the_disocclusion_tolerance`
  (every distance from 0.1 mm to 65 km in 1% steps within a hundredth of
  `depth_tolerance * d + 0.01`, 1, 10 and 30 km within 2^-11; the stored value is the distance,
  so it holds for orthographic and perspective views alike).
- Bounds (C4): no bound changed, and every measured number is the same before and after, to the
  printed digit, on lavapipe: native thin wires FLIP 0.015703654, flicker 0.0006707445, ghost
  0.002922058, luma spread 0.0021310463; MovingWire at 1 FLIP 0.007009991 (ghost 0.0053710938);
  Pan at 1 FLIP 0.020746082; TAAU at 0.67 and 0.5 (ThinWires 0.014205487 and 0.02707773,
  MovingWire 0.0072855996 and 0.005784384, Pan 0.026968455 and 0.035076443); FSR 0.1395. The
  tests without printed numbers (`taa_converges_a_jittered_edge_to_its_coverage`,
  `taa_drops_history_where_a_surface_is_uncovered`, `scale_one_matches_native_taa`, the DRS and
  reactive-mask tests) pass unchanged. Size checks moved with the formats:
  `the_taa_lock_setting_and_its_memory` (132.7, 33.2 and 66.4 MB at 4K; 33.2, 8.3 and 16.6 MB
  at 1080p) and the 64x64 lock pair in
  `taa_history_memory_matches_its_budget_and_the_lock_can_be_left_out` (32 KiB).
- Spec (C5): the three changed TAA rows of Performance budgets give the new exact pair sizes,
  still measured allocations held to POST-22; the "Post GPU memory at 4K" row (180/240 MB) is
  unchanged; `verify/baselines` and the settings file are untouched.

Recorded:
- Done (delegated, Decision Maker, 2026-12-02, reviews/done-sweep/batch35-ruling-rhi.md): the measured case went to a person; Ollie chose the compact colour history and a raised limit on 2026-12-01, built as POST-23 (#906, reviews/p4m-pr906-review.md, 300 MB approved there). The 4K miss closes with POST-23. euc_rhi `Device::labelled_bytes`: architect sign-off in reviews/p4m-b15c-pr849-review.md :126. The case as measured: post's GPU memory at a 4K output, after both format changes, over the 240 MB
  hard limit in two of three cases under either accounting. `post_gpu_memory_at_4k` prints
  both under `--nocapture`: the whole-slot total counts every graph slot holding a `post.*`
  texture in full, and the post-added total leaves out the slots a renderer texture shares
  (at native `post.color`'s 66.4 MB shares a slot with `gbuffer.normal`; at 0.67 no slot is
  shared, so the two totals are equal there).
  - Native, lock on: whole-slot 321.1 MB, post-added 254.7 MB.
  - Native, lock off (the Low preset): whole-slot 254.7 MB, post-added 188.4 MB (under 240).
  - Scale 0.67 (the games' default; the lock is always kept): 321.1 MB under both.
  Options, costed from the measured parts (pairs, plus 88.5 MB of transients and 0.35 MB of
  post's own); which accounting the row uses is part of the choice:
  - Colour history at R11G11B10 plus one Rgba16Float aux pair (motion, depth, packed `n` and
    lock): 66.4 + 132.7 = 199.1 MB of pairs, about 288 MB in all whole-slot (222 MB
    post-added at native; 288 MB at 0.67); changes the TAA output, so the bounds would need re-measuring and a
    person's approval. The packing here ties `n` and the lock to a four-channel colour format;
    this option would move both into the aux pair.
  - The lock off at native by default at 4K (a change to `r.post.taa_lock_native`'s default,
    a settings-file row): 254.7 MB whole-slot and 188.4 MB post-added at native, but the
    0.67 default keeps the lock, 321.1 MB.
  - A different limit for post's GPU memory at 4K.
  No WP is filed; the person's choice files the one that builds it.
  - Chosen (Ollie, 2026-12-01, in the project chat: "whatever is best" on the recommendation):
    the first option plus a modest raise of the limit. Built as POST-23.

Still open:
- Still open for P7: the 180 MB target ("all target budgets met", v3).
- Not tested: a surface past 65.5 km (no disocclusion is detected there).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch35-ruling-rhi.md` (MARK): the measured case went to a person and POST-23 (#906) builds the choice; `Device::labelled_bytes` signed off in `reviews/p4m-b15c-pr849-review.md` :126; record `reviews/done-sweep/POST-22.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b35.log` (the standing rule, condition 2). Every dependency is `done`.

### POST-23 TAA history in a compact colour format, and the 4K memory limit at 300 MB

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | POST-22 | done |

**Goal.** Filed by the person's choice for POST-22 (Ollie, 2026-12-01: the recommendation, the
colour history at R11G11B10 plus one Rgba16Float aux pair, with a modest raise of the limit;
the TAA bounds re-measured for the person to re-approve). Bring post's GPU memory at a 4K output
within its hard limit.

**Tests.** `post_gpu_memory_at_4k` asserts the whole-slot total in all three cases against the
limit; the pool's pairs against `taa_history_bytes`; every TAA FLIP, flicker, ghost and
thin-feature test re-measured, with a bound that moved marked for the person.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md) (Performance budgets).

**Built.**
- The colour history `post.taa` is a Rg11b10Ufloat pair where the device draws to that format
  (`DeviceCaps::rg11b10_renderable`, new in `euc_rhi`: wgpu's `RG11B10UFLOAT_RENDERABLE`, and in
  `euc_rhi_vulkan` the format's colour attachment and blend features, checked against wgpu by
  `tests/vulkan.rs`), and Rgba16Float where it cannot or while `PostDebug::History` is on, since
  that view reads the history length from the colour's alpha (`taa_history_format`;
  `taa_history_bytes` takes the colour format). Switching the debug view restarts the colour
  history once.
- Layout, a change from the costed option: the aux is a Rg16Float pair, `post.taa_aux` (red the
  view distance, green the packed history length and lock, `n + lock / 2` as POST-22 packed it),
  which replaces `post.taa_depth`, and `post.taa_lock` keeps the lock's motion as a separate
  Rg16Float pair. The pairs are the costed 199.1 MB with the lock, and with the lock left out at
  native they are 132.7 MB, where one Rgba16Float aux pair would have kept 199.1 MB.
- Rounding: lavapipe converts to Rg11b10Ufloat toward zero (a flat wall at 0.28809 stored as
  0.28516, a step low, failing `taa_converges_a_jittered_edge_to_its_coverage`), which would
  pull a history down every frame. The shader rounds each channel to nearest, ties to even, at
  the format's step (6 mantissa bits in red and green, 5 in blue, from the value's exponent
  bits), so every device stores the same. After the PR 906 review (C2): the step and its
  reciprocal are exact powers of two built from bits and the value is multiplied, not divided
  (WGSL's `exp2` and `/` are not exact); the value is clamped to the format's largest finite
  value first (65024, 64512 in blue: 65280 to 65504 rounded to 65536 before); and NaN, 0 and
  below give 0. The rounding is `COMPACT_ROUND_WGSL`, standalone and at the start of the TAA
  pipeline's source, and `taa_compact_round` is its CPU twin. The GPU test
  `the_compact_history_rounding_matches_its_cpu_twin` runs it over the top of the range, Inf,
  NaN, negatives, ties in red and blue, the format's denormals and a log sweep from 1e-7 to 1e5,
  matches the CPU bit for bit, and checks every result is a value the format holds through
  `ufloat_to_f32`. No post measurement moved. A uniform dither of half a
  step, tried first, measured worse on every thin-feature test (native thin wires FLIP 0.0241,
  flicker 0.0025; a moving wire worse than no TAA, 0.0106 against 0.0073) and is not used.
- Captures keep one copy a format (`Shared::capture_copies`): under dynamic resolution with a
  spatial upscaler the stage after TAA is TAA's compact history at a scale of 1 and the
  upscaler's Rgba16Float output below it, and
  `dynamic_resolution_sweeps_a_spatial_upscaler_without_allocating` holds. `TextureData::to_f32`
  decodes Rg11b10Ufloat and Rgb10a2Unorm (`euc_rhi` test `ufloat_channels_decode`), and gives
  None for any other packed format (review N1).
- The tests that read the history length read `post.taa_aux` through a test feature that
  copies it out (`AuxReadback`); `taa_drops_history_where_a_surface_is_uncovered` compares the
  revealed pixel with this frame's to within half a compact step.
- Memory at a 4K output, `post_gpu_memory_at_4k` on lavapipe: pairs 66.4 MB each; whole-slot
  287.9 MB with the lock (221.5 MB post-added), 221.5 MB with it off (155.2 MB), 287.9 MB at a
  scale of 0.67. The test now asserts the whole-slot total against 300 MB where the device
  draws to Rg11b10Ufloat. The spec's "Post GPU memory at 4K" row's limit is 300 MB (240 MB
  before), the person's raise, where the device draws to Rg11b10Ufloat; the 180 MB target is
  unchanged. On the Rgba16Float fallback (WebGL2, where wgpu's GL backend never sets the
  feature, and Vulkan devices without B10G11R11 attachment and blend support) post's GPU memory
  at 4K stays 321.1 MB, a known exception (review C4), recorded as an open question in the
  module spec's Risks and open questions.
- The TAA output changes. Measured on lavapipe, before and after: native thin wires FLIP
  0.0157 and 0.0186, flicker 0.00067 and 0.0013, luma spread 0.0021 and 0.0040; MovingWire at 1
  FLIP 0.0070 and 0.0075 (no TAA 0.0073), ghost 0.54% and 0.44%; Pan at 1 0.0207 and 0.0228;
  TAAU ThinWires 0.0142 and 0.0172 at 0.67, 0.0270 and 0.0307 at 0.5, flicker 0.0008 and 0.0016,
  0.0009 and 0.0025; MovingWire 0.0073 and 0.0077, 0.0058 and 0.0068; Pan 0.0269 and 0.0293,
  0.0350 and 0.0399; FSR 0.1395, unchanged.

- Re-approved (delegated review, Decision Maker, 2026-12-01, as the re-approval of the TAA
  limits the person's choice asked for: `reviews/p4m-pr906-review.md` §2): the bounds that
  moved, each the new measurement plus about 30%: `NATIVE_WIRES_TEMPORAL` 0.0009 to 0.0017,
  `NATIVE_WIRES_SPREAD` 0.0028 to 0.0052, TAAU thin wires flicker at 50% 0.002 to 0.0033, and
  `native_taa_does_not_trail_a_moving_thin_wire`'s comparison with no TAA from strictly better
  to within 5% (0.0075 against 0.0073, the 2.7% loss named). The other bounds hold unchanged;
  their measurement comments in `tests/gpu.rs` carry the POST-23 values. 300 MB is approved as
  the modest raise.
- Golden re-blessed (delegated review, Decision Maker, 2026-12-01, `reviews/p4m-pr906-review.md`
  Addendum: golden re-bless): `euc_client`'s `tests/goldens/masked_card.png`, the only test in
  the workspace the compact history moved (FLIP mean 0.0161 against its 0.01 bound; p99 0.067,
  max 0.139). Why, from the diagnosis (evidence in `evidence/post23-masked-card/` in the
  project files):
  - The format alone moves it. FLIP mean against the old golden: main 0; this change 0.0161;
    this change with the history forced to Rgba16Float 0, bit-identical.
  - It is the quantiser, not a POST-23 bug. With the Rgba16Float history and only the shader's
    rounding changed: the same 6/6/5 bits 0.0161 (the Rg11b10 result exactly); 6/6/5 with the
    grid shifted by ×1.01 0.0145 and ×1.03 0.0169; 6/6/6 0.0140; 7/7/7 0.0097; 8/8/8 0.0066;
    9/9/9 0.0051. One mantissa bit fewer than a half float already moves the image by half the
    bound.
  - No drift or bias. Pixels whose luma moved more than 8/255 against the old golden: 83
    lighter, 72 darker, mean +0.026/255; the shifted grids +0.048 and −0.037, and against the
    compact result 27 lighter and 33 darker, 20 and 29.
  - Why it is so sensitive: no decision in TAA reads the history colour (the lock, the ridge,
    the packed length and lock, and the disocclusion read this frame and the Rg16Float aux,
    which is unchanged); the colour enters only through `clip_aabb`, and at the red and grey
    edges of the alpha-cut card the YCoCg box is thin in chroma, so the projection onto it is
    steep. Those edge pixels do not settle within the test's 12 frames in either format: a
    traced edge pixel's last eight frames read 115, 111, 101, 116, 113, 111, 100 and 102 (sRGB
    red) with the Rgba16Float history. Any change to the history lands that swing at another
    phase on the last frame. Filed as POST-24.
  - The look test prints its FLIP margin before it asserts, so a near miss shows in the log.

Still open:
- Person check: a look at thin features on hardware at 4K, since lavapipe's numbers stand in for
  the goldens; with VER-23.
- Open question for a person (review C4): whether a WebGL2 page at a 4K output, 321.1 MB on the
  Rgba16Float fallback, needs its own answer. Not decided here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-a.md` POST-23; record `reviews/done-sweep/POST-23.md`. #906's C1 to C4 met on main; the `euc_rhi` sign-off stands. Carried to VER-23: thin features on hardware at 4K.

### POST-24 TAA settles on alpha-cut, thin-chroma edges

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | POST-23 | done |

**Goal.** Filed from the PR 906 golden diagnosis (POST-23, `reviews/p4m-pr906-review.md`
Addendum: golden re-bless). On a static camera, TAA's output on the edges of an alpha-cut card
(red against grey ground, `euc_client`'s `masked_cards_cut_holes_in_themselves_and_their_shadows`
scene) does not settle within 12 frames in either history format: an edge pixel swings by up to
16 sRGB codes a frame with the jitter. The colour history enters only through `clip_aabb`, and
where the YCoCg box is thin in chroma the projection onto it is steep, so a step in the history
the size of one mantissa bit moves the settled image (FLIP 0.005 for one bit fewer than a half
float). Find why the edge does not converge (the box from a 3x3 that straddles the alpha cut,
the clip's steepness on a thin box, or the jittered mask itself) and fix it in the resolve, not
in the test.

**Tests.** On the masked-card scene and on a lavapipe TAA rig with the same thin-chroma edge:
the variance of each edge pixel over frames 8 to 11, below a bound measured and set by this WP,
with both the Rg11b10Ufloat and the Rgba16Float history; the masked-card golden then within its
bound with either history format. Existing TAA FLIP, flicker and ghost bounds hold.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md) (TAA).

**Built.**
- Diagnosis, on lavapipe, on the masked-card scene with 24 frames drawn and every frame read
  back. The measure is the largest variance of a pixel's channel over frames 8 to 11, in sRGB
  codes squared, with the compact (Rg11b10Ufloat) and then the Rgba16Float history. Before:
  1745 and 1866, p99 43.7 and 20.3, 68 and 53 pixels over 100. 469 and 323 pixels moved more
  than 8 codes over those frames, and the worst moved 104 and 107. All of them lie on the edges
  of the card and of its shadow. Two of the three candidates were causes, and they are
  independent of each other:
  - The jittered mask flips the disocclusion test. The history depth is the closest depth of the
    3x3. For a pixel one beside the card's cut edge, the jitter moves that edge in and out of the
    3x3. Last frame's closest depth was then the card's and this frame's is the ground's, so
    "found" was nearer than "expected", and with no lock the history was dropped. The pixel then
    showed its one aliased sample. The worst pixel, (84, 37), on a shadow strip beside the card,
    read 154, 73 and 142 (sRGB red) on frames 9 to 11. Keeping the history there and nothing
    else: 486 and 462, but still 469 and 315 pixels over 8 codes.
  - `clip_aabb` projects steeply onto a box that is thin in chroma. The lit ground, the shadowed
    ground and a seam between them are all grey, so the YCoCg box's chroma half-widths are the
    1e-6 floor. A history a few codes off in hue then gives a huge `m`, and the whole of
    `h - centre`, luma too, is scaled onto the box centre: the edge pixel's luma fell to the
    centre on one frame and grew back on the next. The compact history's rounding (5 bits in
    blue, 6 in red and green) is such an offset, which is why the compact history fared worse
    and why one mantissa bit moved the golden. A chroma floor alone: 1837 and 1849 (the dropped
    histories remain), but p99 10.2 and 8.5, and 163 and 148 pixels over 8 codes. A per-axis
    clamp in place of the clip measured about the same (170 and 149 pixels over 8 codes).
  - The 3x3 straddling the cut is not a cause in itself: the box spans both sides, as it
    should.
  - What is left is the jittered mask itself: the 8-phase jitter's sawtooth on a history of at
    most 16 frames. For example, on the card's bottom edge at (63, 118) one phase in eight
    lands on the ground. Left as it is.
- The resolve change, in `TAA_WGSL`:
  - Where last frame's closest depth was nearer and no lock holds, `nearer_beside` looks for
    that depth (within the depth tolerance) in this frame's depth two render pixels out, the
    ring just outside the 3x3. If it is there, the nearer surface's edge is still beside the
    pixel, nothing was uncovered, and the history is kept and clipped. Otherwise it is dropped,
    as before. The ring costs 16 depth loads, only in that branch.
  - `clip_aabb` gives the box a least chroma half-width, `CLIP_CHROMA_FLOOR` (1/16) times the
    box centre's luma. With 1/64 the worst pixel still moved 40 codes over frames 20 to 23;
    1/32 is the knee (as good as 1/16 on the card, 13 against 2.2 on the rig below); 1/16 is
    chosen for the margin. It is about five times a compact history's rounding of a grey in Co
    and Cg, and a box wider than the floor is clipped as before.
- After, on the masked card: 153 and 153, p99 8.3 and 8.2, 4 and 4 pixels over 100, and 149 and
  135 pixels over 8 codes. The worst pixel moved 28 codes over frames 8 to 11 and 16 over
  frames 20 to 23 (90 before). The two formats now agree to within 4 codes on every pixel.
- `PostHandle::force_full_taa_history` keeps the colour history at Rgba16Float where the
  device draws to the compact format, so a test runs both formats on one device.
- Tests and the bounds this WP sets, each the measurement plus about 30%, for a person to
  approve:
  - `euc_client`'s `masked_cards_cut_holes_in_themselves_and_their_shadows` now runs with both
    histories, reads frames 8 to 11, and asserts the largest variance of any pixel against
    `MASKED_EDGE_VARIANCE`, 200 (measured 153 and 153).
  - The new lavapipe rig `taa_settles_a_seam_beside_a_jittered_edge` (`euc_post`
    `tests/gpu.rs`) is a grey seam on a wall at x = 32.3 with a thin grey card nearer the camera
    whose edge falls in pixel 33, so the card comes and goes from the seam pixel's 3x3. It
    asserts the largest variance of a seam pixel over frames 8 to 11 against `SEAM_VARIANCE`, 3
    (measured 2.2 and 2.2; before, 1042 and 1015; with only the history kept, 74 and 2.2). It
    also asserts that pixel 32 keeps its history, 12 frames at frame 11 (2 before).
- Goldens. `masked_card.png` is not re-blessed: with the compact history its FLIP mean against
  it went from 0 to 0.0069 (p99 0.114, max 0.234), within 0.01. With the Rgba16Float history it
  went from 0.0161 to 0.0180, so it does not fit. The edges are no longer what parts the formats
  (within 4 codes everywhere). The flat ground is: 7490 pixels differ by one code between the
  formats, from rounding noise of the compact history (6 and 5 mantissa bits; any lag under 0.1
  code, POST-26). That is FLIP 0.0142 between the two settled images, more than one golden's
  bound.
  So the Rgba16Float history gets its own golden, the new `masked_card_rgba16f.png` (FLIP 0;
  blessed from that history after this change), and each format is within 0.01 of its own.
  (POST-26 deleted it: `masked_card.png` is the one golden again.)
- The existing TAA bounds hold. Measured on lavapipe, before and after:
  - Native thin wires: FLIP 0.0186 and 0.0179, flicker 0.0013 and 0.00063, luma spread 0.0040
    and 0.0020 (the flicker and the spread back to the Rgba16Float history's 0.00067 and
    0.0021).
  - Moving wire at 1: FLIP 0.0075 and 0.0076 (no TAA 0.0073: 1.04 times, inside the 1.05
    bound), ghost 0.44% and 0.54%.
  - Pan at 1: 0.0228 and 0.0226.
  - TAAU thin wires: 0.0172 and 0.0159 at 0.67, 0.0307 and 0.0246 at 0.5; flicker 0.0016 and
    0.00065, 0.0025 and 0.00067.
  - TAAU moving wire: 0.0077 and 0.0079 at 0.67, 0.0068 and 0.0062 at 0.5.
  - TAAU pan: 0.0293 and 0.0289 at 0.67, 0.0399 and 0.0332 at 0.5.
  No bound moved. The moving wire at 1 and at 0.67 each lost about 1% to 3% of FLIP, and its
  ghost share rose by 0.1 point, within 1%.

Provisional on: POST-23 (done).

Still open:
- Person check (accepted, #932 review, `reviews/p4m-pr932-review.md`, delegated renderer
  review): the resolve change and any re-blessed golden: the kept history beside a jittered
  nearer edge, the chroma floor of 1/16, the new golden `masked_card_rgba16f.png` (under the
  crate's `tests/goldens`) beside the unchanged `masked_card.png`, and the two bounds
  `MASKED_EDGE_VARIANCE` and `SEAM_VARIANCE`.
- Follow-ups filed by that review: POST-25 (a ghost test for a slowly moving solid edge, F1) and
  POST-26 (one masked-card golden again, F2).
- Carried from POST-23 (review), which this WP builds on: a look at thin features on hardware
  at 4K, since lavapipe's numbers stand in for the goldens; with VER-23.
- Not in this WP: the compact history's rounding noise on flat ground (6 and 5 mantissa bits;
  any lag under 0.1 code), which keeps the two formats from sharing one golden at 0.01 (POST-26).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-b.md` B7; record `reviews/done-sweep/POST-24.md`. Carried to VER-23: POST-23's look at thin features on hardware at 4K, beside POST-23.

### POST-25 A ghost test for a slowly moving solid edge

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | POST-24 | done |

**Goal.** Filed by the #932 review (`reviews/p4m-pr932-review.md`, F1). POST-24's
`nearer_beside` keeps the history (with a forced clip) beside a nearer edge it finds in the ring
two render pixels out. That is right for a jittered alpha cut, but it is also the case of an
opaque edge moving slowly over a contrasting wall, where the band the edge reveals could trail.
No test pins it.

**Tests.** On lavapipe, a nearer box moving 1 and then 2 render pixels a frame over a
contrasting wall, at TAA 1 and TAAU 0.67. Bound the error of the revealed band against this
frame's value, with the bound measured and set here. The existing TAA ghost and flicker bounds
hold.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md) (TAA), POST-24.

**Built.** `taa_does_not_trail_a_slowly_moving_solid_edge` (euc_post's GPU tests): a light box
1 by 2 m at 8 m slides right over a dark wall at 10.5 m, 1 render pixel a frame for 8 frames and
then 2, at TAA 1 and TAAU 0.67, from frame 4. Each pose is also drawn alone without TAA at 4x and
box-filtered to the output as the reference. Errors are a share of the box's contrast with the
wall, over the box's middle rows.
- The band revealed this frame (the reference's box share fell by more than half): largest 0.175
  at TAA 1 and 0.269 at TAAU 0.67, means 0.048 and 0.053. Bounds 0.23 and 0.35.
- Behind it, revealed one or two frames before: 0.013 and 0.010, bound 0.02. Nothing trails:
  `nearer_beside` keeps the history beside the moving edge for a frame, and the clip and the
  depth test settle the wall after it.
- No resolve code changed, so the existing TAA ghost, flicker and FLIP bounds hold as they were.

Person check, met: the three bounds (each the lavapipe measurement plus about 30%) were approved by the qa-lead (delegated) in `reviews/p4w-pr1020-review.md` ("Golden approvals").

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch-p4w-1020-ruling.md` row 4: MARK; built in #1020 (`180c614bf`, squash tree = the restamped head `86637805`'s), reviewed in `reviews/p4w-pr1020-review.md` (its conditions met); its three bounds approved (qa-lead, delegated) there; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", not resumed, cargo deny run) with the rule (d) restamps at `223b092b` and `86637805` (`ci-logs/p4w/batch-restamp-223b092b.log`, `ci-logs/p4w/batch-restamp2-86637805-web-storage.log`). Every dependency is `done`.

### POST-26 One masked-card golden for both history formats

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | POST-24 | done |

**Goal.** Filed by the #932 review (`reviews/p4m-pr932-review.md`, F2). While auto-exposure
adapts, the compact history (Rg11b10Ufloat) lags the Rgba16Float one by one code on flat ground.
On the masked-card scene at frame 11, that is 7,490 pixels, and FLIP 0.0142 between the two
images, so POST-24 added `masked_card_rgba16f.png` beside `masked_card.png`. A golden for each
format is a maintenance cost.

**Scope.** Find and remove the compact history's lag, in its rounding or in how exposure scales
it. Then `euc_client`'s `look.rs` compares both formats with one golden, and
`masked_card_rgba16f.png` is deleted. Re-bless `masked_card.png` with the reason in the PR, and
restore its headroom.

**Note (2026-12-11).** The scope's premise was found false: the two formats differ by rounding
noise of the compact history, not a lag (any lag is under 0.1 code), and no change to its
rounding or to the exposure scaling removes it. The Decision Maker chose option (a) of three
(`reviews/post26-golden-ruling.md`): one golden from the compact history, and the Rgba16Float
run compared with it at a measured bound of its own. That is what was built.

**Done when.** One golden, within its bound with either history format; the TAA FLIP, flicker
and ghost bounds hold; `cargo run -p xtask -- ci` passes.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md) (TAA), POST-24.

**Built.** Built to `reviews/post26-golden-ruling.md` (C1 to C9).
- Measured on lavapipe at frames 8 to 11 of the masked-card scene: the formats differ by ±1 sRGB
  code on 6,800 to 8,900 pixel channels a frame (frame 11: 4,168 channels at −1 and 5,472 at +1;
  POST-24's 7,490 counted pixels), with a mean difference of 0.03 to 0.12 codes. Rg11b10Ufloat
  rounds radiance by up to 0.78% in red and green and 1.56% in blue, about half a code and a
  code at the ground's code 150. The sign follows the channel and the grey level, not time. A
  dead-band change (a history within n half steps of the current value no longer stays put)
  took FLIP from 0.0142 to 0.0146, and was reverted.
- `masked_card.png` is re-blessed from the compact history in a commit of its own (it was last
  blessed before POST-24's resolve change; nothing here moves pixels), and
  `masked_card_rgba16f.png` is deleted.
- `look.rs`: `against_golden` takes its bound (`GOLDEN_FLIP`, 0.01, for every existing call)
  and prints it, and blesses only a run held to 0.01. Each masked-card run asserts the colour
  history it used, by the `post.taa` pair's bytes (131,072 compact, 262,144 Rgba16Float at
  128 × 128), and picks its bound from that: a forced Rgba16Float run that fell back to the
  compact history fails, and so does a compact run on a driver that cannot draw to
  Rg11b10Ufloat.
- Against the one golden: the compact run FLIP mean 0, p99 0, max 0 (bound 0.01); the
  Rgba16Float run 0.0142, p99 0.044, max 0.048 (bound `MASKED_CARD_FULL_HISTORY_FLIP`, 0.019,
  the measurement times 1.3 rounded up at two significant figures).
- `MASKED_EDGE_VARIANCE` (200; 153 and 153 measured) and `SEAM_VARIANCE` (3) are unchanged and
  asserted for both formats (seam 2.19 and 2.19). The TAA bounds hold,
  re-measured on lavapipe at this head (no TAA code changed): native thin wires FLIP 0.0179
  (bound 0.020), flicker 0.00063 (0.0017), luma spread 0.0020 (0.0052); native moving wire
  ghost 0.0054 (0.01), FLIP 0.0076 (0.0091); native pan FLIP 0.0226 (0.027); every TAAU score
  beats bilinear at 0.67 and 0.5; and POST-25's slide.

Person check, met: the re-blessed golden and the 0.019 bound were approved by the qa-lead
(delegated) in `reviews/p4w-pr1020-review.md` ("Golden approvals"), as the ruling's C2 approved
in advance.

Standing rule:
- C9: a change that moves either history path's pixels re-measures the cross bound beside its
  re-bless.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch-p4w-1020-ruling.md` row 5: MARK; built in #1020 (`180c614bf`, squash tree = the restamped head `86637805`'s), reviewed in `reviews/p4w-pr1020-review.md` (its conditions met); the golden and the 0.019 bound approved (qa-lead, delegated) there, to `reviews/post26-golden-ruling.md`; on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", not resumed, cargo deny run) with the rule (d) restamps at `223b092b` and `86637805` (`ci-logs/p4w/batch-restamp-223b092b.log`, `ci-logs/p4w/batch-restamp2-86637805-web-storage.log`). Every dependency is `done`.

### POST-27 Fog, cluster and cloud dispatches cover only the render rectangle

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POST-18 | done |

**Goal.** Filed by the POST-18 done ruling (`reviews/done-sweep/batch42-ruling-a.md` R2, F2),
from POST-18's named follow-up. Since POST-18, render-size targets are allocated at the largest
DRS scale, and the fog, light-cluster and cloud grids and their dispatches still cover the whole
allocation. At scale 0.5 that is up to 4× the work of the drawn rectangle, exactly when DRS is
shedding GPU time. After this WP those dispatches cover the columns and rows the current
rectangle needs, and a step still allocates nothing.

**Read first.** POST-18 (its Choices: the HZB over the allocation, clouds past the rectangle not
marched); `VIEW_WGSL`'s `render_texel` and `render_uv`; `euc_env_render` fog and clouds;
`euc_lighting` clusters.

**Change.** Dispatch sizes from the frame's rectangle, not from the allocation, in fog, clusters
and clouds. Histories that are read through last frame's rectangle stay correct across a step.

**Tests.** On lavapipe, a sweep from 1 to 0.5 and back allocates nothing after the first pass
(POST-18's tests unchanged). At 0.5 the fog, cluster and cloud dispatch counts are those of the
rectangle. A frame at 75% is byte for byte the same whether reached by the sweep or set directly.

**Done when.** `cargo test -p euc_renderer -p euc_post --features euc_post/tools`;
`cargo test -p euc_lighting -p euc_env_render`; `cargo run -p xtask -- ci`. VER-20's POST-18 line
is re-timed.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md) (dynamic resolution),
[renderer.md](../../modules/rendering/renderer.md) (render targets at the largest scale).

**Built.** The grids keep covering the allocation; their dispatches cover the rectangle:
- Fog (`euc_env_render`): the light and integrate passes dispatch `FroxelGrid::drawn(width,
  height)`, the columns and rows over the rectangle and one more each, with every slice;
  `FogOutputs::dispatched` reports it.
- Clusters (`euc_lighting`): `lighting.clusters` dispatches `ClusterGrid::drawn`, and
  `build_clusters` takes the drawn columns and rows from `u_view.viewport` and the tile size and
  maps its invocation onto the grid's index; `LightingStats::cluster_froxels` counts them.
- Clouds (`euc_env_render`): the march dispatches the texels over the rectangle, the ones
  `cs_clouds` already drew; `CloudOutputs::dispatched` reports it.

Tests on lavapipe (64-pixel view, clusters 8 pixels a tile):
`at_half_scale_fog_clusters_and_clouds_dispatch_only_the_render_rectangle` (at 1.0 every dispatch
is its whole grid; at 0.5 fog `[3, 3, 64]` of `[4, 4, 64]`, clusters 4 × 4 × 32 of 8 × 8 × 32,
clouds 8 × 8 of 16 × 16; the built froxels hold exactly the lights `assign_lights` gives a native
32-pixel view, which fails if the shader writes its invocation index instead of the grid's) and
`a_frame_is_the_same_reached_by_a_sweep_or_set` (fog and clouds, no histories: at 75% and at 50%,
after a sweep that drew larger frames just before, the rectangle of the lit HDR equals the frame
set to that scale from the start, texel for texel). POST-18's sweep tests pass unchanged
(`a_scale_sweep_keeps_the_lit_scene_and_its_histories`, `a_scale_sweep_allocates_nothing_after_the_first_pass`,
`dynamic_resolution_sweeps_without_allocating`).

Choices made:
- **The fog fills one more column and row than the rectangle covers.** The forward fog lookup
  (`fwd_fog_at`) samples the integrated volume bilinearly, so a pixel near the rectangle's right
  or bottom edge reads the next froxel; the history filter does too. That froxel is computed as
  POST-18 left it (its pixel clamped to the rectangle's edge). At a 1080p allocation and 0.5 that is 61 of 120
  columns rather than 60. The identity test did not tell the two apart on a 64-pixel view, so the
  extra column is kept on the reading of the shaders rather than on a failing test.
- **Clusters take no extra column**: they are read by pixel (`fwd_froxel`), never filtered.
- **The extent is derived in the shader** from `u_view.viewport` and the tile, with the same
  integer formula as `ClusterGrid::drawn`, rather than a new uniform lane.
- The fog's material inject dispatches (one per volume over its own froxel range) and lighting's
  forward volume are unchanged: the WP names the fog, cluster and cloud passes.

Still open:
- Person check: (Delegated, Decision Maker, 2026-12-11: carried to VER-20, sweep-all-d-ruling row 10.) VER-20's POST-18 line is re-timed on the reference GPU (4K, DRS held at 0.5):
  the fog, cluster and cloud passes against the same passes at a native 0.5 render size. Nothing
  here was timed; the dispatch counts are what changed.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 10: MARK WITH CARRY (VER-20); built in #958 (`81064cd0`); retro read in this ruling; the re-timing carried to VER-20; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

### POST-28 Colour-vision filters: hue-preserving range, a simulation severity, tritan checked

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POST-02 | done |

**Goal.** Filed by delegated review (Decision Maker, 2026-12-08, `reviews/done-sweep/post02-q7-post16-ruling.md` part 1, question 7). The
colour-vision correction keeps the hue it creates, authors can simulate anomalous vision as well as
dichromacy, and the tritan simulation is checked against a second model.

**Scope.**
- (a) Replace the per-channel clamp after the filter matrix, on the CPU reference and in the
  tonemap pass, with one hue-preserving range step: when a channel is below 0, mix towards the
  colour's Rec.709 luminance just enough that the least channel is 0; then, when a channel is above
  1, scale the colour by 1 over its largest channel. The filter matrix stays one 3x3. This changes
  output, so the CPU reference,
  `colour_filters_apply_their_matrix_and_the_setting_turns_them_on` and the packet's clip 4 notes
  change with it.
- (b) `r.post.colorblind_simulation_severity` (Float 0.1..1, default 1, session scope), using
  Machado's published severity matrices, interpolated between the 0.1 steps. Declare it in
  `post-upscaling.settings.ron`, without `live: true` until read.
- (c) A CPU comparison of Machado's tritan simulation with Brettel, Viénot and Mollon (1997) over
  the packet's tritan clips. Keep Machado unless the two disagree visibly; if they do, add the
  two-plane Brettel tritan as the simulation, with its per-pixel choice.
- (d) Cite Fidaner, Lin and Ozguven (2005) on the protan and deutan shift in `access.rs`
  (`correction`), and say the tritan shift is the engine's own.

**Tests.** Hue (the CPU hue angle in a perceptual space such as Oklab) is kept within a stated bound
for saturated primaries through each correction; greys stay grey; the GPU matches the CPU; severity 1
equals today's matrices, and severity 0 is the identity.

**Done when.** `cargo test -p euc_post`, `cargo run -p xtask -- check-settings`, `cargo run -p xtask
-- ci`.

**Review.** The renderer owner. No per-type shift is tuned here (POST-29).

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md); the
[accessibility review packet](../../modules/rendering/reviews/post-accessibility.md), question 7.

**Built.** (a) `access::fit_range` replaces the clamp after the filter on the CPU
(`ColorFilter::apply`) and in `fs_tonemap` (`fit_range` in WGSL): below 0 the colour mixes towards
its Rec.709 luminance until its least channel is 0 (black when the luminance is not above 0), then
above 1 it scales by 1 over its largest channel. Over the six primaries and secondaries through each
full-strength correction the Oklab hue moves at most 5.1° (bound 6°) where the clamp moved it 21°,
greys stay grey and the mix keeps luminance (`the_range_step_keeps_the_hue_the_correction_makes`).
(b) `r.post.colorblind_simulation_severity` (Float 0.1..1, default 1, Session, `live: true`: the
stack reads it) and `ColorVision::simulation(severity)`: Machado's published protanomaly and
deuteranomaly tables at the 0.1 steps (`MACHADO_PROTAN`, `MACHADO_DEUTAN`, taken from the
authors' table as colorspacious 1.1.2 reproduces it, whose 1.0 rows are the matrices the engine had),
interpolated linearly; severity 1 equals the old matrices and 0 is the identity
(`severity_runs_from_the_identity_to_full_dichromacy`). (c) `brettel_tritan` builds Brettel,
Viénot and Mollon's two half-planes from published constants (sRGB to XYZ, Hunt-Pointer-Estevez
cones scaled to white, CIE 1931 2° at 485 and 660 nm). Over clip 2 and the primaries Machado's
tritan is up to 0.106 Oklab from Brettel's (green), with purple, yellow and green 34° to 41° of hue
away, and its determinant is 0.24 where a dichromat's projection is flat; Brettel keeps to two
hues. That is a visible disagreement, so the tritan simulation is now Brettel's with its per-pixel
choice, mixed with the image below severity 1 (`tritan_machado_and_brettel_disagree_visibly`). The
correction stays on Machado's full-severity matrices, as ruled. The filter is one matrix a plane
(the correction folded in), with the separation carried in the three filter rows' `w`; the post
uniforms grew from 272 to 320 bytes for the second plane. (d) `ColorVision::correction`'s doc cites
Fidaner, Lin and Ozguven (2005) for the protan and deutan shift and says the tritan shift is the
engine's own. The GPU matches the CPU on lavapipe, deutan with a green pushed out of range and
Brettel's tritan at severity 0.5 with one pixel on each plane
(`colour_filters_apply_their_matrix_and_the_setting_turns_them_on`). The packet's colour-vision
section, clip 4 and how-to-reproduce notes are updated.

Still open:
- (Delegated, Decision Maker, 2026-12-11, as renderer owner: approved, Brettel's tritan and the mix below 1 included; sweep-all-d-ruling P2.) The renderer owner's review, including Brettel's tritan in place of Machado's, and severity below
  1 for tritan as a mix with the image rather than a published anomalous-tritan model.
- `post_get_stack` does not report the severity yet; its output schema is unchanged here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 11: MARK; built in #998 (`775df508`); retro read and the renderer owner's review in this ruling (P2); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

### POST-29 Colour-vision correction: a test with people who have each kind

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | POST-28 | blocked: needs a person to run a study with protan, deutan and tritan participants |

**Ruling (delegated, Decision Maker, 2026-12-19, `reviews/post20-29-ruling.md`).** Blocked until
a person runs the study; an agent cannot. The stimuli and a blank record are POST-33, which does
not unblock this WP.

**Goal.** Filed by delegated review (Decision Maker, 2026-12-08, `reviews/done-sweep/post02-q7-post16-ruling.md` part 1, question 7e).
Evidence that the correction helps, or does not, before any game calls it tested or its defaults or
shifts change.

**Scope.**
- People with protan, deutan and tritan vision, both dichromats and anomalous trichromats where
  they can be found, use the packet's clips 1, 2 and 5 and a game-like HUD scene.
- They do it with the filter off and at strengths 0.25, 0.5 and 1, on a display named in the
  record.
- The record holds discrimination (same or different, and naming), comfort and naturalness, and
  the strength each person prefers.

**Done when.** The results and any change to the 0.7 shifts, the strength default or the help text
are recorded in the packet's reviewer's record and here, by a person.

**Review.** A person owns it. No agent records a verdict or claims a result, and a delegated review
cannot close it.

**Spec.** The [accessibility review packet](../../modules/rendering/reviews/post-accessibility.md),
question 7.

### POST-30 Bright lit surfaces keep their colour on WebGPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | VER-32 | done |

**Goal.** Filed by `reviews/ver32-webgpu-bug-ruling.md`. On WebGPU in headless Chromium
(SwiftShader), the brightest channel of the brightest pixels collapses: the 3D fixture's sunlit
red face draws (12,101,88) instead of about (201,108,98), and the sphere's highlight draws
(169,195,72) instead of (198,214,233) (the ruling's figures; the smoke judges its check points
against `NATIVE_COLOURS`: the highlight point at (446,186) is (181,199,232) natively). Validation reports 0 errors, and the native web profile does
not reproduce it. Afterwards, HDR values up to and beyond the largest finite half float, and
non-finite ones, go through the post chain to a defined, hue-keeping result on every history format
a device can choose, and the 3D smoke draws those regions within 8 of native.

**Read first.** The ruling above; `ci-logs/p4w-large/ver32/`; post-upscaling.md (TAA, bloom,
exposure, tonemap and LUT sections) and POST-23; `euc_post/src/shaders.rs` (`proxy_at`,
`grade_proxy`, `COMPACT_ROUND_WGSL`, `BLOOM_WGSL`, `COMPOSITE_WGSL`, the LUT bake, `agx`);
`taa_history_format`; `euc_rhi/src/caps.rs`; RHI-35's "Limits of the audit".

**Change.** `euc_post` (expected). If step 1 places the fault upstream of post, in the deferred
resolve or clustered lighting (`euc_renderer`, `euc_lighting`) or in the RHI, the fix goes there
under this id, and that module's spec and progress row move with it. If the fix is outside those
crates or over M, stop and ask.

**Steps.**
1. Localise it, cheapest first:
   - Log the page device's `Caps` flags once at start (the fixture only) and diff them against
     the native web profile's.
   - Run native with the page's caps: `rg11b10_renderable` off (history in `Rgba16Float`), and
     any other flag the diff shows. If it reproduces natively, the rest of the work is browser-free.
   - Otherwise bisect on the page with the post settings: `r.post.debug_view` history (forces
     `Rgba16Float`), `r.post.bloom` off, `r.post.tonemapper` other than AgX, `r.post.upscaler`
     off/TAA, exposure fixed, render scale 1.
   - Read back the HDR target post receives on the page, at the red face's point, to settle
     whether the value is already non-finite there.
   - Record each run (settings, point colours) in the PR.
2. Fix the cause. Also make post's entry robust whatever the cause: a non-finite HDR input
   channel never reaches history, bloom or the proxy (NaN to 0, +Inf to the largest finite value
   of the format it is written to). State this rule in post-upscaling.md. Every history format
   applies it, not only the compact one.
3. Native goldens stay as they are. If the fix moves one (a real engine bug that also showed
   natively), the change is named in the PR and a person approves the new golden.
4. Empty VER-32's `known_bad: POST-30` list.

**Tests.**
- `bright_and_non_finite_hdr_keeps_its_hue_through_post` (euc_post `tests/gpu.rs`). A generated
  HDR image of per-channel ramps, log-spaced from 0.5 to 65504, for an R-dominant, a B-dominant and
  a white hue, plus pixels holding +Inf and NaN in one channel. It runs through the default stack
  (TAA for at least the history length in frames, bloom, auto exposure, AgX by the LUT), once per
  history format (`Rg11b10Ufloat` and `Rgba16Float`), on a device from `DeviceDesc::for_test`
  with the web profile. It asserts:
  - no non-finite value in the history, aux, bloom mips or composite read back;
  - along each ramp, the input's dominant channel stays the output's dominant channel, and
    output luminance does not fall;
  - a channel beyond the largest finite value gives what the largest finite gives;
  - a NaN pixel gives a defined colour and does not spread past TAA's 3×3 neighbourhood.
- A test pinned to the cause, failing at VER-32's head without the fix, browser-free where any
  path reproduces it. If the cause is a WGSL function whose result differs between compilers,
  give it a CPU twin and a test that runs the WGSL beside it at the boundary inputs, as
  `COMPACT_ROUND_WGSL` and `taa_compact_round` do. If no browser-free path reproduces it (a
  Tint or SwiftShader-only behaviour), the PR says so, with step 1's evidence, and the 3D smoke's
  points are the regression guard.
- The 3D smoke (`xtask web-3d`, the 3D fixture on WebGPU): the red face and the sphere
  highlight are within 8 of native; every point passes with the known-bad list empty; 0
  validation errors. Record the FLIP mean of the settled WebGPU image against native lavapipe's in
  the PR (VER-49 sets the threshold).

**Settings.** none.

**Done when.** The tests above pass. The smoke run is in `ci-logs/p4w/post30-*.log` with its
image. `cargo run -p xtask -- ci` passes. post-upscaling.md's Implementation status and post's
`progress.md` row name the non-finite rule.

**Review.** The robustness rule is applied at post's entry and in every history format, not only
where this fixture hit it. Nothing hides the symptom downstream (no clamp in tonemap alone that
leaves Inf in history). The pinned test fails without the fix.

**Built.** Step 1 on the page: the device reports `rg11b10_renderable` and `float32_filterable` as native lavapipe does, so the history is `Rg11b10Ufloat` on both and the ruling's lead does not hold; the neutral tonemapper draws the same teal, a 40 000 lux sun draws the red box right and a 20 000 lux sun the highlight; a readback of `scene.hdr` before post found the highlight's blue NaN at (293..295, 122..125) of the render rectangle. Natively, post fed +Inf red drew teal (quiet stack) and black (TAA). The red box's cause (corrected by `reviews/p4w-pr1037-review.md`, Finding A): `scene.hdr`'s red peaks at 26 176, so the lighting store never overflowed there; `post.bloom.0`, an additively blended Rgba16Float, saturates past 65504, which SwiftShader stores as +Inf. The entry rule covers it on every read, but a bloom level can still hold +Inf on such a device, and the test's non-finite scans cannot see that on lavapipe, which stores 65504; POST-31 keeps the bloom chain within half range. Two fixes: post's entry rule (`hdr_finite` on every colour read, every history format) and the lighting resolve's store (`lit_store` on `scene.hdr` and `lighting.gi_source`, in `euc_lighting` under this id). With both, the page's red box draws (200,106,96) and the highlight's check point (183,201,232), its core within 3 of native, and no channel of `scene.hdr` is non-finite. `KNOWN_BAD` is empty. Tests: `the_hdr_entry_rule_matches_its_cpu_twin`, `a_channel_past_a_half_float_keeps_its_hue` (pinned: fails without the rule), `bright_and_non_finite_hdr_keeps_its_hue_through_post` (both history formats, web profile, history, aux, bloom mips and composite read back), `the_resolve_store_rule_sends_inf_and_nan_to_halves` (pinned: fails without it) and `the_resolve_stores_only_what_a_half_float_holds`. Native goldens did not move. Only the pinned compute test guards the lighting fix: with the post rule alone the highlight draws (186,203,224) against native (181,199,232), blue off by 8, within the smoke's tolerance, so the 3D smoke would not catch a regression of the lighting store. Evidence: `ci-logs/p4w-large/post30/`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-a-ruling.md` row 5: MARK WITH CARRY (VER-20: post's GPU time with the entry rule, on POST-18's line); built in #1037 (`1a06c5b99`), reviewed in `reviews/p4w-pr1037-review.md` and `reviews/p4w-pr1037-cover-signoff.md` (their conditions met); the uninstrumented smoke `ci-logs/p4w/post30-6d7d15d01.log` with its image, and the strict `web-storage --full` on the merged tree (`ci-logs/p4w-large/post30/web-storage-full-6d7d15d01.log`); native goldens unchanged; bloom's range is POST-31's; `euc_lighting`'s `captures` passing at the base (10 passed in `ci-logs/p4m/b19-1c2cecae-ci.log`; sweep2-a ruling, Base evidence); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

## Module rules for implementers

1. Every GPU effect has a CPU reference and a GPU test against it.
2. Competitive rules are enforced in code; settings cannot bypass them.
3. Accessibility thresholds are approved by a person, never by an agent.

### POST-31 Bloom's chain stays within half-float range

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | POST-30 | done |

**Goal.** Filed by `reviews/p4w-pr1037-review.md` (condition C3). Bloom's up passes fill
`post.bloom.0` and the other Rgba16Float levels by additive blending, so a bright field (a red of
about 26 000, the 3D web fixture's sunlit face) saturates a level past 65504. A device that stores
overflow as +Inf (SwiftShader, and IEEE-conforming GPUs) then holds +Inf in the level. POST-30's
entry rule makes every read of it defined, but the level itself should hold only finite halves.
Afterwards, no bloom level holds a value past the largest finite half float on any device.

**Read first.** POST-30 and its Built paragraph; the review's Finding A; `euc_post/src/shaders.rs`
(`BLOOM_WGSL`, `COMPOSITE_WGSL`, `HDR_FINITE_WGSL`); the bloom section of post-upscaling.md.

**Change.** `euc_post`. For example, accumulate in exposed units, or make the up pass a
non-blended pass that adds and clamps before the store. The choice and its cost go in the PR.

**Done when.**
- A test drives a field bright enough to saturate a bloom level and reads every level back,
  asserting each value is finite and at most 65504. It fails without the change on an adapter
  that stores overflow as +Inf, or, where no such adapter is available browser-free, it checks
  the pre-store value the shader computes (the PR says which).
- The bloom output for in-range input does not move: the existing bloom tests and native goldens
  pass unchanged, or any moved golden is explained in the PR.
- `bright_and_non_finite_hdr_keeps_its_hue_through_post` still passes on both history formats.

**Spec.** [Post and upscaling](../../modules/rendering/post-upscaling.md), bloom.

**Built.** The chain holds the bloom at an eighth of its value (`BLOOM_CHAIN_SCALE` in `COMMON_WGSL`): `fs_down_first` scales its output and clamps it to 8000, and the composite and the lens's flare and dirt multiply back. The levels stay Rgba16Float and the up passes stay additively blended, but since a level sums at most eight levels (a view now builds at most `BLOOM_MAX_LEVELS`, 8), no level can pass 64 000. A power of two, so the scale is exact in floating point; only values under about 5e-4 lose bits as half-float subnormals. Cost: none in memory, passes or bindings. The first choice, a non-blended up pass that adds the level's own downsample and clamps, needed a second texture per level and took post past its 300 MB limit at 4K (`post_gpu_memory_at_4k`, 310 MB), so it was dropped. Test: `a_bright_field_leaves_every_bloom_level_within_half_range` (web profile, a field of 60 000/26 000/20 000, every `post.bloom.<i>` read back finite and below 65504, and past it in the bloom's own units). It runs on lavapipe, which stores an overflowing half as 65504, so the strict bound is what fails without the change (`post.bloom.0 holds 65504`, checked with the scale set to 1). Every `euc_post` test and golden passes unchanged, `bright_and_non_finite_hdr_keeps_its_hue_through_post` among them on both history formats. One `euc_client` look golden moved: `masked_cards_cut_holes_in_themselves_and_their_shadows` measured FLIP 0.0103 against its 0.01 bound in the PR's affected-crates gate. Its sunlit ground's bloom passes 65504 in the chain, so the old golden held a saturated `post.bloom.0`: the same mean with the scale at 1/2 as at 1/8 (not subnormals), and 0 with the scale at 1 (the old image). Clamping the first level at 8000 without the scale instead moved it to 0.035, so the scale stays. `tests/goldens/masked_card.png` is re-blessed (`EUC_LOOK_BLESS=1`): at most 3 codes a channel apart, mean 0.29, slightly brighter.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-13): `reviews/done-sweep/sweep4-ruling.md` row 3: MARK WITH CARRY (VER-20: the bloom range test on hardware that stores an overflowing half as +Inf); built in #1057 (`58b090058`), reviewed in `reviews/p4w-pr1057-review.md` (APPROVE WITH CONDITIONS; its conditions met: C1 by the segmented gate below, C2 by the browser net smoke there and `ci-logs/p4w/batchA-web-net-gateway-adeab88.log`, `refused_datagram_size=0`); `a_bright_field_leaves_every_bloom_level_within_half_range`, the `euc_post` goldens and `bright_and_non_finite_hdr_keeps_its_hue_through_post` pass in the base, and `euc_client`'s `masked_cards_cut_holes_in_themselves_and_their_shadows` passes on the re-blessed `masked_card.png`, whose move the Decision Maker confirmed in the approval (the old golden held a `post.bloom.0` saturated past 65504); on the green base ci at #1057's head `adeab886b`, segmented (`reviews/done-sweep/sweep4-ruling.md`, "The base"): `ci-logs/p4w/batchA-affected-adeab88.log` (`xtask ci --affected --base origin/main` with `EUC_REQUIRE_GPU=1`; a change outside the crates, so every crate tested; every step from lockfile through the build plan check passed, the test step with the Khronos validation layer on; Miri skipped as not installed, which `xtask miri` allows when the change touches none of its paths; it stopped at the provenance check, which needs the full history, in a shallow clone), then `ci-logs/p4w/batchA-tail-adeab88.log` (provenance check through wasm tests at the same HEAD, each step's own ok line; browser smoke and browser net smoke in Chrome, 37 wasm tests) and `ci-logs/p4w/batchA-deny-adeab88.log` (cargo deny: advisories, bans, licences and sources ok); main `58b090058`'s tree differs from `adeab886b`'s only by #1058's docs, whose readers the marking's gate ran. Every dependency is `done`.

Still open:
- Whether to pre-expose the HDR target (scale the scene by the exposure before bloom) instead of scaling the chain by a fixed eighth; the #1057 review's F3, part 2 (reviews/p4w-pr1060-review.md, F3 row).

### POST-32 The capture copy carries the usage its view needs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Goal.** Filed for the Decision Maker under RHI-40's rule that errors the newer validation layer
finds get fixed or filed, never filtered. With the 1.4.304 layer, the full ci at main c4ddb964
(`ci-logs/dm/main-c4ddb964-full-ci.log`) logs `VUID-VkImageViewCreateInfo-image-04441` on
`post.capture.Final`: the capture copy is created with `COPY_SRC | COPY_DST` only, and a view is
then made of it, which needs a sampled (or other view) usage. It comes from `euc_verify`'s
`surface_contract` test `every_tool_example_runs_in_a_fresh_session`, which still passes. #1055's
full ci shows it too. Afterwards, no capture copy is viewed without a usage that allows it, and
the layer logs no error for it.

**Read first.** RHI-40 and `reviews/rhi40-fix-ruling.md`; `euc_post/src/feature.rs` (the capture
copy in the `post.capture` hook) and `agent_surface.rs` (`post_capture`); `euc_rhi`'s texture
usage and view creation.

**Change.** `euc_post`, and `euc_rhi` only if the view is made there. Give the capture copy the
usage its view needs (likely `TextureUsage::SAMPLED`), or read it back without a view. Consider
making `every_tool_example_runs_in_a_fresh_session`, or the capture tool test, fail when the
validation layer reports an error during the run; the choice goes in the PR.

**Done when.**
- A ci run on the 1.4.304 layer logs no `VUID-VkImageViewCreateInfo-image-04441` for any
  `post.capture.*` image.
- A test fails without the change: either it reads the capture's usage and asserts the view's
  needs are met, or it fails on the validation error (the PR says which).
- The capture tools' existing tests pass unchanged.

**Built (review).** The view was the RHI's, not the post feature's: `Device::create_texture` made a whole-texture view for every texture, and Vulkan forbids a view of an image with no sampled, storage or attachment usage. `TextureUsage::has_view_usage` now decides it: a copy-only texture such as `post.capture.<stage>` (and `euc_lighting`'s copy-only capture targets) gets no default view, and a bind group that binds one is refused by name before wgpu sees it. Copies in and out, and `read_texture`, need no view. The capture copy keeps `COPY_SRC | COPY_DST`, so no usage was added. Test: `euc_rhi`'s `a_copy_only_texture_gets_no_view_and_still_copies` (no default view, the copy and readback match, no wgpu validation error); it fails with views made for every texture. With the 1.4.304 layer, `euc_verify`'s `every_tool_example_runs_in_a_fresh_session` logged `VUID-VkImageViewCreateInfo-image-04441` on `post.capture.Final` three times without the change and none with it. The test was not made to fail on a layer error: the layer's messages go to the log, not to `take_validation_errors`, and catching them is RHI work of its own. `euc_rhi`'s tests (CTS 465 included) pass.

**Spec.** [Post and upscaling](../../modules/rendering/post-upscaling.md), capture tools.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-14): `reviews/done-sweep/sweep7-ruling.md` row 5: MARK; built in #1076 (`b1f83e628`, the squash of PR head `47198d2ff`, whose tree `be01d689` equals the squash's), reviewed in `reviews/p4m-pr1076-review.md` (APPROVE; the protected-file sign-off for `euc_rhi`). Its gate, `ci-logs/p4m/post32/gate-47198d2f.log`, is a full `xtask ci` of that tree: plain `ci ok`, parallel on the 1.4.304 layer, 0 VUID and 0 SIGSEGV where main `d446d36a0`'s ci logged 04441 on `post.capture.Final`; `a_copy_only_texture_gets_no_view_and_still_copies` (it fails with a view for every texture) and `every_tool_example_runs_in_a_fresh_session` pass. Main then moved only by #1077 (docs). The review's follow-up is RHI-41 (todo): layer errors into the device's log, and `make_view` refusing a copy-only texture.

### POST-33 Colour-vision study materials

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | POST-28 | done |

**Goal.** Filed by `reviews/post20-29-ruling.md`. A person can run POST-29 without an engineer:
every stimulus exists, with a blank record.

**Scope.** Generated sRGB PNGs (no game content) of clips 1, 2 and 5 and a HUD-like panel, with
the filter off and each correction at 0.25, 0.5 and 1, made through `ColorFilter::apply` (POST-28
holds the GPU to it) or the GPU path; same/different pairs; a trial order from a stated seed. A
test checks determinism and that strength 0 is the identity. The implementer picks an `euc_post`
example or colour-filter arguments and a clip scene for `post_capture`.

**Packet.** A "Running POST-29" section: the materials, POST-29's conditions unchanged, and a
blank table (participant code, never a name; type and how it was found; display; POST-29's
measures).

**Not in scope.** Recruitment, consent, data protection and classifying participants: the person
running the study owns them. No agent drafts a verdict or fills in the table. This WP does not
unblock POST-29.

**Review.** The renderer owner (a delegated review may approve it, since it is tooling).

**Spec.** [Post and upscaling](../../modules/rendering/post-upscaling.md) (accessibility);
`docs/game-engine/modules/rendering/reviews/post-accessibility.md`.

**Built.** `euc_post::study` draws every stimulus in code from flat shapes in eight named sRGB
colours (no game content) and puts each pixel through `ColorFilter::apply`, the CPU reference
POST-28 holds the tonemap pass to: 8-bit sRGB is decoded to linear display RGB, filtered (the
correction, then `fit_range`) and encoded back. No GPU is needed. The `colour_vision_study`
example writes the materials:

```text
cargo run --release -p euc_post --example colour_vision_study [-- --out DIR] [--seed N]
```

The folder defaults to `engine/target/colour-vision-study` (outside git; 233 files, 1.5 MB) and
the seed to `STUDY_SEED` = 33. The images are not checked in: they are made on demand, the same
bytes on every run. The materials: `stimuli/<scene>/<condition>.png` for clip 1 (red, green,
brown and orange as swatches, health bars, chips and map markers), clip 2 (blue against purple,
yellow against pink, and each as markers on the other) and a HUD-like panel (bars, pips, status
squares, a minimap and team chips), each with the filter off and with each correction at 0.25,
0.5 and 1 (ten conditions); `clip5/<type>.png`, clip 5 as one sheet a correction, clips 1 and 2
under off, 0.25, 0.5 and 1 from top to bottom; `pairs/<pair>/<condition>.png`, two patches on a
mid grey for sixteen same/different pairs (eight a person with that vision may confuse, such as
red-green, green-brown, blue-purple and yellow-pink, and eight of one colour twice);
`reference/<scene>/<condition>-seen-<type>.png`, for the person running the study and not a
stimulus, each of a type's conditions through that type's simulation at full severity, as clip 1
asks; `trials-<type>.csv`, each pair under each of that type's four conditions once (64 trials),
in a Fisher-Yates order driven by SplitMix64 from the seed and the type, with the answer key; and
`README.txt`, which states the command, the seed and the layout. No filter shift, default, help
text or claim changed. The packet has a "Running POST-29" section with the materials, POST-29's
conditions as written and a blank results table.

**Tests.** In `euc_post::study`: `the_materials_are_deterministic` (two runs give equal files, and
another seed changes only the trial orders and the readme), `strength_zero_is_the_identity` (each
correction at strength 0, and the filter off, gives the unfiltered bytes for every scene, and each
studied strength changes clip 1), `a_trial_order_is_each_trial_once` (every pair under each of a
type's conditions once, half of them same, shuffled, and a different order for each type) and
`a_same_pair_stays_the_same_under_every_filter`. The example was run twice; the outputs match
byte for byte.

Still open:
- The renderer owner's review (a delegated review may approve it, since it is tooling).
- The pair images always put the first colour on the left; the trial order does not swap sides.
  A person running the study who wants sides counterbalanced can ask for it.
- The bytes are the same from run to run on one machine; `srgb_encode` and `srgb_decode` use
  `powf`, so another platform's maths library could move a value by one step. The README's seed
  and command, not the files, are the record.
- POST-29 stays blocked on a person: no participant has seen these materials, and no agent
  drafts a verdict or fills in the table.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/done-sweep/sweep11-ruling.md`. Approved as study tooling only. POST-29 stays blocked on a person. Base: main `b7a0eda19`, gated as `73a1cd775` (same tree, `7a5468ad`). Every dependency is `done`.

### POST-34 TAAU at 33%, and every upscaler compared on the quality scenes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | POST-06 | done |

**Goal.** `r.post.scale` and `TAAU_CAPS` allow 33%, and no test covers it. FSR 1 and TAAU have
never been scored on the same scenes. This WP adds both as tests, so POST-19's trigger and
POST-10's evaluation have a standing measure. It changes no shader, setting or default.

**Change.** `euc_post/tests/gpu.rs` only: a helper that renders each scene's supersampled
reference once per scale and scores TAAU, `fsr` and bilinear against it. Docs: the table in
the module spec's Implementation status.

**Tests.**
- `taau_quality_at_33_percent`: thin wires and pan each within its lavapipe measurement plus
  about 30% and at most 0.8 times bilinear (measured 0.50x, 0.54x); the moving wire within the
  spec's 1% ghost bound and 1.1 times bilinear (not better there: the known thin-feature
  limit, said in a comment).
- `upscalers_compared_on_the_quality_scenes`: at 67% and 50%, FSR 1 on thin wires and pan
  within its measurement plus about 30% and at most 0.8 times bilinear; its moving-wire ghost
  within 1%; FSR held at its 50% floor when asked for 33%; the table printed (`eprintln!`).
- Every existing test passes unchanged.

**Done when.** `cargo test -p euc_post --test gpu` on lavapipe; `cargo run -p xtask -- ci`.
Render each reference once; the added GPU time stays near two minutes in debug.

**Review.** Bounds are measurements plus about 30% (Person check: carried to VER-23 for a real
GPU). No spec ceiling is added or changed; the test table may gain a measured 33% note only.

Record, not fix: FSR 1 at 50% scores worse than bilinear on the moving wire (0.0129 against
0.0084). Name it in the PR as a follow-up for a person to weigh.

**Spec.** Testing and acceptance criteria (Golden quality); What to build items 2 and 3.

Filed by the delegated ruling `reviews/p5-xl-rendering-ruling.md` (Decision Maker, 2026-12-19).

**Built (review).** Tests only, in `euc_post/tests/gpu.rs`; no shader, setting or default
changed. `compare_upscalers(scene, scale, frames)` renders the scene's 16x supersampled
reference once, then scores TAAU, FSR 1 (`r.post.upscaler = "fsr"`, TAA at the render size)
and the bilinear fallback against it with POST-03's `score`; at FSR's 50% floor it also scores
FSR asked for 33%. `print_table` prints the comparison as a Markdown table. The existing TAAU
tests and their comments are unchanged: their comments lag main (0.0172 there for thin wires
at 67%, 0.0159 measured now), left as rule 1 asks.

**Tests.** On lavapipe (llvmpipe, Mesa 25.2.8, LLVM 20.1.2), debug build, mean FLIP over the
last 8 frames, ghost the share of pixels more than 0.1 luma off; the same numbers as the
ruling's probe in every cell:

| Scene | Scale | TAAU | FSR 1 | Bilinear |
|---|---|---|---|---|
| Thin wires | 67% | 0.0159 | 0.0178 | 0.0375 |
| Thin wires | 50% | 0.0246 | 0.0336 | 0.0552 |
| Thin wires | 33% | 0.0434 | 0.0336 (held at 50%) | 0.0876 |
| Pan | 67% | 0.0289 | 0.0298 | 0.0396 |
| Pan | 50% | 0.0332 | 0.0404 | 0.0540 |
| Pan | 33% | 0.0422 | 0.0404 (held at 50%) | 0.0781 |
| Moving wire | 67% | 0.0079, ghost 0.69% | 0.0076, 0.73% | 0.0086, 0.81% |
| Moving wire | 50% | 0.0062, ghost 0.37% | 0.0129, 0.27% | 0.0084, 0.79% |
| Moving wire | 33% | 0.0087, ghost 0.74% | 0.0129, 0.27% (held at 50%) | 0.0085, 0.78% |

- `taau_quality_at_33_percent`: thin wires at most 0.056 (measured 0.0434) and 0.8 times
  bilinear (0.50x); pan at most 0.055 (0.0422) and 0.8 times bilinear (0.54x); the moving
  wire's ghost at most 1% (0.74%) and its FLIP at most 1.1 times bilinear (1.02x).
- `upscalers_compared_on_the_quality_scenes`: FSR 1 on thin wires at most 0.023 at 67%
  (0.0178) and 0.044 at 50% (0.0336), on pan at most 0.039 (0.0298) and 0.053 (0.0404), each at
  most 0.8 times bilinear (0.47x, 0.61x, 0.75x, 0.75x); its moving-wire ghost at most 1% (0.73%,
  0.27%); asked for 33%, FSR's scores equal its 50% ones on all three scenes.
- The two tests take about 120 s together on 4 cores; `cargo test -p euc_post --test gpu`
  passed twice in a row.

Still open:
- Person check: the bounds are lavapipe measurements plus about 30%; a run on a real GPU
  confirms them (carried to VER-23).
- Follow-up for a person to weigh, recorded and not fixed: FSR 1 at 50% scores worse than
  bilinear on the moving wire (0.0129 against 0.0084).

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1123. Its bounds are lavapipe measurements; the real GPU run is carried to VER-23. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### POST-35 Plain nearest and bilinear upscaling, and a colour limit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POST-06 | review |

**Goal.** Filed from engine feedback by a game built on the engine. A deliberate low-resolution 3D look had no plain
way to enlarge the picture: every upscaler smooths or sharpens, over jittered frames.

**Scope.** `nearest` and `bilinear` as built-in values of `r.post.upscaler`, with no TAA, jitter or
sharpening; `ColorLimit` with `r.post.color_levels` and `r.post.color_dither`, off by default.

**Tests.** `plain_upscalers_only_enlarge`, `plain_upscalers_draw_an_edge_the_same_every_frame`,
`the_colour_limit_matches_its_cpu_reference`, `the_colour_limit_keeps_black_white_and_the_mean`.

**Done when.** `cargo test -p euc_post`; `cargo test -p euc_settings`; `cargo run -p xtask -- ci`.

**Review.** The default stack draws what it drew: its goldens and quality bounds are unchanged. The
look on a real display is unchecked: the tests ran on a software renderer.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md); POST-06.

**Built (review).** As scoped. The names are reserved: a plugin called `nearest` or `bilinear` is
not picked. The scale's lower limit for the two is 0.05 when forced; `r.post.scale` keeps its 0.33.

### POST-36 A light bloom for phones

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | POST-31, VER-75 | review |

**Goal.** On the Pixel 6 bloom took about 32 of the 95 ms a frame at Phone (VER-75): it runs at the
output's size, and reads about 15 samples for each of its two million pixels.

**Built.** `r.post.bloom_light`, on at the Phone preset only. The chain starts at a quarter of the
output on each axis instead of a half, with one level fewer. Its first level is a tent over 8 by 8
pixels in 16 taps, each texel over exactly 4 by 4 of them whatever the output's size. One pass of four
bilinear samples (`post.bloom.soften`) then blurs it, the smaller levels are added to that, and the
composite reads it with four samples instead of nine: about 6 samples a pixel. The widest level is the
same; the glow loses its finest one. The flare and the dirt read the same blurred level, a quarter of the
output, and divide by the levels it holds.

A first version used the full chain's 13 taps and one composite sample, about 3 samples a pixel. The
review found that a small highlight's glow then swung by 40% to 180% as it moved by whole pixels. The
second stretched the first level over the whole output, so where 4 did not divide a side the taps
drifted off the pixels' corners and the glow around a tiny light still swung by up to 1.8 times; it also
had no `soften` pass, and such a light had a faint square around it.

**Tests.** `light_bloom_spreads_a_bright_pixel` holds its energy and falloff to the bounds of the full
one; `light_bloom_holds_as_a_highlight_moves` and `light_bloom_holds_on_a_canvas_4_does_not_divide`;
`light_bloom_leaves_the_flare_as_bright`.

**Ruling (the Decision Maker, 2026-12-24, not Ollie).** Approved to merge once the flare's
brightness and the first version's swing were fixed; both are.

**The look (the Decision Maker, 2026-12-24, not Ollie).** Approved with the alignment and the `soften` pass, once the same
pictures met three limits, which they do: a night town at 721 x 1339 and render scale 0.5, a highlight
about 5 pixels wide moving slowly for 32 frames across, then down at 720 x 1339, on a software GPU. In
levels of 255 added by the glow:

| | Full | Light before | Light now |
|---|---|---|---|
| Largest change in one frame 4 to 9 pixels out, across | 5.9 | 10.1 | 6.1 |
| The same, down | 3.5 | not taken | 3.5 |
| Steepest drop a pixel outside the light, across (up, right) | 10.7, 15.0 | 18.3, 23.7 | 8.0, 8.7 |
| The same, down (up, right) | 10.0, 11.7 | not taken | 8.3, 8.0 |

No square shows at twice the size.

**Measured on a Pixel 6** (Ollie, 2026-12-24), as the ruling asked before `done`: with the added pass Phone
runs at 42.2 frames a second with a median of 22.2 ms, the same as without it. The limits were 40 and
22.2 ms. Nothing else is owed.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md), "Implementation status".

### POST-37 A look the player's settings cannot undo

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | POST-35 | review |

**Goal.** Filed from engine feedback by a game built on the engine: `upscale.upscaler` and
`color_limit` set on the post stack while a game starts were put back when the client applied the
player's settings, with no word, while `force_render_scale` stayed.

**Scope.** `PostHandle::force_upscaler` and `PostHandle::force_color_limit`, beside
`force_render_scale`, and a row in `docs/what-to-use.md` that names `Client::on_settings_applied` for a
style that should follow the settings.

**Tests.** `a_forced_look_outlives_the_players_settings`.

**Done when.** `cargo test -p euc_post`; `cargo run -p xtask -- ci`.

**Review.** With nothing forced, every view draws what it drew. A game that forces a look leaves the
matching rows out of its Settings screen, since they no longer do anything.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md); POST-35, KERN-29.

**Built (review).** As scoped.

### POST-38 No trail of dots behind a moving shadow

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | POST-14 | review |

**Goal.** Filed from engine feedback by a game built on the engine: under a low sun a walking
character's shadow has dots along its edges with TAAU, at any render scale, and none with `nearest`.

**Scope.** What sets the thin-feature lock in `fs_taa`. No new setting and no new history.

**Tests.** `euc_client`'s `tests/moving_shadows.rs` (`a_moving_shadow_leaves_no_trail_of_dots`: 462, 369,
692 and 674 before, against bounds of 210 at full scale and 430 at 0.67); `taa_keeps_thin_painted_lines`
(FLIP 0.0137 and 0.0174, against 0.0270 and 0.0339 if only depth marked a thin feature). Every wire,
pan and memory test keeps its bound.

**Done when.** `cargo test -p euc_post`; `cargo test -p euc_client --features world --test moving_shadows`;
`cargo run -p xtask -- ci`.

**Review.** The trade: a thin feature that only light makes, such as a glint on a groove or a thin still
shadow, no longer keeps a lock, and nor does a thin translucent line, which the G-buffer does not hold.
They are anti-aliased as with `r.post.taa_lock_native` off. The sky, which the G-buffer does not hold
either, locks as before.
What the fix does not reach: a moving object's own thin parts can still set a lock, and the test leaves
out the pixels of the feet; ground whose base colour varies by over 10% from pixel to pixel can still
lock under a moving shadow, and the test's ground is plain. With no lock at all the test scores 158 and
160 at full scale, the same as now, so what is left there is not the lock's.
Cost: where a pixel is a ridge in the lit colour, 15 more texel reads. Two G-buffer targets live until
TAA runs, and `post_gpu_memory_at_4k` keeps its bound.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md) (TAAU details); POST-14.

**Built (review).** As scoped. The cause was checked by turning the lock off
(`r.post.taa_lock_native`), which cleared the trails. Ruling: `reviews/engine-feedback-4-ruling.md`.

Still open:
- Person check: the character demo with TAAU, walking under a low sun; and the pass's cost on a real GPU.

### POST-39 No dots along edges under render scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | POST-14 | review |

**Goal.** Entry 28. With TAAU at 0.5 and 0.67, thin bright dots showed along table edges, railings and shadow edges in a
still picture. FSR 1 and TAAU at 1.0 were clean.

**How it was seen.** A scene of tables and a white railing under a sun, 960 by 540 at 0.5, frame 40: every second pixel
of an edge was brighter.

**Cause.** At half scale one frame in four lands near an output pixel. Each frame counted as a whole one in the history
however far its samples landed, and the sample filter was narrow, so two pixels side by side on an edge kept the mean of
very different samples.

**Built (review).** The history counts the sum of a frame's sample weights, so it is the weighted mean of every sample.
The filter is a little wider (`SAMPLE_FALLOFF`, 1.5 from 2.29). The packed history length counts parts of a frame
(`taa_history_step`). Native resolution draws what it drew, bit for bit on the quality scenes.

**Measured** (Mesa's software Vulkan). Dots along an edge: 0.0093 to 0.0055 at 0.5, and 0.000 95 to 0.000 51 at 0.67.
Mean FLIP against a 16 times supersample, from the values recorded before:

| Scene | 0.67 | 0.5 | 0.33 |
|---|---|---|---|
| Thin wires | 0.0172 to 0.0168 | 0.0307 to 0.0230 | 0.0434 to 0.0248 |
| Camera pan | 0.0293 to 0.0261 | 0.0399 to 0.0287 | 0.0422 to 0.0358 |

**Tests.** `taau_draws_straight_edges_without_dots`, which the old shader fails at both scales, and the quality tests with
tighter bounds.

**Ruling (the Decision Maker, an agent, on software Vulkan, 2026-12-26, not Ollie).** The look and the bounds:
`reviews/engine-feedback-6-ruling.md`. Moving pictures were judged by the numbers alone.

**Before `done`.** A person confirms the look and the bounds on a real GPU (VER-23). Trails behind moving things are
POST-41.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md).

### POST-40 A cap on the size of the final picture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | POST-03 | review |

**Goal.** Entry 27. A small GPU behind a very sharp screen, such as a 2880 by 1920 tablet, spends its time on the passes
that run at the screen's full size, which `r.post.scale` does not reach.

**Built (review).**
- `r.post.max_output_height` (0, no limit, by default): the most pixels the picture's short side has. A 2880 by 1920
  screen at 1440 draws 2160 by 1440. It is a player's setting too, in a game with a 3D world.
- A native window draws the frame, interface included, into an image of that size and enlarges it to the window with
  one last pass (`euc_rhi::Enlarger`, blending between pixels). A page makes its canvas that size and the browser
  enlarges it.
- `Client::size`, `Client::scale_factor`, `Client::ui_scale` and the cursor all follow the smaller picture, so a game
  lays out as before.
- An offscreen client ignores it, as its size is asked for.

**Tests.** `an_output_size_is_held_to_its_short_side`, and `an_enlarger_fills_a_larger_target` in the conformance suite.
By hand under a virtual display: a 960 by 540 window at 270 draws 480 by 270 and fills the window.

**Before `done`.** The frame time on a tablet with and without it.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md).

### POST-41 Far less of a dotted trail behind a moving thing under render scale

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | POST-39 | review |

**Goal.** What entry 28 still asked for: with TAAU at 0.5 and 0.67, a walking figure left a dotted trail on the ground
it had just uncovered.

**Cause.** At half scale most output pixels get no sample of their own in a frame, so an uncovered pixel kept the
figure's colour, or took the ground's history, which the figure had filled.

**Built (review).** Under render scale the lock history holds each pixel's own motion, less the camera's part. A pixel
drops its history when something that moved was drawn there last frame and what is there now stands still, and no
longer takes a neighbour's motion when that neighbour moves otherwise. Native resolution draws what it drew.

**Measured** (Mesa's software Vulkan; figures walking over patterned ground, against a 16 times supersample).

| Scale | Mean FLIP | FSR 1 | Ghosted pixels |
|---|---|---|---|
| 0.5 | 0.0589 to 0.0330 | 0.0756 | 0.60% to 0.44% |
| 0.67 | 0.0554 to 0.0360 | 0.0632 | 0.56% to 0.55% |

The scores of thin wires, a camera pan and a moving wire are unchanged.

**Limits.** Single bright dots remain on freshly uncovered ground, until its samples have filled in (fewer since POST-47). The fine grid seen
on a character's shoulders was not reproduced in the engine's scenes, so it may remain.

**Tests.** `taau_leaves_no_trail_on_the_ground_a_walker_uncovers`, which the old shader fails.

**Decided (the Decision Maker, 2026-12-26, not Ollie).** The look and the bounds: `reviews/engine-feedback-8-ruling.md`.

**Before `done`.** With POST-39's (VER-23), a person looks at a walking character at 0.5 and 0.67 on a real GPU.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md).

### POST-42 A game can change the finished picture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | REND-70 | review |

**Goal.** From a game's feedback list, entry 33. A feature could draw after post, but the finished picture was only in
the output, which in a window can be written and not read. The game copied post's last step into a shader of its own
and guessed which texture held the light, which changes with the settings.

**Built (review).**
- `POST_GRADED` (`post.graded`) is the finished picture in a texture of its own, at the output's size and in its
  format. Post makes it only while a feature declares that it reads it. That feature writes the output, and the UI
  draws over the result.
- With nobody asking, no pass and no texture is added. With a reader, the graph drops post's own write to the output, so
  the picture is still graded once, unless `Stage::Final` is being captured. If the reader adds no pass in a frame, the
  output is as before.
- `POST_LIGHT` (`post.light`) names the light the last step reads, whichever texture that is this frame.
- `LENS_COLOR` and `GRADE_LUT` are exported.

**Not built.** The last step's colour maths as a WGSL snippet. The feedback asked for it only until a feature could
read the finished picture.

**Limits.** One feature can do this at a time: two that both read `POST_GRADED` would each write the whole output.
A `Stage::Final` capture shows post's own picture, before the feature.

**Tests.** `tests/graded.rs`: a feature that turns marked things to their negative, in a window's place and offscreen;
the same bytes as without it when nothing is marked; half the render scale; post turned off; the passes that run in
each case; and which texture `POST_LIGHT` names with bloom and the lens effects on and off.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-10-ruling.md`.

**Before `done`.** A game replaces its copy of the last step with this, in a real window.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md).

### POST-43 How fast the GPU runs, from a pass of fixed work

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | POST-05 | review |

**Goal.** SET-24 needs a clock for the graphics chip, read every frame without waiting.

**Built (review).** `PostHandle::time_gpu_pace` turns it on, and `PostHandle::gpu_pace` gives the newest whole-frame GPU time and
the time of post's last step a megapixel of output, some frames old. That step's work depends on the output's size and hardly on
the quality. It is `post.tonemap`, or `post.tonemap_graded` while a feature reads `POST_GRADED`. `GpuPace::work` changes when the
step does other work, such as sharpening. It costs the reading of two timestamps a frame and gives `None` on a device without timestamps between passes.

**Limits.** A game that replaces post's last step altogether has no time to read.

**Tests.** `the_gpu_pace_is_timed_only_when_asked`, and `tests/graded.rs`'s `the_gpu_pace_is_timed_with_a_reader`.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-11-ruling.md`.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md).

### POST-44 Drop the history of one thing's place

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | POST-03 | review |

**Goal.** From a game's feedback list, entry 43. A character swapped for another in the same place left a faint trace for a quarter of a
second, and `reset_history` clears the whole picture.

**Built (review).** `PostHandle::drop_history(centre, radius)` drops TAA's history next frame for each pixel whose surface is in that
ball, or was last frame. Eight balls a frame; the eighth grows to hold any more.

**Not built.** Doing it wherever the id under a pixel changes: every jittered edge does that each frame, and would lose its
anti-aliasing. The histories of screen GI, reflections and SDF GI are not dropped.

**Tests.** `a_dropped_history_starts_again_only_in_its_ball`.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-11-ruling.md`.

**Before `done`.** The game's character page uses it.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md).

### POST-45 FSR 1 down to a third of the output

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | POST-06, POST-34 | review |

**Goal.** `r.post.scale` and `r.post.drs_min_scale` go down to 0.33, but FSR 1 was held at 0.5, so a slow game that uses it had no
resolution left to give.

**Built (review).** `FSR_MIN_SCALE` is 0.33, as for TAAU. AMD made FSR 1 for up to two times on each axis. At three times it scores a
little worse than at two, and well better than bilinear on thin wires and the pan, but worse than bilinear on a moving thin wire.
Mean FLIP on lavapipe, all measured on one commit:

| Scene | FSR 1 at 50% | FSR 1 at 33% | TAAU at 33% | Bilinear at 33% |
|---|---|---|---|---|
| Thin wires | 0.0336 | 0.0347 | 0.0248 | 0.0876 |
| Pan | 0.0404 | 0.0447 | 0.0358 | 0.0781 |
| Moving wire | 0.0129 | 0.0106 | 0.0085 | 0.0085 |

Dynamic resolution's lowest scale stays 0.5 by default (0.4 at Phone), so only a game, a player or automatic quality goes lower.

**Tests.** `taau_quality_at_33_percent` holds FSR 1 at 33% too.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-11-ruling.md`.

**Before `done`.** A person looks at FSR 1 at 0.4 on a real GPU (VER-23).

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md).

### POST-46 Slow small passes after a jump to full quality

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | SET-24 | todo |

**Goal.** From a game's feedback list, entry 40. On an Iris Xe, for 160 seconds after automatic quality jumped back to full,
`post.fsr.rcas` took 11 to 17 ms (0.5 before) and `lighting.prepare` 3 ms (0.1 before).

**Found so far.** Nothing on lavapipe. Jumping between Medium, Low and High nine times with FSR 1 at half scale, both passes kept
their times, no texture or buffer was made once each preset had settled, and memory came back to the same amount. The passes do the same
work at every quality. Both follow a barrier, so their time may hold the barrier's own cost. The jump itself is gone (SET-24).

**To do.** If a log shows it again: a GPU capture (Intel GPA) of one slow frame on that chip.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md).

### POST-47 Fewer single bright dots on uncovered ground

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | POST-41 | review |

**Goal.** From a game's feedback list, entry 28. Under render scale, single bright dots stayed on ground that a moving thing had just
uncovered.

**Cause.** A young pixel shows one sample. A bright one stands alone until more have come.

**Built (review).** Under render scale, until a pixel has three samples' worth, its light is held near the second
brightest of its surroundings. On its first frame a wider look around it is mixed in too. Native resolution draws what it drew.

**Measured** (Mesa's software Vulkan, against a 16 times supersample, before to after).

| Scene | Scale | Pixels that are single dots | Mean FLIP |
|---|---|---|---|
| Specks (new: figures over speckled ground) | 0.5 | 0.104% to 0.039% | 0.0646 to 0.0669 |
| Specks | 0.67 | 0.043% to 0.012% | 0.0588 to 0.0603 |
| Posts | 0.5 | 0.545% to 0.554% | 0.0357 to 0.0359 |
| Posts | 0.67 | 0.051% to 0.052% | 0.0276 to 0.0276 |
| Painted lines | 0.5 | 0.555% to 0.573% | 0.0192 to 0.0194 |
| Painted lines | 0.67 | 0.444% to 0.447% | 0.0193 to 0.0193 |

Walking figures, thin wires, the pan and the moving wire moved by about 0.001 or less.

**Limits.** The Specks scene's own mean FLIP got 3% worse: real specks on uncovered ground also take a few frames
longer to show. A few dots remain. This was seen in the engine's scene, not in the game's picture, so the entry stays open until the
game has looked at its own.

**Tests.** `taau_shows_few_single_dots_on_uncovered_ground`, which the old shader fails.

**Decided (the Decision Maker, 2026-12-28, not Ollie).** `reviews/engine-feedback-12-ruling.md`.

**Before `done`.** With POST-41's: the game looks at its hero at half size, dots and shoulders.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md).

### POST-48 Steady marks beside the finished picture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | POST-42 | review |

**Goal.** From a game's feedback list, entry 47. A feature that reads `POST_GRADED` gets a steady picture, but the ids beside
it carry the nudge that temporal anti-aliasing gives the camera each frame, so an outline flickered along every edge.

**Why not a corrected position.** An id is one point of the picture a frame. Moving the place it is read by the nudge gave
876 to 940 changes in the test, against 908 without it. Points can only be steadied over time.

**Built (review).** `POST_MARKS`, a texture the size of the finished picture whose red, green and blue are the share of each pixel
that `FLAG_USER_0`, `1` and `2` cover. It is drawn only while a feature reads it. Under temporal anti-aliasing it is a running
mean of up to 64 frames that follows each pixel's motion, is held to what the pixel's surroundings show now, and starts again where a
mark changed. If its pipeline cannot be made, that is reported once and there is no texture.

**Measured** (a still picture under TAA, changes of a pixel's mark, added up over 16 frames of a 96 by 64 picture): 908 to 0 at full size,
1,840 to 6 at half. After a change, pixels that differ from the settled marks:

| Change | Scale | After 1 frame | 4 | 8 | 64 |
|---|---|---|---|---|---|
| A mark put on a still thing | 1.0 | 27 | 25 | 0 | 0 |
| The same | 0.5 | 6 | 3 | 28 | 0 |
| A marked thing stops after moving | 1.0 | 2 | 2 | 1 | 0 |
| The same | 0.5 | 23 | 20 | 6 | 1 |

All of them lie beside an edge; none is a trail.

**Cost.** At 1920 by 1080 on software Vulkan with 4 slow cores, 31 to 33 ms, where TAA took 75 to 81 and the last
step 30 to 32. Not measured on a real GPU.

**Limits.** Things without ids (terrain, ground cover, far impostors, see-through things) have no marks. Ids and depth
themselves have no steady version. A marked thing thinner than about a third of a render pixel can still flicker; not tested.

**Tests.** `marks_hold_still_under_temporal_anti_aliasing`, `marks_follow_a_change_and_a_moving_thing`, and
`marks_stay_on_their_things_at_half_the_render_scale`.

**Decided (the Decision Maker, 2026-12-28, not Ollie).** `reviews/engine-feedback-12-ruling.md`.

**Before `done`.** The pass's time on a real GPU, and a person looks at an outline on a still page.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md).

### POST-49 The masked card's edges are near their bound

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | XS | None | todo |

**Goal.** `masked_cards_cut_holes_in_themselves_and_their_shadows` in `euc_client` allows an edge variance of 200 over frames
8 to 11. It was 153 when the bound was set, is 188.7 on main at `544e3d77` and 196.2 with ENV-46, which adds 7.5 by rounding. Between
`8680c117a` (2026-12-23) and there something else added 36, perhaps the change that put one-pixel lines, up to 35 of 255, at the card's
cell edges (columns 63 to 65, row 64).

**Change.** Find the change that did it, and mend it or explain it. The 200 is not raised before that.

**Tests.** The same test, with the measured variance in its comment.

**Found by.** The Decision Maker, `reviews/p5/env35-42-ruling.md`, first addendum of 2026-12-29.

**Spec.** [post-upscaling.md](../../modules/rendering/post-upscaling.md).
