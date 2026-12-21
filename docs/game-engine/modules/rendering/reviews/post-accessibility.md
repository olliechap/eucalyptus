# Post accessibility review packet

This packet prepares a person's review of two accessibility features of the post stack: the
photosensitivity flash limiter and the colour-vision filters. It gives what the code does, the
numbers it uses, clips to test with and the questions a reviewer should answer. It makes no claim
that either feature meets the Harding test, ITU-R BT.1702, WCAG 2.3 or any other guideline; that is
the reviewer's call. Prepared for POST-02 of the [post build spec](../../../build/rendering/post-upscaling.md);
the design is in [post-upscaling.md](../post-upscaling.md).

## The flash limiter

**Where.** `engine/crates/rendering/euc_post/src/access.rs` (`FlashLimiter`, `FLASH_MAX_RISE`) is
the CPU reference. The GPU runs the same step at the end of the exposure pass (`cs_exposure` in
`src/shaders.rs`). `r.post.flash_limiter` turns it on and off; it is on by default.

**What it measures.** Not the mean of the displayed pixels. It takes the exposure meter's value,
which is the average EV of the luminance histogram with the darkest `meter.x` and brightest
`meter.y` shares of pixels left out, and multiplies it by the new exposure. So it is a geometric
mean of scene-referred luminance after exposure and before the tonemapper and grade, with the
brightest pixels trimmed.

**Metering weights (GPU).** On the GPU the histogram the limiter reads is the exposure meter's, so
it inherits the metering mode's per-pixel weights (`metering_weight` in `cs_histogram`,
`src/shaders.rs`):

- `Average`, the default: every pixel counts the same.
- `CenterWeighted`: a pixel's weight falls from 16 at the centre to 1 at the edges (beyond 1.2
  half-heights from the centre), so a flash at the edge of the screen counts 1/16 as much.
- `Spot`: only pixels within 0.2 half-heights of the centre count. A flash outside that circle is
  never seen, however bright or large.

The CPU reference takes a mean it is given and has no weights.

**What it does** (tightened by POST-16, at Ollie's request after this packet's first version
showed the per-frame limit failed at high frame rates). Two rules, each of which can dim a frame by
a gain that scales the exposed image before tonemapping:

1. **A rise limit per unit of time, never looser than 10% a frame.** The value may rise by at most
   `FLASH_MAX_RISE` = 0.1 (10%) per sixtieth of a second: a frame `dt` seconds after the last may
   rise by `1.1^(60 × dt)` (`dt` capped at 0.1 s), and never by more than 10% in one frame. From 60
   fps up the limit is the same at every frame rate (about 2.4% a frame at 240 fps). Below 60 fps
   the old 10% a frame still holds, which is stricter per second than the time rule; loosening it
   to the time rule (21% a frame at 30 fps) is left for the reviewer (POST-16 review F6). A frame at
   the same time as the last, or earlier, allows no rise.
2. **A flash count.** A rise or fall of the value by at least `FLASH_MIN_CHANGE` = 12.5% since the
   last turning point counts as a change, half a flash. The limiter keeps the times of the last six
   changes. When five fall within the last `FLASH_WINDOW_S` = 1 s and the value is not already
   rising, a rise is held just under 12.5% above the lowest value since the last change, so no
   rise and fall can complete a fourth flash in that second. 12.5% is 20 cd/m² over 160 cd/m², the
   smallest share a change the guidelines count can be; the limiter sees relative values, not
   cd/m².

A reset (a camera cut or teleport that resets TAA history) turns off the rate limit for one
frame, but not the flash count, so cutting back and forth between a dark and a bright view is
counted. The count runs on the limiter's own clock, which only moves forward, so a view clock that
jumps back keeps it.

**What it does not do.**

- Falls are never limited. A bright-to-dark change passes in one frame.
- Local flashes are not seen: a flash over part of the screen moves the trimmed mean little or not
  at all, and the brightest pixels are left out of the meter.
- Red flashes are not treated apart from other flashes, and nothing looks at saturation.
- Patterns (stripes, checkerboards) are not looked at.
- The first frame after a reset is not rate limited (the flash count still applies).
- A black frame behaves differently on the two paths. On the CPU reference
  (`FlashLimiter::step`, which checks `last > 0.0`), a frame after a mean of exactly 0 is not
  limited. On the GPU a fully black frame never meters to 0: each pixel's luminance is floored at
  1e-10, so it falls into histogram bin 0, the metered value is that bin's EV, and `shown` is above
  0. The next frame is therefore limited on the GPU (`cs_exposure`, `src/shaders.rs`, the
  `state.flash_mean > 0.0` check).
- Changes under 12.5% are never counted, so a flicker that small is limited only by the rise
  rate.
- Up to three flashes a second pass, each at the rate limit's swing (about 2.6:1 at 3 Hz).
- Eye adaptation (`adapt.z`, `adapt.w`) also slows brightness changes, but it runs before the
  limiter and is not part of it.

**Numbers.** From the CPU reference (`FlashLimiter::step`, the same rules as the GPU's for frames
that are not black), with the mean moving between 0.05 and 1.0 (a 20:1 square wave), measured
after the first two seconds. The swing is the brightest frame shown over the darkest; the flashes
are the most changes of at least 12.5% in any one second, over two:

| Square wave | Frame rate | Brightest frame shown | Darkest frame shown | Swing | Flashes a second | Before POST-16 |
|---|---|---|---|---|---|---|
| 3 Hz | 30 fps | 0.081 | 0.05 | 1.6:1 | 3 | 1.6:1 |
| 3 Hz | 60 fps | 0.130 | 0.05 | 2.6:1 | 3 | 2.6:1 |
| 3 Hz | 144 fps | 0.130 | 0.05 | 2.6:1 | 3 | 9.8:1 |
| 3 Hz | 240 fps | 0.130 | 0.05 | 2.6:1 | 3 | 20:1 (not limited) |
| 5 Hz | 30 fps | 0.067 | 0.05 | 1.3:1 | 3 | 1.3:1, 5 a second |
| 5 Hz | 60 fps | 0.089 | 0.05 | 1.8:1 | 3 | 1.8:1, 5 a second |
| 5 Hz | 144 fps | 0.091 | 0.05 | 1.8:1 | 3 | 4.2:1, 5 a second |
| 5 Hz | 240 fps | 0.089 | 0.05 | 1.8:1 | 3 | 9.8:1, 5 a second |
| 10 Hz | 30 fps | 0.061 | 0.05 | 1.2:1 | 3 | 1.2:1, 10 a second |
| 10 Hz | 60 fps | 0.067 | 0.05 | 1.3:1 | 3 | 1.3:1, 10 a second |
| 10 Hz | 144 fps | 0.069 | 0.05 | 1.4:1 | 3 | 2.1:1, 10 a second |
| 10 Hz | 240 fps | 0.067 | 0.05 | 1.3:1 | 3 | 3.1:1, 10 a second |

From 60 fps up the swing no longer depends on the frame rate; below it the old per-frame limit
holds and is stricter. No wave gets more than three flashes a second through. A full-screen change
to four times the brightness takes about 0.24 s from 60 fps up, and about 0.48 s at 30 fps.
The values are relative, not cd/m²; what they mean on a display
depends on the tonemapper, the grade and the display's peak brightness.

**Compared with the Harding and ITU-R BT.1702 thresholds.** This compares the rule with those
guidelines' definitions; it is not a compliance claim. They count a flash as a pair of opposing
changes in luminance of at least 20 cd/m², where the darker state is below 160 cd/m², and fail
more than three flashes a second over at least 25% of the screen. Before POST-16 the
limit was per frame, so at 60 fps a 5 Hz full-screen wave passed five flashes a second of 1.78:1
(each a change of 20 cd/m² or more wherever the dark phase was above about 26 cd/m²), and at 240 fps
a 3 Hz wave was not limited at all. Since POST-16:

- The count holds a full-screen wave to three flashes a second at any frequency and frame rate,
  counting any change of 12.5% or more, which includes every change the guidelines count. This is
  the guidelines' frequency limit, met conservatively, for flashes the meter sees.
- The limit is relative, not absolute in cd/m², so changes smaller than 20 cd/m² are counted too,
  and the limiter cannot tell a dark state above 160 cd/m² (which the guidelines do not count).
- Falls are not limited, but they are counted: a fall completes a flash, and the next rise is
  held.
- It reads a trimmed geometric mean of the whole (weighted) screen, so a flash over 25% to 50% of
  the screen moves the mean less and is dimmed only partly, where the guidelines count it in full.

**Test clips.** Each can be made as a built-in scene or a sequence of frames fed to the CPU
reference. The reviewer should run each with the limiter on and off and through a Harding-style
analyser on a captured video, on the GPU path, at 60 fps and at 144 fps or more.

1. Full-screen black to white, once (a muzzle flash or lightning strike).
2. Full-screen 3 Hz, 5 Hz and 10 Hz square waves between dark and bright, at 30, 60 and 144 fps.
3. The same as 2 over 25%, 50% and 100% of the screen, to see how much a partial flash escapes.
4. A saturated red flash (linear `[1, 0, 0]`) over a dark grey field at 3 Hz.
5. A slow ramp that rises 9% a frame for one second (stays under the limit throughout).
6. A camera cut from a dark room to a bright sky (the limit is off for the first frame).
7. A black frame between two bright frames. On the CPU reference a 0 mean turns the rate limit off
   for the next frame (the flash count still applies). On the GPU the black frame meters to histogram bin 0, which is above 0, so the
   next frame is limited; run this clip on the GPU path.
8. A high-contrast moving stripe pattern at a constant mean.

**How to reproduce.** `FlashLimiter::step` can be driven directly with a list of means and frame
times; the table above comes from the square waves in `access.rs`'s tests
(`the_rise_limit_is_the_same_at_every_frame_rate`, `no_more_than_three_flashes_a_second_pass`). The
GPU path is covered by `the_flash_limiter_dims_a_sudden_flash` in `euc_post/tests/gpu.rs`, which
renders a dark frame then a bright one with the limiter on and off, and
`the_gpu_flash_limiter_holds_at_every_frame_rate`, which draws 3 Hz and 10 Hz square waves at 60
and 240 fps and reads the limiter's mean back each frame (`ExposureReadout::flash_mean`). The engine MCP server's `post_capture`
writes one stage of a built-in scene as a PNG, and `post_pass_timings` reports the exposure reached;
there is no tool yet that records a clip, so a video for an analyser has to be captured from a
window.

**Questions for the reviewer.**

- Is 10% per sixtieth of a second the right rise rate, now that it is per unit of time? Should the
  10%-a-frame floor below 60 fps stay, or should 30 fps follow the time rule (21% a frame, a 3 Hz
  swing of 2.6:1 instead of 1.6:1)?
- Is 12.5% the right smallest change to count, and three a second the right cap?
- Should falls be limited too, since a flash is a pair of opposing changes?
- Should the limiter measure displayed (tonemapped) luminance in cd/m² rather than the metered
  scene mean, and without trimming the brightest pixels? Every threshold here (the rise rate,
  the 12.5% change) is measured on the scene-referred mean before the tonemapper and grade, which
  compress highlights, so a 12.5% change in the metered mean is not a 12.5% change on the display
  (POST-16 review F10).
- Does it need a local (tile) measure and a red-flash rule?
- Should the limiter meter the whole screen evenly whatever the exposure metering mode, since
  `Spot` and `CenterWeighted` hide flashes away from the centre?
- Should a camera cut or a black frame still be limited?
- Is it enough as a player setting, or does content also need checking before it ships?

## The colour-vision filters

**Where.** `ColorVision::simulation` and `ColorVision::correction` in `access.rs`.
`AccessSettings::color_filter` folds them into one matrix a simulation plane (`ColorFilter`), which the
tonemap pass applies after the grade to linear display RGB, then brings into 0..1 with the
hue-preserving range step `fit_range` (POST-28; before it, each channel was clamped). Settings:
`r.post.colorblind_filter` (off, protan, deutan, tritan), `r.post.colorblind_strength` (0 to 1),
`r.post.colorblind_simulation` and `r.post.colorblind_simulation_severity` (0.1 to 1, default 1).

**Simulation.** Machado, Oliveira and Fernandes (2009), in linear RGB, row-major, for protan and deutan:
the authors' published matrices at severity 0, 0.1, ... 1, interpolated linearly between the steps;
Each row sums to 1, so greys stay grey. The correction is built on the full-severity matrices
below; tritan's is used by the correction only.

| Protan | | |
|---|---|---|
| 0.152286 | 1.052583 | -0.204868 |
| 0.114503 | 0.786281 | 0.099216 |
| -0.003882 | -0.048116 | 1.051998 |

| Deutan | | |
|---|---|---|
| 0.367322 | 0.860646 | -0.227968 |
| 0.280085 | 0.672501 | 0.047413 |
| -0.011820 | 0.042940 | 0.968881 |

| Tritan | | |
|---|---|---|
| 1.255528 | -0.076749 | -0.178779 |
| -0.078411 | 0.930809 | 0.147602 |
| 0.004733 | 0.691367 | 0.303900 |

Tritan is simulated with Brettel, Viénot and Mollon (1997) since POST-28: a colour's S-cone response
(Hunt-Pointer-Estevez cones, scaled so white is 1, 1, 1) is replaced so it lies on the half-plane
through white and 485 nm when its M:L ratio is above white's, else the half-plane through white and
660 nm (CIE 1931 2° values at both). Each plane is one matrix, so the GPU picks one of two per pixel.
Below severity 1 the tritan simulation is mixed with the image by the severity. The CPU check
(`tritan_machado_and_brettel_disagree_visibly` in `access.rs`) over clip 2's colours and the
primaries found Machado's tritan matrix (determinant 0.24, so it keeps a third dimension a tritanope
does not see) up to 0.106 Oklab apart from Brettel's (green; purple 0.059, magenta 0.072), with
purple, yellow and green 34° to 41° of hue away, where 0.02 is about one just-noticeable step. Brettel's
output keeps to two hues, about 12° and -138°, as a dichromat's should.

**Correction.** Daltonisation: the colour lost to the simulation (identity minus the simulation) is
moved by a fixed shift matrix into channels that vision can see, and the result is mixed with the
identity by the strength. The shift for protan and deutan moves lost red into green and blue at 0.7;
for tritan it moves lost blue into red and green at 0.7. The protan and deutan shift is the error-modification matrix of Fidaner, Lin and Ozguven (2005);
the tritan shift is the engine's own analogue (question 7, ruled 2026-12-08). At full strength the corrections are:

| Protan correction | | |
|---|---|---|
| 1.0000 | 0.0000 | 0.0000 |
| 0.4789 | 0.4769 | 0.0442 |
| 0.5973 | -0.6887 | 1.0914 |

| Deutan correction | | |
|---|---|---|
| 1.0000 | 0.0000 | 0.0000 |
| 0.1628 | 0.7250 | 0.1122 |
| 0.4547 | -0.6454 | 1.1907 |

| Tritan correction | | |
|---|---|---|
| 0.7412 | -0.4072 | 0.6660 |
| 0.0751 | 0.5852 | 0.3397 |
| 0.0000 | 0.0000 | 1.0000 |

Rows sum to 1, so greys stay grey. The negative weights push saturated colours out of range (pure
green through the protan correction has blue at -0.69). The range step after the filter keeps the hue
the correction makes: below 0, the colour is mixed towards its own Rec.709 luminance just enough that
its least channel is 0, which keeps its luminance; then, above 1, it is scaled by 1 over its largest
channel. Over the six primaries and secondaries through each full-strength correction, the Oklab hue
moves at most 5.1° (the test's bound is 6°) where a per-channel clamp moved it up to 21°
(`the_range_step_keeps_the_hue_the_correction_makes`).

**Test clips.**

1. A red, green, brown and orange palette on one screen (health bars, map markers, team colours),
   with each correction on, then viewed through the matching simulation.
2. Blue against purple and yellow against pink, for tritan.
3. A grey ramp, to check that greys stay neutral.
4. Fully saturated primaries, to see what the range step does: their hue stays within 6° of the
   correction's (Oklab) where the old clamp moved it up to 21°, and those that went below 0 lose
   saturation, not lightness.
5. Each correction at strength 0.25, 0.5 and 1.

**How to reproduce.** `colour_filters_are_identity_off_and_separate_red_from_green_for_protan` in
`access.rs` checks that a red and green pair is further apart after the protan correction as seen
through the protan simulation. `colour_filters_apply_their_matrix_and_the_setting_turns_them_on` in `euc_post/tests/gpu.rs` checks
the GPU against the CPU filter, with a green the deutan correction pushes out of range and Brettel's
tritan at severity 0.5 with one pixel on each plane. `post_capture` with the settings above writes the final image of a built-in
scene as a PNG.

**Questions for the reviewer.**

- Are the Machado matrices at full severity the right default, or should severity be a setting?
- Are the 0.7 shift weights reasonable, and should they be tuned per type?
- Is applying the matrix to linear display RGB after the grade correct, or should it apply before
  the tonemapper, or in a wider space?
- Should out-of-range values be compressed rather than clamped?
- Should people with each kind of colour vision test the corrections before they are offered?

## Running POST-29

POST-29 (in the [post build spec](../../../build/rendering/post-upscaling.md)) is a test of the
colour-vision correction with people who have each kind of colour vision. A person runs it; an
agent cannot, and no agent records a verdict or fills in the table below. Recruitment, consent,
data protection and classifying participants are the job of the person running the study.

**The materials (POST-33).** From `engine/`:

```text
cargo run --release -p euc_post --example colour_vision_study [-- --out DIR] [--seed N]
```

This writes sRGB PNGs to `engine/target/colour-vision-study` (or `DIR`), made on the CPU through
`ColorFilter::apply`, with no GPU and no game content. The trial-order seed defaults to 33; write
down the seed used. The folder's `README.txt` gives the layout:

- `stimuli/<scene>/<condition>.png`: clip 1 (`clip1-palette`), clip 2 (`clip2-tritan`) and a
  HUD-like panel (`hud-panel`), with the filter `off` and at each correction's 0.25, 0.5 and 1
  (`protan-0.25` to `tritan-1.00`).
- `clip5/<type>.png`: clip 5, clips 1 and 2 under off, 0.25, 0.5 and 1 from top to bottom.
- `pairs/<pair>/<condition>.png`: the same/different pairs, two patches on a mid grey.
- `trials-<type>.csv`: the order of a participant's same/different trials (each pair under off
  and that type's correction at 0.25, 0.5 and 1, once each), with the answer key. Do not show it
  to the participant.
- `reference/...-seen-<type>.png`: for the person running the study, not a stimulus: each
  condition through that type's simulation at full severity.

Show the images at 100%, unscaled. The images show what the filter does to display colours; a
game's own colours, lighting and grade are not in them.

**POST-29's conditions, as the WP gives them.**

- People with protan, deutan and tritan vision, both dichromats and anomalous trichromats where
  they can be found, use the packet's clips 1, 2 and 5 and a game-like HUD scene.
- They do it with the filter off and at strengths 0.25, 0.5 and 1, on a display named in the
  record.
- The record holds discrimination (same or different, and naming), comfort and naturalness, and
  the strength each person prefers.

**Results.** One row per participant and condition. A participant is a code, never a name.

| Participant code | Type, and how it was found | Display | Condition | Same/different (correct of trials) | Naming | Comfort | Naturalness | Preferred strength | Date |
|---|---|---|---|---|---|---|---|---|---|
| | | | | | | | | | |

## The reviewer's record

The reviewer writes the outcome here, with the date, what was tested and on what display, and any
changes asked for.

| Reviewer | Date | Tested on | Verdict | Threshold change |
|---|---|---|---|---|
| Ollie (owner) | 2026-12-08 | No display used: the review was of this packet's numbers and questions | Limits accepted as written | None |
| Decision Maker (delegated) | 2026-12-08 | This packet and the code; no display | Question 7: Machado full severity and the 0.7 shift kept; range step, severity and tritan check to POST-28; user test POST-29 | None |

Ollie gave the verdict in the project chat on 2026-12-08 (cmsg_01LTfZgig7JEGHXLqUk7Vi14VwUJE3Y7E7oCd6sQfqfsEd,
"Yes to all", answering a summary that listed the 10% rise per frame, three flashes a second and
unlimited falls); an agent recorded it. It accepts the flash limiter's limits as written. The
summary did not list the colour-vision matrices (question 7), so Ollie did not rule on them. It is
the owner's acceptance of the limits, not a compliance claim, and no agent makes one. The run in question 6 (clips 1 to 8 on the GPU path through a Harding-type analyser
on a calibrated display) was not ruled on and has not been done; it is carried to VER-23's hardware
list.

Question 7 was ruled separately by delegated review (Decision Maker, 2026-12-08, `reviews/done-sweep/post02-q7-post16-ruling.md` part 1),
under Ollie's standing instruction; it is not part of Ollie's own line above. It keeps Machado's
full-severity matrices, the strength slider, the cited 0.7 shift and the filter after the grade,
and files POST-28 (a hue-preserving range step, a simulation severity, a tritan check against
Brettel 1997) and POST-29 (a test with people who have each kind of colour vision before any claim
or default change).
