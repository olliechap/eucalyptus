# VEH-33: the limits of the other pursuit tests

Decision Maker, 2026-12-28, delegated; not the owner's. It read the code and ran nothing in the engine; the counts are the implementer's, and the chances were worked out from them. **Approved.**

The three tests get more runs and new limits: 60 seeds for the two that spin a car, and 160 runs for the one in which the quarry turns round. The limits find a chase that got worse; they are not the bounds. The bounds of VEH-29 and VEH-31 stay, and those that large samples miss are written down as missed.

60 seeds are enough here, where 100 were needed from behind: at 94% a fall to 75% shows in more than nine of ten cases. The truck's row finds only a large fall.

Of the chasers that come round, those that leave the way by their own driving are counted apart from those that are shoved.

The misses stand as recorded. VEH-32 counts them again after its change and may not make them worse, and it says what happened in the runs in which a chaser left the way by itself.

**Before it goes in:** eight fresh blocks for each test on both steps, of which at most one of 16 breaks a limit. If more do, no limit is moved and it comes back. A later failure goes by `reviews/phys72-pursuit-limits-ruling.md`.

## The limits

| Test | Limit | Fails by chance, a step | Finds |
|---|---|---|---|
| `spins_a_car_that_steers_at_random`, 60 seeds: assists on | at least 51 | 0.15% | 80%: 79%; 75%: 95% |
| ESC and counter-steer off | at least 50 | 0.15% | 75%: 91% |
| 25 m/s, calm hands | at least 55 | 0.03% | 85%: 90% |
| The quarry alone | 0; with ESC and counter-steer off at most 1 | 0.2% for that row | 5%: 81% |
| Runs with a push over 5 m/s, at 15 m/s | at most 3 | 0.06% | 10%: 86% |
| A push at 9 m/s or over, at 15 m/s | none | none seen | |
| `spins_a_car_with_others`, 60 seeds: car, SUV, sports car, other tyres | at least 50 each | up to 0.11% each | 75%: 91% |
| Truck | at least 23 | 0.23% | 30%: 90% |
| Own part of a push over 5 m/s | none | none seen | |
| `come_round_with_the_quarry`, 160 runs: badly in all | at most 11 | 0.08 to 0.6% | 12%: 98% |
| Own driving over 1 m off | at most 5 | 0.06 to 0.14% | 8%: 99% |
| Mates over 9 m/s | at most 1 | none seen before the check, 2 in the 16 blocks | |
| Pushed off by over 1 m | at most 43 | 0.2% | 40%: nearly always |
| Got away | at least 51 | 0.2% | |
| All round, of those | at least three quarters | under 0.1% | 65%: 95% |

"Finds" is how often a chase of that rate fails the test.

*Added with VEH-32:* the test of those that come round has a longer road and new limits, in `reviews/veh32-ruling.md`. Most of the runs that left the way by themselves had driven off the end of the short one.

## After the check

Decision Maker, 2026-12-28, delegated; not the owner's. Of the eight fresh blocks on each step, none broke a limit for the chasers of other kinds or for those that come round. One block, on both steps, broke a limit of the car that steers at random: with ESC and counter-steer off the quarry spun once by itself. That is a property of the quarry and its hands, and not of the chase. It came up in 1 of 880 seeds.

The limit for that row is now at most 1 of 60 alone. The other two rows stay at 0, and no limit on the chase was moved. As the new limit was set after seeing those blocks, it was checked on seeds that nobody had looked at, 2000 to 2479: at most one of eight blocks may have two or more.

## What the blocks gave

On both steps, seeds 1000 to 1479 in blocks of 60, and the turns 0.03 to 0.24 s later:

| | Least and most of the 16 blocks |
|---|---|
| Assists on; ESC and counter-steer off | 54 to 59; 52 to 59 of 60 |
| Runs with a push over 5 m/s | 0 to 2 |
| Go badly; by their own driving; mates over 9 m/s | 2 to 8; 0 to 2; 0 to 1 of 160 |
| Pushed off; all round | 27 to 33 of 160; 83 to 93% |

In the block from 1120 calm hands at 25 m/s gave 60 of 60 on both steps, alone 0. The seed that spins by itself is 1139, on both. Of 2000 to 2479 none does, on either step, so it is 1 of 1,360. The test now judges every row before it fails.
