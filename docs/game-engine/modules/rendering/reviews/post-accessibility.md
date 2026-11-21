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

**What it does.** Each frame, if that value rises by more than `FLASH_MAX_RISE` = 0.1 (10%) over
the value it allowed last frame, the frame is dimmed by a gain so it rises by exactly 10%. The gain
scales the exposed image before tonemapping.

**What it does not do.**

- Falls are never limited. A bright-to-dark change passes in one frame.
- The limit is per frame, not per second, so it depends on the frame rate (table below).
- Local flashes are not seen: a flash over part of the screen moves the trimmed mean little or not
  at all, and the brightest pixels are left out of the meter.
- Red flashes are not treated apart from other flashes, and nothing looks at saturation.
- Patterns (stripes, checkerboards) are not looked at.
- The first frame after a reset (a camera cut or teleport that resets TAA history) is not
  limited.
- A black frame behaves differently on the two paths. On the CPU reference
  (`FlashLimiter::step`, which checks `last > 0.0`), a frame after a mean of exactly 0 is not
  limited. On the GPU a fully black frame never meters to 0: each pixel's luminance is floored at
  1e-10, so it falls into histogram bin 0, the metered value is that bin's EV, and `shown` is above
  0. The next frame is therefore limited on the GPU (`cs_exposure`, `src/shaders.rs`, the
  `state.flash_mean > 0.0` check).
- It counts no flashes over time; a sequence that stays inside 10% a frame is never limited.
- Eye adaptation (`adapt.z`, `adapt.w`) also slows brightness changes, but it runs before the
  limiter and is not part of it.

**Numbers.** From the CPU reference's step (`FlashLimiter::step`, the same rule as the GPU's for
frames that are not black), with the mean moving between 0.05 and 1.0 (a 20:1 square wave),
measured after the first cycle. The swing is the brightest frame shown over the darkest:

| Square wave | Frame rate | Brightest frame shown | Darkest frame shown | Swing |
|---|---|---|---|---|
| 3 Hz | 30 fps | 0.081 | 0.05 | 1.6:1 |
| 3 Hz | 60 fps | 0.130 | 0.05 | 2.6:1 |
| 3 Hz | 144 fps | 0.492 | 0.05 | 9.8:1 |
| 3 Hz | 240 fps | 1.0 | 0.05 | 20:1 (not limited) |
| 5 Hz | 60 fps | 0.089 | 0.05 | 1.8:1 |
| 5 Hz | 144 fps | 0.209 | 0.05 | 4.2:1 |
| 5 Hz | 240 fps | 0.492 | 0.05 | 9.8:1 |
| 10 Hz | 60 fps | 0.067 | 0.05 | 1.3:1 |
| 10 Hz | 144 fps | 0.107 | 0.05 | 2.1:1 |
| 10 Hz | 240 fps | 0.157 | 0.05 | 3.1:1 |

The worst cases are at high frame rates: at 240 fps a 3 Hz wave is not dimmed at all, since 40
frames at 10% each allow a rise of about 45 times, and a 5 Hz wave still swings almost 10:1.

A full-screen change to four times the brightness takes about 14.5 frames: 0.24 s at 60 fps, 0.48 s
at 30 fps and 0.10 s at 144 fps. The values are relative, not cd/m²; what they mean on a display
depends on the tonemapper, the grade and the display's peak brightness.

**Compared with the Harding and ITU-R BT.1702 thresholds.** This compares the rule with those
guidelines' definitions; it is not a compliance claim. They count a flash as a pair of opposing
changes in luminance of at least 20 cd/m², where the darker state is below 160 cd/m², and fail
more than three flashes a second over at least 25% of the screen. The limiter differs in four ways:

- Its limit is relative (10% a frame), not absolute in cd/m², and per frame, not per second, so how
  much it allows depends on the frame rate: a rise over n frames may reach 1.1ⁿ.
- It is looser in general. At 60 fps a 5 Hz full-screen square wave still swings 1.78:1. Where the
  dark phase is above about 26 cd/m² (0.78 × 26 ≈ 20), each half-cycle is a change of 20 cd/m² or
  more, so five flashes a second pass the limiter. At 144 fps a 3 Hz wave reaches 0.492 from 0.05,
  about 10:1.
- Falls are not limited, while the guidelines count both directions of a flash.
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
7. A black frame between two bright frames. On the CPU reference a 0 mean turns the limit off for
   the next frame. On the GPU the black frame meters to histogram bin 0, which is above 0, so the
   next frame is limited; run this clip on the GPU path.
8. A high-contrast moving stripe pattern at a constant mean.

**How to reproduce.** `FlashLimiter::step` can be driven directly with a list of means. The GPU path
is covered by `the_flash_limiter_dims_a_sudden_flash` in `euc_post/tests/gpu.rs`, which renders a
dark frame then a bright one with the limiter on and off. The engine MCP server's `post_capture`
writes one stage of a built-in scene as a PNG, and `post_pass_timings` reports the exposure reached;
there is no tool yet that records a clip, so a video for an analyser has to be captured from a
window.

**Questions for the reviewer.**

- Is a 10% rise a frame the right limit, and should it be per second rather than per frame?
- Should falls be limited too, since a flash is a pair of opposing changes?
- Should the limiter measure displayed (tonemapped) luminance in cd/m² rather than the metered
  scene mean, and without trimming the brightest pixels?
- Does it need a local (tile) measure, a red-flash rule and a count of flashes per second?
- Should the limiter meter the whole screen evenly whatever the exposure metering mode, since
  `Spot` and `CenterWeighted` hide flashes away from the centre?
- Should a camera cut or a black frame still be limited?
- Is it enough as a player setting, or does content also need checking before it ships?

## The colour-vision filters

**Where.** `ColorVision::simulation` and `ColorVision::correction` in `access.rs`.
`AccessSettings::filter_matrix` combines them into the one matrix the tonemap pass applies, after the
grade, to linear display RGB, then clamps each channel to 0..1. Settings: `r.post.colorblind_filter`
(off, protan, deutan, tritan), `r.post.colorblind_strength` (0 to 1) and
`r.post.colorblind_simulation`.

**Simulation.** Machado, Oliveira and Fernandes (2009), full severity (1.0), in linear RGB, row-major.
Each row sums to 1, so greys stay grey.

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

**Correction.** Daltonisation: the colour lost to the simulation (identity minus the simulation) is
moved by a fixed shift matrix into channels that vision can see, and the result is mixed with the
identity by the strength. The shift for protan and deutan moves lost red into green and blue at 0.7;
for tritan it moves lost blue into red and green at 0.7. The code cites no source for the 0.7
weights. The protan and deutan shift matrix appears to be the error-shift matrix of the widely used
daltonisation of Fidaner, Lin and Ozguven (2005), which moves lost red into green and blue at 0.7;
the reviewer may want to check that source. At full strength the corrections are:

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
green through the protan correction has blue at -0.69), and the clamp then changes their hue.

**Test clips.**

1. A red, green, brown and orange palette on one screen (health bars, map markers, team colours),
   with each correction on, then viewed through the matching simulation.
2. Blue against purple and yellow against pink, for tritan.
3. A grey ramp, to check that greys stay neutral.
4. Fully saturated primaries, to see what the clamp does.
5. Each correction at strength 0.25, 0.5 and 1.

**How to reproduce.** `colour_filters_are_identity_off_and_separate_red_from_green_for_protan` in
`access.rs` checks that a red and green pair is further apart after the protan correction as seen
through the protan simulation. `colour_filters_apply_their_matrix_and_the_setting_turns_them_on` in `euc_post/tests/gpu.rs` checks
the GPU against the CPU matrix. `post_capture` with the settings above writes the final image of a built-in
scene as a PNG.

**Questions for the reviewer.**

- Are the Machado matrices at full severity the right default, or should severity be a setting?
- Are the 0.7 shift weights reasonable, and should they be tuned per type?
- Is applying the matrix to linear display RGB after the grade correct, or should it apply before
  the tonemapper, or in a wider space?
- Should out-of-range values be compressed rather than clamped?
- Should people with each kind of colour vision test the corrections before they are offered?

## The reviewer's record

The reviewer writes the outcome here, with the date, what was tested and on what display, and any
changes asked for. Until then neither feature has been reviewed.
