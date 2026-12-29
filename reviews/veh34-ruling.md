# VEH-34: all come round

Decision Maker, 2026-12-29, delegated; not the owner's. It read the code and ran nothing; the counts are the implementer's. **The first version failed its check. The second is approved**, when the points at the end are in.

- *The cause.* Two of three that were late never came round. Two turned side by side and locked nose to nose across the road, or one waited right beside one that turned and was in its way.
- *The first version* had the one that waits drive on, at up to 3 m/s, and turn further along. It was approved on 96% all round. **It then failed the check on eight fresh blocks**: three of the eight broke the limit on how often not all are round, where one was allowed, and all were round in 255 of 294 runs (87%), under the 9 in 10 asked. The first figure came from runs at two speeds only.
- *The second version.* One that is shut in for 2.5 s with another across the way beside it may turn over the edge, aiming for no more than 0.5 m. One drives on only where enough of the way is left. One that drives at over 1 m/s and comes no further round, beside another that also drives, backs off: two had leaned on each other and driven 202 m off the beginning of the way.
- *A second check failed.* That last rule first began at 2 m/s. In the sweep of two side by side, on Rapier's step, one pair of SUVs leaned on each other at 1.9 m/s and got 37.9 m before the beginning of the way, where 15 m was allowed. The code before VEH-34 gave 36.7 m for the same pair. The rule now begins at 1 m/s, no limit was moved, and the judged runs, all sixteen blocks and the sweep were counted again. That row is at 13.0 m now.
- *What came of it.* It was tuned on four of the first eight blocks, so those prove nothing. On eight others, both steps, all are round in 256 of 271 of the runs in which the quarry gets away (94%): met. No block of these broke a limit. They had been looked at once with the code before the last change, but nothing was tuned on them.
- *What it costs.* An SUV beside another may get over the edge by more than 1 m: on the engine's own step in 2 of 120 runs, by 1.7 m at most, for none before; on Rapier's in 4 of 120, for 4 before. In return, pairs of SUVs of which one never comes round went from 14 of 120 to 0 on the engine's step. The limit, 4 of 60, is close to what Rapier's step gives, and may fail by chance.
- *A wreck that stands askew.* The car cannot tell it from another chaser and goes over the edge for it too, by 0.72 m at most. On a 10 m way it touches none in 15 places. On an 8 m way it brushes up to 3 of 15, as the code before did on the engine's own step. The first ruling asked for none; the test allows 5 of 15 there, and the follow-up package (VEH-35) has it.
- *An older test changed.* `waits_for_one_that_is_further_on`, which `reviews/veh24-ruling.md` asked for under VEH-31, failed on both steps: it held a chaser to waiting where it now drives on. It asks for the new rule where enough of the way is left, and for the old one, unchanged, where it is not.
- *The limits*, 160 runs: the quarry gets away in at most 26, in at most 3 of those not all are round, and it turns round in at least 67. None was moved after the failed check. The first two fail by chance in about 3 to 5% of harmless changes on Rapier's step.
- *Where the way begins*, two side by side: judged by the whole sweep, not by single runs as first asked, since these are chaotic. No row is worse at coming round.
- *The time.* These samples make the debug tests of `pursuit_box` take about 80 CPU minutes a step. That is accepted for now. Smaller samples in debug are not, since the merge check runs debug. A build package (BUILD-52) looks at optimising the physics crates in tests.

**Before `review`:** the edge in the documents, the suites and the merge check. The sweep and the wreck are tests now and pass on both steps. Any change to the code but comments and format means the judged runs and the unseen blocks again. If a check fails, no limit is moved and it comes back. A later failure goes by `reviews/phys72-pursuit-limits-ruling.md`. A person marks it `done`.

## The limits

| Come round, 160 runs | Limit | Now, both steps | Fails by chance | |
|---|---|---|---|---|
| Got away | at most 26 | 17, 15 | about 3 to 5% on Rapier's step | in place of at least 18, which a better chase fails |
| Not all round, of those | at most 3 | 1, 2 | the same | in place of all round in 3 in 5 |
| The quarry turns round | at least 67 | 84, 84 | | so that it does not pass without a chase |

The other limits of that test stay (`reviews/veh32-ruling.md`).

| Two side by side, 60 pairs a row | Limit | Before | Now, both steps |
|---|---|---|---|
| Car, SUV: one never round in 45 s | at most 1 | 3 to 7 | 0 |
| Car, SUV: not both round in 30 s | at most 6 | 7 to 10 | 0 to 2 |
| Car, SUV: over the side edge by over 1 m | at most 4 | 0 on the engine's step, up to 2 on Rapier's | 0 to 3 |
| Motorbike: one never round in 45 s | at most 16 | 9 | 9 |
| Before the beginning, where the way begins 0 m behind | none over 15 m | 12.9 m, Rapier's 36.7 m | 13.0 m |
| The same, 60 m behind | none over 1 m | 0 | 0 |

Rapier's step has 3 of 60 SUV pairs over the side edge in one row. If that is its true rate, a harmless change breaks "at most 4" about one time in six; if both rows' 4 of 120 is, about one in twenty. If it breaks, count more pairs before the change is blamed.

| A wreck askew, 15 places | Touch it | Over the edge |
|---|---|---|
| 10 m way | none | at least one, by at most 1 m |
| 8 m way | at most 5 (now 2 and 3) | the same |

"At most 5" finds a chaser that brushes it twice as often about 60% of the time.
