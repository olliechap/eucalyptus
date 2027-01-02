# Review of LGT-71: lightmap UVs from a mesh's own cook

2027-01-02

From the Decision Maker, delegated by the project owner. Read: the diff `casters..mapuvs` at f5848524, my ruling, the
Built text, the raw output and the pictures. Nothing of the engine was built or run. I compared the saved pictures
with each other by a small script; those figures are marked "from the pictures".

**Verdict: approved once S1 to S4 are done and the full suites pass.** The package stays as it is: same setting, same
default, same scope. My expectation was wrong for the place where it was measured, but your explanation covers only
part of what is left. No second look is needed, unless the new picture of S1 still shows the line.

## What must change

**S1. Draw the 8 texel room again with the fix in.** The pictures of the lit room at 8 and 16 texels a metre have a
black line, one to two pixels wide, along the foot of the table on its right side: about 56 of 255 under `cascaded`
and 35 under `baked`, between neighbours at 131 and 145. It is in `truth-*`, `lightmaps-8-*` and `lightmaps-8-high-*`.
At 4 texels there is a weaker one (119, where the probes give 130).

I think it is the fault you have fixed, not a new one. Found by reading: the table's underside is 0.8 m wide, so it
has 8 x 8 texels at 8 a metre and 14 x 14 at 16. Those are the 64 and the 196 texels that the two bakes call buried
with no lit neighbour. The underside is black, it is turned away, and the old pass let it through. The room's pictures
are from 06:06 to 06:13, before the fix was committed at 06:18; only the doorway's pictures are later. That is an
inference from times, so show it: draw `lightmaps-8` once more at f5848524 or later and look at the table's foot. If
the line is gone, say in the Built text that the fix covers it. If it is still there, the cause is another one, and I
want to see it before the merge.

**S2. Mirrored instances: swap the two draws.** The text says that a mirrored instance is "as before". By reading it
is not. Before, the order of its triangles decided which face won at an edge. Now the turned-away faces always go
last, so they always win. A kit of wall pieces often has mirrored ones, so this is an ordinary case.

The scene knows: `draw_items` gives each slot's flags with `FLAG_MIRRORED` in them, and the lightmap frame throws them
away (`|(s, g, _)|`). Keep the bit in `ReceiverDraw`, put it in the sort key, let a run hold one kind only, and take
the other pipeline of the two for mirrored runs in each half. Run `the_ends_of_a_wall_piece_draw_no_line_at_its_edges`
for a mirrored instance too. If this turns out to be more than a small change, leave it, write the limit in the module
spec in plain words ("a mirrored instance can show dark lines at its edges"), and tell me.

**S3. The Built text on evenness.** Replace "What is left is the bake's noise" with what the figures support (point 1
below), and add the table from the pictures or your own version of it. Say that the far wall's 64 patches are the
middle of an evenly lit wall and leave out its corners. Say that the truth is itself a lightmap with noise of its own.

**S4. The guide.** The advice on which objects to choose is right. The reason in front of it promises too much for a
small room. Put this in place of the first two sentences of "Give walls and floors a lightmap":

> Probes stand half a metre or more apart, so they miss light that changes over a shorter distance: the floor and the
> wall close to a piece of furniture, and its own sides. A lightmap holds baked light on the surface itself. In the
> middle of a small, evenly lit room it looks no better than the probes, and it costs a longer bake, a larger world
> and one more pass for each view.

And add two points to its list:

> - Spots that look cloudy are the bake's noise, in lightmaps and probes alike. `high` quality lowers it.
> - Corners that look too dark or too wide are texels that are too large. Ask for more texels a metre there.

Check the name of the quality option against the command before you copy this.

## What should change

**N1.** The doc comment on `lightmap_lines` in `euc_lighting_bake/src/command.rs` has a line over 120 characters. Wrap
it.

**N2.** In `cook.rs` the older comment "Submeshes keep material indices…" now stands over the new comment and no
longer over its own code. Move it back.

**N3.** The gate's rig draws 4 texels a metre only, where the underside is filled from lit neighbours. That is why the
gate did not see S1's line. No new gate is needed: the wall piece test covers the fault. One sentence in the Built
text is enough.

## 1. The expectation that was not met

Your reading is right for the middle of the far wall and wrong for the picture as a whole.

**The middle of the wall: mostly noise.** Pure noise would halve with four times the samples. The differences fall to
0.61 (probes), 0.64 (4 texels) and 0.67 (8 texels) of what they were. If the noise and a fixed part add as squares,
the 4 texel figure of 3.47 % is about 3.1 % noise and 1.6 % that stays; the probes have about 2.9 % and 1.3 %. These
are estimates from two points each. The part that stays holds the truth's own noise too.

**The whole picture: also texel size, and a clear gain at the table.** From the pictures, `cascaded`, mean difference
from the truth in %, for each pixel in linear light. They are 8-bit pictures after tonemapping, so compare columns and
do not read the numbers as nits.

| | Whole view | Right wall with its corners | Table's sides and the floor at its foot |
|---|---|---|---|
| Probes | 3.20 | 2.40 | 6.79 |
| 4 texels a metre | 3.05 | 3.04 | 4.28 |
| 8 texels a metre | 2.48 | 2.41 | 2.09 |
| Probes, `high` | 2.62 | 2.09 | 5.78 |
| 4 texels, `high` | 2.57 | 2.94 | 3.93 |
| 8 texels, `high` | 1.75 | 1.41 | 1.33 |

- At the table the probes are 20 % and more too dark on one side of it, and four times the rays do not help. Lightmaps
  at 8 texels have less than a third of the probes' difference there. So the gain that I expected exists, where light
  changes within a probe's spacing. I asked for it in the wrong place.
- On the right wall at 4 texels, four times the samples change almost nothing (3.04 to 2.94). The difference is a
  darker band along the corners. That is texel size, not noise. These walls are stretched cubes with about half the
  texels they ask for, so a wall modelled in its own size should do better with the same setting. That is a reason to
  keep the default of 4, not to raise it.
- The truth is a lightmap too, so it shares some faults with the lightmaps, and that favours them a little. The
  probes' dark side of the table is far larger than that.

**Ruling.** The expectation is withdrawn as a condition. The default stays 4 texels a metre. Nothing in the package is
to be tuned for this figure. The guide is honest with S4.

## 2. The two gate deviations

Both are accepted.

- **No assert on buried texels.** The room's slabs stand inside each other by construction, and the table's underside
  lies on the floor. Real rooms are built like that, so the warning is normal there and an assert would test the test
  room. The dark room at 0.0000 nits under both methods is the check that matters.
- **The lamp's own light.** What I wanted to know is that direct light is not counted twice. Lamp on less lamp out
  answers that better than the total, and 3.77 against 3.78 is a clean answer. The bounced part has its own check,
  12.60 against 12.78, within the 10 % I asked for.

## 3. The dark lines

It belongs here. The fault is older, but this package is what puts lightmaps on joined wall pieces, so shipping it
without the fix would ship the lines.

It is right by reading. Both passes use the same shader, depth test and slot test, and neither writes depth, so the
only change is who writes last. A surface seen from behind on a two-sided material still gets its light from the first
draw. The bound textures carry over correctly between the two halves. The test orders the triangles so that only the
two draws can make it pass, and the control (0 without, 728 with) shows that it does. Mirrored instances are S2.

## 4. The cost of `lighting.lightmap`

Worth an outline, not worth holding this package. 101 ms against 62 for the resolve is on a software renderer and was
the same before your change. It says that the pass is not cheap for what it does; it says nothing yet about a real
GPU. File this, after checking that the number is free:

> ### LGT-76 What the lightmap pass costs
>
> P5, S, depends on LGT-71, todo.
>
> **Scope.** Outline, filed by `reviews/lgt71-review.md`. `lighting.lightmap` takes 101 ms on lavapipe at 640 x 480 in
a
> room where every pixel has a lightmap, and the resolve 62. It draws every receiver in view again, at every LOD it
may
> have and with both faces, and drops what the G-buffer does not hold. To settle when expanding: first a figure on a
real
> GPU, and where the time goes (the vertices, the dropped pixels, the texture reads, the four-word target); whether
the
> draw can take only the LOD that the cull chose; whether the mask's words are needed when no lamp is `baked`. If a
real
> GPU shows a small share of the frame, close it with that figure.

It fills gaps. It does not go ahead of what is planned.

## What next

1. S1 to S4, N1 to N3, and the suites. S2 touches the pass, so the lighting suites run again after it.
2. Squash the work in progress commits, file LGT-76, set LGT-71 to `review`, open the PR.
3. Tell me only if S1's line is still there, if S2 grows, or if a golden moves.

## Not checked

- That the black line of S1 goes away with the fix. I infer it from file times and texel counts.
- The full suites, which were still running. All test results, times and sizes are yours.
- Any real GPU, and any world larger than these rooms.
- The claim on mirrored instances by a picture; it is found by reading.
- The regions in my table are rectangles that I chose: the right wall is x 400 to 600 and y 60 to 300, the table's
  foot is x 230 to 415 and y 290 to 400.
