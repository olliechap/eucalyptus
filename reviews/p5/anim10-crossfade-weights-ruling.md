# ANIM-10: the crossfade bound and the test weights (Decision Maker, delegated, 2026-12-18)

Ollie is away, and the standing instruction sends this decision here. It amends one test of
`reviews/p5/anim10-ruling.md` and states how the tests weight the small set. Nothing here marks
an Open section Decided.

**Verdict: Q1 is option C. The test's bound gains the crossfade's own blend term; the crossfade
stays linear and nothing stops. Q2: the tests use tuned weights, the defaults stay 1, and the PR
and spec say so. Neither is a stop.**

## Q1. The crossfade bound

The implementer measured `crossfades_do_not_pop_and_end_on_the_clip` as the WP wrote it over a
1,200-tick run of seeded goals on the small set (23 switches, 23 fades): the worst tick was
1.069 × the bound, and 7 ticks were over it (a walk-to-stop switch tick, five ticks of an
idle-to-start fade, and the tick a stop-to-walk fade ended).

The bound in the WP was written the wrong way, not too tight. A linear crossfade's per-tick turn
is at most (1−w)·a′ + w·b′ + Δw·|b−a|. A bound built only from the clips' own speeds can never
cover the last term. Widening the factor to 1.5 would be a guess the next data set could break.
A smoothstep weight goes against R7. A stop is wrong too: "Stop and report" does not list it,
and the code does what R7 says.

What the test protects is unchanged. A pop means one tick takes more than its share of the gap
between the two poses, and an instant cut takes 12 times its share, so the amended bound still
catches it. The 1.25 factor stays: it covers nlerp's uneven speed and the curve of the sphere.

**The test, as amended** (`tests/motion.rs` and the WP's Tests list):

> on each switch tick and each tick of the fade, no joint turns more in a tick than 1.25 × the
> larger of the two clips' own largest per-tick turn, plus Δw × that joint's angle between the
> outgoing and incoming poses at that tick, plus 1e-4 rad. Δw is the tick's change in fade
> weight (`dt / blend_s`, 1/12 here, less on the tick the fade ends). The outgoing pose is the
> outgoing clip's sample, or the frozen pose for a fade out of one (whose own turn is 0). Both
> poses are as the matcher samples them (`strip_root`ed when root motion is on).

The test prints the worst ratio under the new bound and the largest Δw term.

## Q2. Weights in tests

`MotionWeights` sits in `MotionDbDesc` because weights are tuning for each database. R4 sets the
defaults at 1, and the small set's definition names no weights, so a small set built with stated
weights is within the WP. With every weight 1, an idle character never starts walking: the
query's current-state half is the playing row's own (19 values at cost 0 there), and it
outweighs the 12 goal values.

The defaults do not change: numbers fitted to one fixture set should not become engine
defaults. Choosing defaults belongs with ANIM-32 and ANIM-33, where real goals exist.

Conditions:
- One helper (`tuned()`: foot_velocity 0.5, hip_velocity 0.5, future_position 3,
  future_facing 2, others 1) is used by every matcher test on the small set; no test tunes its
  own weights.
- Goal-following windows stay at their written sizes.
- The 2-minute set and the bench keep the default weights, as R11 builds them.

Spec wording: "Weights are tuned per database. With every group at 1, the current state
outweighs the goal and a character tends to stay in its clip; the tests weight the future
trajectory 2 to 3× and velocities 0.5×."
