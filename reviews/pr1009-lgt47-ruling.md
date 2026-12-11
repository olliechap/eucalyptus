# PR #1009 (LGT-46, LGT-47): the reference-noise measure, the reblessed goldens and the tightened bounds

Decision Maker, acting as qa-lead for goldens and baselines, 2026-12-11.
PR head `0fb6f070`, base `main` at `bebf71f3`; the PR merges cleanly onto that main.

## Ruling: A WITH CONDITIONS

Two-seed FLIP becomes LGT-47's measure of the reference's own noise. It replaces the "against
itself blurred 3 × 3" measure that batch53-ruling Q2 set. The threshold stays at 0.01. The
reblessed `sdf_gi_reference.png`, `sdf_gi_medium.png` and `sdf_gi_high.png` and the tightened
bounds are approved. This approval is the qa-lead's under the Person checks that LGT-46 and
LGT-47 list. The PR merges after conditions 1 to 4 are met. It does not wait on a different
criterion, so option B is not taken.

## What was checked here

- **The PR's gate suite, run on the PR head:** `cargo test -p euc_lighting --test sdf_gi_gates
  --release` on llvmpipe (LLVM 20.1.2, Mesa 25.2.8), 4 cores. Result: 6 passed in 1,042 s. The log
  is `ci-logs/lgt46-47-pr1009-0fb6f070-sdf-gi-gates.log`. Every figure the PR reports came out
  the same to the printed digit:
  - Goldens: Medium 0.0739 and High 0.0697.
  - Per-pixel σ/μ: 8.39% and 7.75%.
  - The view's σ/μ: 1.17% and 1.10%.
  - Steady pixels: 58.2% and 58.9%.
  - Door 4 and 4 frames; lamp 5 and 6 frames.
  - Furnace: −1.17% and −1.67%.
  - Sealed room: brightest block 0.029% at Medium and 0.127% at High (10 cm wall).
- **FLIP checks on the PNGs,** with `euc_verify::image::flip` at `DEFAULT_PPD` (appended to the
  same log).

## Q1. Can the 3 × 3 blur measure separate noise from edge softening? No. The claim holds.

- The PR's blurred-self column runs 0.0243, 0.0232, 0.0225, 0.0222 while the samples go up 8
  times. Noise falls by √8 over that range, so a measure of noise would fall by about half. This
  one falls by 9%, which flattens out toward a floor of about 0.022.
- My own runs agree with the PR:
  - The old 4,096-sample reference against its own 3 × 3 blur scores 0.0243 (linear) to 0.0249
    (sRGB).
  - The new 65,536-sample reference scores 0.0218 to 0.0223.
  - The p99 is 0.264 for both. That tail is the room's edges, and the extra samples did not
    change it.
- Batch53 already had evidence of this: the same reference scored 0.024 at 3 × 3 and 0.048 at
  5 × 5. Noise measured that way would not double with the blur's width, but edge softening does.
- The blurred measure's floor, about 0.022, is above 0.01. No sample count can meet the
  criterion as written, so it has to be replaced, not met.

## Q2. Is two-seed FLIP sound? Yes, as a conservative measure. The 0.009 at 65,536 is extrapolated, and it must be measured.

- **The method.** Comparing two independent traces of the same scene, with different seeds, is
  the standard way to measure Monte Carlo noise without ground truth. It has no bias from edges:
  both images resolve the same edges. Its figure is too high, not too low. The difference of two
  traces carries √2 times the noise of one trace against truth.
- **Scaling the figures to one trace.**
  - In the PR's table, each doubling of the samples cuts FLIP by 0.78 to 0.80, not by 0.707. FLIP
    is sub-linear in noise at these levels (about noise^0.69).
  - Taking away the √2 is therefore worth one doubling: a factor of about 0.79, not 0.707.
  - So one trace against truth is about 0.0089 at 32,768 samples. At 65,536 it is about 0.0070
    if the two-seed figure is 0.0089, or about 0.0064 by the linear √2 rule.
  - Read either way, 0.01 two-seed is a stricter bound than batch53's intent: the reference's
    own noise at a fifth of High's 0.05.
- **The 65,536 figure is extrapolated.** The PR says "estimated" and the WP says "an estimated
  0.009". The figure continues the measured 0.78 to 0.80 ratio: 0.0113 × 0.787 = 0.0089. That is
  plausible but not measured. The constant's comment in `sdf_gi_gates.rs` states the outcome
  ("about a fifth") without the measured figure. Condition 1 requires the measurement.
- **A check for consistency.** The old reference (seed 7, 4,096 samples) against the new
  reference (seed 7, 65,536 samples) scores 0.0179.
  - The tracer hashes pixel, sample and seed. The new trace therefore contains the old trace's
    4,096 samples.
  - The difference then carries √(15/16) of a 4,096 trace's noise. Scaled from the PR's 0.0229,
    that predicts about 0.0176.
  - The measured 0.0179 matches. This shows that the new PNG is the same scene and seed traced
    with many more samples. It does not distinguish 32,768 samples from 65,536, so it does not
    replace condition 1.
- **What the reference costs High's score.** High against the old reference scores 0.0706;
  against the new one, 0.0697. The reference's noise was never what kept High above 0.05: the gap
  is the GI's own.

## Q3. Do the goldens come from the PR's code, and are the bounds justified? Yes, with one limit on the reference's provenance.

**`sdf_gi_medium.png` and `sdf_gi_high.png`.** The PR's code reproduces both exactly: FLIP
0.00000 against each golden in my run. The run used release, where the implementer's used debug,
and a different machine. Approved.

**`sdf_gi_reference.png` and `.hash`.** Evidence that the PNG is what the hash describes (the
window room, 65,536 samples, seed 7, the same exposure):
- `scene_hash` covers the scene, the camera, `GI_REF_SPP`, `GI_REF_SEED` and the exposure. It
  does not cover the pixels.
- The `reference` tracer is untouched by this PR.
- The new PNG is consistent with the old one (Q2).
- It compresses 34% smaller (28.3 KB to 18.6 KB), as a less noisy image should.

I did not re-trace it, because that takes 26 minutes. Condition 1's second trace closes this
gap. Approved, subject to condition 1.

**The bounds.** Every tightened bound is a figure measured in my run, times 1.3, rounded up
(POST-03's rule):

| Gate | Measured | × 1.3 | Bound |
|---|---|---|---|
| High golden | 0.0697 | 0.0906 | 0.091 |
| Per-pixel σ/μ, Medium | 8.39% | 10.91% | 0.110 |
| Per-pixel σ/μ, High | 7.75% | 10.08% | 0.101 |
| The view's σ/μ | 1.17% (the worse tier) | 1.52% | 0.016 |
| Sealed room, brightest block | 0.127% (High, 10 cm wall) | 0.165% | 0.17% |

The bounds that stay are right: Medium's golden at the spec's 0.10 (measured 0.0739), the
furnace at the spec's 2%, the door at 4 frames and the lamp at 6. Nothing is loosened. Approved.

## Q4. High at 0.0697 against 0.05, and the lamp at 6 frames against 4: recorded as Still open, not filed.

**Where they are recorded.**
- LGT-47's Still open has High's golden, and says "no follow-up WP is filed here".
- LGT-46's Still open has the lamp's 6 frames and the temporal row (58.9% of pixels against
  batch52's 99%).
- `progress.md`'s P4 line lists all three "after LGT-46 and LGT-47", without naming a WP.

**Why that is not enough.**
- Until now these spec targets, and the interim bounds that stand in for them, had an owner:
  batch51, batch52 and batch53 each held them "until LGT-46 and LGT-47".
- Once LGT-46 and LGT-47 are marked done, no WP owns them. The interim bounds of 0.091 and 6
  frames would then stand as permanent ones.
- Condition 3 requires a follow-up WP, filed in this PR.

## Conditions (before merge)

1. **Measure the reference's noise at 65,536 samples.**
   - Trace the window room once more at 65,536 samples with a seed other than 7. For example, run
     the test's tracer code with `GI_REF_SEED` changed locally, about 26 minutes on lavapipe, and
     do not commit that image.
   - Report its FLIP against the checked-in `sdf_gi_reference.png`.
   - If it is at most 0.010: write the measured figure into LGT-47's table as a 65,536 row, into
     its Built paragraph in place of "an estimated 0.009", and into the comment on `GI_REF_SPP`.
   - If it is over 0.010: do not merge. Bring the figure back to the qa-lead.
   - The same trace confirms the provenance of the checked-in PNG. A two-seed figure far above
     0.010 would also mean the PNG is not what its hash claims.
2. **Record the criterion in LGT-47.**
   - Add one sentence to LGT-47's Goal: the reference's noise is measured as FLIP between two
     traces with different seeds, at most 0.01, by `reviews/pr1009-lgt47-ruling.md`, in place of
     the "against itself blurred 3 × 3" measure. That measure has a floor of about 0.022 from the
     room's edges.
   - Leave the rest of the Goal as written.
   - Remove the Person check bullet that asks for a ruling on the noise measure. Keep, or mark as
     answered by this ruling, the bullets for the reference's rebless and the High bound.
3. **File the follow-up.**
   - Add a new WP after LGT-50: LGT-51 or the next free id. It is P4, depends on LGT-46 and
     LGT-47, and has status `todo`.
   - It owns three targets: High's golden at the spec's 0.05 (now 0.0697, gated 0.091), the
     lamp's 4-frame target (now 6 at High and 5 at Medium, gated 6), and the temporal row pixel by
     pixel (58.9% and 58.2% of pixels against batch52-ruling Q3's 99%).
   - Its Goal cites this PR's measurements and LGT-46's Choices: a bounce a frame through the lit
     image, and the cards' bounce blend.
   - Point LGT-46's and LGT-47's Still open bullets, and `progress.md`'s P4 line, at that WP.
   - `cargo run -p xtask -- check-plan` passes.
4. **Run the full gate on the merged tree.**
   - Merge or rebase onto current `main`. Its `ci/code-pins/allow.ron` now has the
     `AimAssistAuditor::new` row that stopped the PR's run.
   - Run `cargo run -p xtask -- ci` once, start to end, and save the log under
     `/mnt/project-files/ci-logs/` (for example `lgt46-47-<sha>-ci.log`). It must end "ci ok".

Not a condition: no regression test is needed for the reference's noise. It is a fixed,
checked-in image, and condition 1's figure is recorded in the WP.

## Not changed by this ruling

- The module spec's Golden row (0.05 High, 0.10 Medium) and its other rows.
- Batch53-ruling Q2's threshold of 0.01, which is kept. Only its measure is replaced.
- LGT-46 and LGT-47 stay `review` until a person marks them `done`.
