# VEH-32: hold more from behind

Decision Maker, 2026-12-28, delegated; not the owner's. It read the code and ran nothing; the counts are the implementer's. **Approved**, when the checks at the end pass.

- *The cause.* The place in front was the weak one. The chasers steered along the quarry's straight line while it turned, and one beside its front corner took itself to be in front, braked and was wedged. Now they steer with its bend, and that one drives on.
- *What came of it*, 400 seeds on each step: 338 and 333 held, for 269 and 280 before. 80% was asked: met.
- *Three bounds were "none" and are rates now*, since every larger sample of such runs finds one more: at most 1 in 100 runs with an own part over 5 m/s, at most 1 in 100 in which chasers meet at 9 m/s or over, judged on 3,000 runs or more, and at most 1 in 100 runs in bends off by over 1 m, none by over 1.5 m. Counted: 1 in 170, 1 in 170, and 2 of 864. The old bounds were missed, and the build spec says so.
- *A cap on how fast a lost chaser passes the others* halved the hard meetings, 9 for 18 in 3,000 runs. That may be chance, and the bound is met without it. It is left out.
- *Coming round.* The test's road was too short, and driving past its end counted as leaving the way. On a longer one, almost none leaves it by itself. All are round in 79 to 84% of the runs in which the quarry gets away, where 9 in 10 were asked: missed, before this change too. VEH-34 has it.
- *The test limits* find a chase that got worse and are not the bounds. They are weak for hard meetings between chasers, which are rare.

**Before `review`:** an SUV and a truck as chasers, no worse than before; fresh blocks on both steps, of which at most one a test breaks a limit; the suites and the merge check. If a block check fails, no limit is moved and it comes back. A later failure goes by `reviews/phys72-pursuit-limits-ruling.md`. A person marks it `done`.

## The limits

| From behind, 100 seeds | Limit | Fails by chance, a step | Finds |
|---|---|---|---|
| Held | at least 73 | 0.1 to 0.3% | 70%: 70%; the old 67%: 88% |
| Pushes over 5 m/s | at most 1 in 12 | under 0.1% | the old tenth: over 80% |
| Mates over 5 m/s | at most 1 in 10 (was 1 in 12) | 0.1 to 0.5% | 12%: about 90%; the old tenth: half |
| Pushes at 9 or over; own part over 5; mates at 9 or over | at most 3 each | 0.2 to 0.3% | 7 in 100: 93% |

| Bends, 162 runs | Limit | Fails by chance | Finds |
|---|---|---|---|
| Off their way | at most 12 | 0.13% at the higher count | 10%: 83% |
| By over 1 m | at most 3 | under 0.1% to 0.7% | 5%: 96% |
| Held | at least 118 | up to 0.15% | 70%: 76%; 65%: 98% |

| Come round, 160 runs | Limit | Fails by chance | Finds |
|---|---|---|---|
| Badly | at most 11 | up to 0.08% | 12%: 98% |
| By their own driving | at most 3 | 0.08% | 5%: 96% |
| Mates over 9 m/s | at most 6 (was 3) | 0.07 to 0.3% | 5%: 69%; 8%: 98% |
| Pushed off by over 1 m | at most 40 | up to 0.2% | 30%: 90% |
| Got away | at least 18 | up to 0.2% | |
| All round, of those | at least 3 in 5 | 0.1 to 0.9% | half: 89% |

The limits from beside stay.

## Two limits moved after the first blocks

Decision Maker, 2026-12-28, delegated; not the owner's. The first fresh blocks passed, with one broken block in each of two tests. They also showed that two limits had been set on too few runs and would fail by chance too often:

- *Come round, chasers meeting at over 9 m/s:* at most 6 of 160 runs, for 3. The rate is 23 in 2,560 runs, against 17 before the change: no more than chance.
- *From behind, chasers meeting at over 5 m/s:* at most 1 in 10 of their meetings, for 1 in 12. The rate is 6.5%, and up to 9.6% in one block.

They were moved after the blocks had been seen. They are set from the rates of all blocks, not from the worst one, and count only once unseen blocks pass: from behind, seeds 11000 to 11799; come round, the turn 0.008, 0.042, 0.075, 0.108, 0.158, 0.192 and 0.225 s later. All limits of both tests count, on both steps, and at most one block a test may break one. If more do, no limit is moved again and it comes back.

Both limits are weak: they find a chase that got much worse, not one as it was before. The first come-round blocks were seven and not eight: a turn 0.24 s later falls on the same tick as the test's own next one.

*Other sizes, from behind, 200 seeds, engine's step:* the SUV held 177, for 149. The truck never catches the hatchback, before or after, so its runs say nothing about this change.

## What the blocks gave

The unseen blocks: none of 16 from behind and none of 14 that come round broke a limit. Least and most of a block, both steps:

| | First blocks | Unseen blocks |
|---|---|---|
| From behind: held of 100 | 75 to 94 | 78 to 90 |
| Mates over 5 m/s | 4.6 to 9.6% | 5.3 to 9.9% |
| Own part over 5; mates at 9 or over | 0 to 2; 0 to 1 | 0 to 2; 0 to 2 |
| Bends: off; by over 1 m; held of 162 | 0 to 4; 0 to 1, by 1.22 m; 134 to 141 | |
| Come round: badly; by themselves | 2 to 7; 0 to 1 | 1 to 7; 0 to 1 |
| Mates over 9 m/s; pushed off | 0 to 4; 23 to 29 | 0 to 3; 23 to 30 |
| All round, of those that got away | 76 to 97% | 74 to 91% |
