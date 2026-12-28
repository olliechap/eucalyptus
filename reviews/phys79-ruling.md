# PHYS-79: rings of hinges with limits gain nothing

Decision Maker (`claude-opus-5-6`), 2026-12-27, on `73794d02c`. A delegated ruling, not the owner's own. (M) measured here, in release, in copies of this commit and of the one before it; (E) from the evidence handed in; (R) read.

**Approved with three changes, all of them text.** The cause is the right one. My guess in PHYS-75 that the solver was at fault, which the scope repeats, was wrong. PHYS-79 may be `done` when the changes are in and "What closes it" holds. No further ruling is needed.

## The cause

The claim was tried in ways that do not use the new code (M). 600 rings each, in-house:

| | Code | Over 1.5% more | The most | Farthest past a limit |
|---|---|---|---|---|
| The test's rings | before | 497 | 9.7 times | |
| The same hinges made as a D6, which always heeded its frames | **before** | **0** | 1.013 | 0.03 rad |
| The same hinges, frames not turned, limits moved by the corner's angle | **before** | **0** | 1.013 | 0.03 |
| The test's rings | now | 0 | 1.013 | 0.03 |
| Frames not turned and limits not moved | before and now | 497 | 9.7 | |

The second and third rows settle it: the old code has no fault with these rings once it is told of the right limits. The last row is the same before and now, so hinges whose frames are not turned are not changed.

## 1. What a turned frame means

**Right to mend, and not to refuse or only to write down.**
- `JointDesc` has two whole frames. Fixed joints, ball joints with limits and D6 heed their turn. A hinge and a slider that take it and say nothing are a fault.
- An error would forbid the only way to say where 0 is for two bodies that do not lie alike, and which way the axis lies in each of them.
- It is mended in one place that all joints go through, on both steps and in regions (R).

**What changes for others** (R).
- *Stored*: a scene or a `Joint` that has a hinge or slider with a turned frame is read as before and acts otherwise. No format changes, so nothing refuses it. No code here has one, by the evidence.
- *Replays*: only those with such a joint.
- *Networks*: nothing sent changes. A client and a server of different builds would differ on such a joint.
- *Snapshots of bodies*: they fit as before. What such a joint pushed is kept along its frame's axes, so one from before this commit starts it with pushes along the wrong ones for a moment. That is accepted.

A game must be told, since nothing else tells it: change 1.

## 2. Rings whose limits cannot be met

**A fair close.** What such a ring is asked for cannot be had, and there is no right answer for a solver to find. The guide says how to build it right and what happens if not. What was tried costs 200 lines, a pass for each stop and stops that stay past their ends (E), and is rightly left out. Nothing more is owed and nothing is filed. The gate counts as met: its 600 rings were meant to have limits that can be met, as the test's own comment said.

I tried one more kind: rings whose limits can be met, but which begin outside of them, bent in and out by turns (M).

| They begin outside by up to | Over 1.5% more, of 600 | The most |
|---|---|---|
| 0 | 0 | 1.009 |
| 0.15 rad | 1 | 1.016 |
| 0.35 | 4 | 1.022 |

They come inside and stay there. So what `JointKind::Revolute` says of bodies that "begin outside of" their limits is not so: change 2.

## 3. The backend

**Fine.** 2 of 600 at 1.017 (M) is next to nothing, it is another's solver, and the test is of the in-house one. The bar need not be moved for it. `hinges_and_sliders_lie_as_their_frames_do` runs on both steps, and that is what this package changed there.

## 4. Tests and texts

The tests are right. The new one turns the axis and the arm's own body too, so frames that were taken in the wrong order would fail it (R). The guide is right and plain.

## Required

1. **`progress.md`**, a line for games that move to this commit: "Hinges and sliders heed the rotation of `frame_a` and `frame_b` (PHYS-79), on both steps. A game that turned them, which did nothing before, sees the axis and the 0 of the limits turn with them. Where they are not turned nothing changes."
2. **`JointKind::Revolute`**, the comment: "Limits that joints in a ring cannot all meet pull against each other for as long as the ring lasts, and it may gain speed." The words "or that the bodies begin outside of" go.
3. **The build spec, PHYS-79**:
   - The scope's "So `docs/guide/bodies.md` says to use ball joints instead" is told as what was so before.
   - "Found" gives the two rows of proof above: as D6, and with moved limits, 0 of 600 on the code before.
   - "with limits that cannot be met" is told apart from the gate's 600, and the gate is said to be met for limits that can be.
   - This file is named.

## Gates

| Gate | Found |
|---|---|
| None of the 600 over 1.5% | Met, 1.013 at the most (M) |
| Joints part by no more than before | Met, 1.1 mm for 8.2 (M) |
| The bound of 20 times is gone | Met (R) |
| The city, 2% | Not counted. Not needed: nothing that runs in a step has changed (R) |

## What closes it

1. Changes 1 to 3. They are text, so no suite is run again for them.
2. `cargo test -p euc_physics -p euc_vehicles` on both steps on this commit's code, with no golden changed.
3. `xtask ci --affected` after `git fetch origin main`.

## Not run

The suites, the two tests of this package as they stand, debug builds, clippy, `xtask ci`, instruction counts, ARM and WebAssembly.
