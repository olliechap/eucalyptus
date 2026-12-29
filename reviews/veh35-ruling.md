# VEH-35: motorbikes side by side, and what touches

Decision Maker, 2026-12-29, delegated; not the owner's. It read the change and ran nothing; the counts are the implementer's. **Approved**, when the points at the end are in.

- *Motorbikes side by side.* They cannot back, and both turned at once, nose to nose. One now looks 2.5 radii of its turn for another, and goes on waiting once it has begun. Of 1,600 pairs that no tuning used, 2 never both come round, for 164 before. A pair takes about 2.4 s longer. The rule was narrowed afterwards (below): 32 of 3,200 pairs, for 288.
- *Off the way by themselves: a fault of the test.* It judged by boxes whether two touch, and took an SUV or a leaning motorbike that the quarry was pushing for one that drove off. It asks physics now. Then no SUV and no motorbike of 160 leaves by itself, with the old code too. `reviews/veh34-ruling.md` had asked for this package because of those counts; they were wrong. At other speeds motorbikes still do, in 20 of 1,600 runs.
- *What that measure misses.* One that drives off while it leans on a mate counts as pushed. The limits on "pushed off" and "badly" are there for it.
- *A wreck askew.* A third, smaller margin keeps the car off it: 1 brush in 340 places on each step, for 11 and 14. Ten touch it at up to 0.54 m/s after they are round, in ordinary driving; that stays. The test has 110 places for 30. Its limits allow more in number and in metres, since the new places are harder and the old code does worse on them.
- *Known limit.* On an 8 m way beside a wreck about four in ten never come round, before and now. There may be no room. The test limits it, so that standing still does not pass.
- *VEH-34's counts* are no worse: 960 runs of cars and of SUVs each, old against new.

**Before `review`:** the limits below; four blocks at unused speeds for cars, SUVs and motorbikes, on both steps, of which at most one a kind breaks a limit; the time of a call; the debug runs and the merge check. If a block check fails, no limit is moved and it comes back. A later failure goes by `reviews/phys72-pursuit-limits-ruling.md`. A person marks it `done`.

## The rule for motorbikes was narrowed after the ruling

The debug runs found a fault in the change that was ruled on: a motorbike waited for parked cars too, drove far past two of them and touched one on its way back. It now looks further, and goes on waiting, only for what moves faster than 0.3 m/s; for what stands it does as it did before this package. Cars and SUVs run the same code as before the mend. Checked again:

- *Pairs*, 1,600 that nothing had used, both steps: 27 never both come round, for 124 before the package. On the 1,600 of the text above it is 5, for 164.
- *Parked cars*: none touched in 40 places from 0 to 15 m ahead, on each step, nor in the test, which has nine for six.
- *Motorbike blocks* at four more unused speeds: below.

## Limits, and the rates they rest on

The rates are means of 160 runs, on the engine's step and on Rapier's: SUVs from 480 runs a step, motorbikes from 800. The limits for cars are unchanged.

| Of 160 | SUV, limit | SUV, rates | Motorbike, limit | Motorbike, rates |
|---|---|---|---|---|
| Goes badly | at most 10 | 4.7, 4.0 | at most 19 | 9.2, 5.6 |
| Leaves the way by itself | at most 3 | 0, 0 | at most 8 | 2.8, 1.2 |
| Chasers meet at over 9 m/s | at most 5 | 1.3, 1.0 | at most 8 | 2.2, 0.6 |
| Pushed off by over 1 m | at most 43 | 27.3, 28.7 | at most 44 | 28.6, 26.2 |
| The quarry turns round | at least 75 | 93.0, 95.7 | at least 28 | 45.4, 48.0 |
| It gets away | at most 50 | 35.0, 36.0 | at most 66 | 44.8, 46.8 |
| Of those, not all round | at most 8 | 3.3, 2.3 | at most 11 | 3.2, 3.0 |

"At least 28" is the 45.4 less three standard deviations of 5.7.

Two side by side: at most 4 of 60 pairs of motorbikes never both round. Beside a wreck, of 55 places a way: at most 1 brushes it as it turns; at most 8 touch it after that on the 8 m way and 1 on the 10 m way, below 1 m/s; at most 1.3 m past the edge; at most 31 never come round on the 8 m way and 3 on the 10 m way.

## The blocks

Both speeds of the test 0.23, 0.47 and 0.71 m/s higher and 0.31 lower, 160 runs each, both steps: **no block of the 24 broke a limit.** The most in any one:

| Of 160 | Car | SUV | Motorbike |
|---|---|---|---|
| Goes badly | 7 | 8 | 10 |
| Leaves the way by itself | 0 | 0 | 3 |
| Meet at over 9 m/s | 3 | 4 | 5 |
| Pushed off | 26 | 31 | 32 |
| Turns round, the fewest | 83 | 90 | 42 |
| Gets away | 16 | 41 | 50 |
| Not all round | 2 | 5 | 10 |

Motorbikes again with the narrowed rule, 0.19, 0.39 and 0.63 m/s higher and 0.27 lower, both steps: **none of the 8 blocks broke a limit.** The most in any one: badly 10, by itself 4, over 9 m/s 4, pushed off 34, turns round 42 at the fewest, gets away 50, not all round 10.

**The 15 old places on the 10 m way** still meet the old limits on both steps: none touches the wreck, and the furthest over the edge is 0.66 m on the engine's step and 0.83 m on Rapier's. The one that brushes it is a new place.

**The time of a call** that turns round, `bench_pursue`, medians of two runs each, before and now: 3.3 and 3.4 µs with 8 neighbours, 2.5 and 2.4 µs with 20, 4.3 and 4.7 µs with 40. The two runs of one build differ by up to 0.6 µs.
