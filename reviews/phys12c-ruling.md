# PHYS-12c: ragdolls on the in-house solver

Decision Maker (`claude-opus-5-6`), 2026-12-28, on `6da2cb5dc`. A delegated ruling, not the owner's own. (M) measured here, in release on a cloud machine of four cores that was busy with other work (load 8 to 14); (E) from the evidence handed in; (R) read.

**Approved with changes.** The gate is met and the change to the step is right. The changes are to texts only. One of them matters: the reason given for the ways that still go over is wrong. PHYS-12c may be `done` when changes 1 to 4 are in and "What closes it" holds. No further ruling is needed then.

| Question | Ruling |
|---|---|
| 1. The gate | **Met.** It may close with the ways that go over recorded. No more work is asked for |
| 2. The repeated stage | **Right, and eight times stays.** Its worst case costs more than the texts say: change 2 |
| 3. The tests | **Honest, and strong enough.** One of the four tells the new step from the old: change 3 |
| 4. The texts | **Changes 1 to 4** |

## 1. The gate

- **"A hard snap" is a pose snapped to**, past a limit at full strength. The 0.17 beside it in the scope is what `a_target_outside_the_limits_rests_at_them` reads on the backend's step (`physics-vehicles-ruling-2.md`; 0.169 (M)). On the in-house step the same test reads 0, on this commit and on a build from before it (M). So this half of the gate, by its letter, was met before the change.
- **The pile is stable.** 48 ways, all asleep within 6.3 s, half within 4.2 (M).
- **The package asked itself for more**: thrown, struck and flung ragdolls. That is the better question, and what the change is for.

How many ragdolls go over 0.05 rad (M):

| | Step as before | Now |
|---|---|---|
| Ways of my own, not from the test: 250 at each of four speeds | 133 of 1,000, worst 0.29 | 0 of 1,000, worst 0.034 |
| The test's 640 ways | 109 (over any of its three limits) | 0, worst 0.036 |
| The test's scenes, seeds 0 to 439 | not run | 7 of 7,040, worst 0.094 |

The last row agrees with 13 of 16,000 (E). One in a thousand, for a tick or a few and by at most 0.1 rad, at speeds where the backend's step is off by up to 1.2, is no reason to hold the package. The texts must not say "never": change 4.

**Why they go over is not what the text says.** It blames limits that are worked out for small turns. I ran the same scenes with other numbers of passes (M):

| At the most | Over, of 7,040 |
|---|---|
| 8 | 7 |
| 12 | 4 |
| 16 | 2 |

So most of them are over because the eight passes run out before joints and contacts agree. A driven ragdoll at 3 m/s (kind 3, seed 80) is one, and no bone turns far in a substep there. One way (kind 0 at 20 m/s, seed 136) gives the same figures with 8, 12, 16 and 32, so there the passes do not run out, and the small turns may be the reason. I did not look further.

## 2. The change to the step

**Correct (R).** Both halves keep the sum of what they pushed and clamp that sum, so going over them again nears one answer and does not push twice. The springs' limits are counted from the start of the substep (`note`), which is outside the loop. The passes after the move did the same already, up to 4 or 12 times. When the first pass is enough, the loop ends having done exactly what the old code did. Without joints or without contacts the count is 1 and nothing is even compared. A speed that is no number ends the loop.

**Deterministic.** The loop ends by the speeds of its own island, read in order, and keeps nothing for the next tick, so snapshots need nothing new (R). 12 ragdolls thrown in a heap gave the same bits with 0, 1 and 3 workers, and after a restore in the middle of the blow (M; the most passes was set to 16 there).

**Other worlds with joints (M).** Everything I tried is as good or better:

| | Before | Now |
|---|---|---|
| Car on four motored hinges, over bumps and into a wall: a wheel off its axle, mm | 9.1 | 0.7 |
| Door with stops, struck by 20 kg at 30 m/s: off its hinge, mm | 4.5 | 0.4 |
| Hanging bridge, five loads of 200 kg dropped on it: lowest, m | 4.681 | 4.681 |
| The same after 15 s | still | still |
| Weld of two boxes that land on one another's side: breaks under, N | 3,290 | 3,299 |
| Plate of 1,000 kg laid on a ragdoll: past a limit, rad | 0.015 | 0.009 |
| Plate driven down on a ragdoll that has no room: past a limit, rad | 0.094 | 0.027 |

The car also drives off its bumps sooner. The suites of vehicles and netcode pass (E).

**Cost.**

- **Heaps over their whole fall: 7%** (E).
- **The moment of landing is dearer.** 60 ragdolls that land together at 8 m/s, one core: the mean step of four seconds goes from about 10.5 to 12.5 ms, and the dearest twentieth of the steps from about 16 to 24 (M). That is half as much again, in the ticks that were the dearest already.
- **The bound.** An island takes at most 8 passes before the move for 1, beside the 4 (or 12) after it. So its passes at most rise from 5 to 12, or from 13 to 20.
- **What is crushed for good stays there**: under the driven plate two substeps in five take all eight, 3.8 on average (M). One such body makes its whole island go again.
- **A city of 2,490 bodies with 50 ragdolls: no loss to see** in this machine's noise (M).

**Eight stays.** Sixteen would leave 2 of 7,040 in place of 7, and take the dearest twentieth of steps from about 23 to 30 ms (M). That is not worth it by default. The number is one constant, should a game ever need the other.

## 3. The tests

- **`hard_knocks_stay_within_the_limits` fails on the old step** (M), at its thirteenth way, and with passes twice and always. The two seeds of a debug build are enough too: 3 of their 32 ways are over on the old step.
- **The other three pass on the old step** (M). They hold the gate, and do not show the change.
- **Leaving the backend out is right.** The gate is for this step, and the backend's is known not to hold. The comment says so. On the backend the test reads "ok" without testing anything, which is acceptable because the package's text says what the backend does.
- The angles are measured from the bodies' poses and not from what the solver thinks. The depth and the gap are held as well, so limits cannot be bought with sinking.

## Required

1. **`docs/game-engine/build/simulation/physics.md`, PHYS-12c, "Limits".** Replace the reason, from "a bone then turns" on. Say that most of these ways go over because eight passes run out before joints and contacts agree: of 7,040 ways 7 are over with 8, 4 with 12 and 2 with 16. Say that small turns may explain what is left, and that this is not shown. Say that slower ones are among them too, one at 3 m/s.
2. **The same section, the cost.** Beside the row of processor time, or under the table, add the landing (60 ragdolls at 8 m/s: the dearest twentieth of the steps up by about half, the mean by about a fifth), the bound (5 passes to 12, or 13 to 20 where laden), and that what is crushed for good goes on taking them. Say why it is not 16.
3. **The same section, "Tests".** Say that `hard_knocks_stay_within_the_limits` is the one that fails without the change, and that the snapped pose read 0 before it as well. Say in so many words that the gate is met, by which tests.
4. **Texts that promise too much, or are missing.**
   - `docs/game-engine/modules/simulation/physics.md`, the paragraph of PHYS-12c: "stays within 0.05 rad" becomes "nearly always stays"; add to the last sentence that about one in 3,000 slower ones does too (E: 4 of 12,000).
   - `progress.md`, the bullet of PHYS-12c: the same, with "13 of 16,000 ways do not".
   - `progress.md`, "To do", **P5**: "(PHYS-12c)" becomes "(PHYS-12c, review)".
   - `docs/game-engine/build/simulation/physics.md`, the list of what is built at the top: add PHYS-12c after the line of PHYS-12b.

## What closes it

- Changes 1 to 4.
- `cargo test -p euc_physics -p euc_vehicles -p euc_netcode` with `test-faults`, in debug as well. Release has passed (E).
- No golden changes. If the check finds one outside these three crates that moves, that is looked at and explained, not just written anew.
- `cargo run -p xtask -- ci --affected --test-jobs 4` after a fetch of `main`, on the commit that is merged.
- The merge. The branch stands on PHYS-67, PHYS-78 and PHYS-81, which are in `review`, so it goes in with them or after them. They are not its dependencies: those are PHYS-11c and PHYS-12b, both `done`.
- Then `done`, and not before.

## Not run

The debug suites, `xtask ci`, and the suites of vehicles and netcode were not run here. The comparisons of passes were made with a build of this commit outside the worktree in which the two numbers could be set from outside; with 1 pass it is the old step by reading, and it was not compared bit for bit with the commit before. That build is gone. The 16,000 ways, the 1,200 and the heaps of 160 are the implementer's.
