# LGT-70, bright rows on shaded ground: review (2026-12-31)

From the Decision Maker, delegated by the project owner. Read: `600ea3c5` in `/home/claude/pop31`, all readers of
probes in both shaders and their CPU twins, the bake's two probe grids, and both pictures. Nothing of the engine was
built or run.

**Verdict: approved, with one small change to the text (S1). No second review is needed. It goes into a pull request
alone, before LGT-72.**

## The cause

Agreed. `probe_grid` puts the lowest probes at the content's lowest point plus half a spacing, and the old limit was
the same number. The three rows in the first picture start where the shade starts and are gone in the second; I see no
other change between the two. Going on to the fix before asking was right: the cause left nothing open.

## Your three questions

**1. Is 0.55 right, or should it be metres? 0.55 of a spacing stays.**
- The slack must be larger than the error of a position from the depth buffer. By my estimate that is below a
  millimetre at any distance where probes matter. The smallest slack 0.55 gives is 12.5 mm: a room's finest spacing is
  0.25 m, half of the smallest that the settings allow.
- It cannot let in anything wrong. The weights are clamped to the grid as before, so a point in the new strip reads
  what the ground beside it reads. Before, it had no probes at all.
- The readers count in spacings, so metres would need one more division in the shader and gain nothing. At the widest
  spacing, 32 m, the strip is 1.6 m; there too it only holds points that had no probes.

**2. The flat volume's shadow channels in the same package: right.** It is the same limit against the same ground,
since half a spacing up is the usual place for a volume's lowest layer. One constant for all readers is easier to keep
true than two. All sides rather than only up and down is right too: beside a flat volume there is no neighbour to
blend with.

**3. `probe_sh` of a flat volume stops at its grid: right to leave.** With the usual placement the ground is well
outside, so all of it takes the sky and no row differs. The same fault can only show where a surface lies exactly on
the outermost layer of probes. That is a volume that a game places itself. Moving the limit would change the light of
every such game, so it is not a repair to slip in here. Write it down (S1).

## The timing owed for LGT-69

Accepted, and closed. SwiftShader at 120 to 127 ms against 116 to 119 is about 5 %; behind doors 133 against 128 is 4
%. On lavapipe 1.65 to 1.69 against 1.54 to 1.60 is 3 to 10 %. The two ranges do not touch, so "no difference" says a
little too much, even if the spread is up to 15 %. The form is needed for Windows, so no figure here would change the
decision.

## Change

**S1. Two places in the build spec.**
- LGT-69: give lavapipe's figures as they are, "1.65 to 1.69 ms against 1.54 to 1.60 for the form before, run in turn;
  the spread of single readings is up to 15 %". Wrap that paragraph again: line 8797 has 135 characters and line 8803
  has 121.
- LGT-70: one line under **Built**: the light of a flat volume (`probe_sh`) still ends at its outermost probes, so a
  surface that lies exactly on that layer can show such rows; place the lowest layer half a spacing over the ground.

## Notes

- N1. The new test looks at three columns of one view. That is enough: without the fix it fails, and the twins' tests
  at 0.52 and 0.6 hold the limit itself.
- N2. The dark spots on the floor behind the door are in both pictures, so they are not this package's. I take them
  for the ray noise of a bake with few rays, as in LGT-68's room. I did not check that.

## What next

S1, the merge check, a pull request with LGT-70 alone. See `lgt72-ruling.md` for the order after it.

## Not checked

No test or timing is mine; "no other reading changes" and the figures are yours. I did not work out the depth error
for a camera far from the scene's origin. No Windows or graphics card result was seen.
