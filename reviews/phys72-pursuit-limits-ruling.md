# The limits of the pursuit tests

Decision Maker (delegated), 2026-12-27, read on `a043465ea`. A delegated ruling, not the owner's own. Nothing was run here: the counts are those handed in, the chances were worked out from them.

**The tests get more runs and new limits. The bounds of VEH-29 and VEH-30 stay, and those that are missed are written down as missed and go to VEH-32.** So this is no weakening to get green, as long as both halves go in together. The tests without the documents would be one.

## Why

- **From behind, 16 of 20 was never what the chase does.** It holds 699 of 1000 on the default step and 671 of 1000 on the in-house step. At such rates 16 of 20 comes up about one time in five. The recorded 17 was luck.
- **The steps do not differ.** 69.9 and 67.1 % are 1.3 standard errors apart. The failures are no fault of PHYS-65, 66, 72 or 73.
- **In bends**, at most 3 of 54 fails nearly every second time where 6.4 % leave their way.
- **"None over 9 m/s" asks more, the more runs there are.** On a large sample it must be a share.
- **Not proposed, and found:** a tenth of pushes over 5 m/s is the true rate itself (10.0 and 10.2 %), so that limit too was a coin toss.

**What is lost.** One freak push no longer fails the test from behind. Its speed is printed. The limits from beside get tighter in return.

## The limits

Seeds count from 0. They are not to be chosen, nor changed to pass.

| `holds_a_car_that_steers_at_random` | From beside, 20 seeds | From behind, 100 seeds |
|---|---|---|
| Held | at least 18, as before | at least 54 |
| Pushes over 5 m/s | none (was a tenth) | at most a sixth |
| Pushes at 9 m/s or over | none | at most 3 in 100 |
| Own part over `most_ram_mps` plus 1 | none, as before | at most 3 in 100 pushes |
| Mates over 5 m/s | none (was an eighth) | at most a sixth |
| Mates at 9 m/s or over | none | at most 2 in 100 |

| `stays_on_its_way_in_bends` | Limit |
|---|---|
| Stop, the 54 cases | none leaves its way before the quarry stands, as before |
| Box, the 54 cases at their speed, 0.06 and 0.12 m/s faster: 162 runs | at most 20 leave their way; at most 5 by over 1.0 m; at least 114 held |

**How sure they are.** Pushes of one run go together, so their counts were taken to spread 1.5 times as much as if each stood alone. That factor is an estimate.

| | Fails by chance, a step | Finds |
|---|---|---|
| Held from behind | 0.25 % at 67 %, 0.03 % at 70 % | a chase that holds 50 %: 76 %, on both steps 94 %; 45 %: 96 % |
| Shares from behind | under 0.3 % each | twice as many over 5 m/s: over 85 %; four times as many pushes at 9 m/s: over 90 %. Weak for mates at 9 m/s, which are rare: four times as many, 18 % |
| Leave their way | 0.2 % at 6.5 % | 15 %: 80 %; 20 %: 99 % |
| Held in bends | 0.13 % at 80 % | 65 %: 91 %; 60 %: over 99 % |

Together about one change in fifty that moves bits fails by chance. A chase that holds 60 % from behind mostly passes: to see that takes 400 seeds or more, by hand.

60 seeds were weighed and refused: they find a chase that holds 50 % only every second time. 200 would find it nearly always, for twice the time. The runs added are 80 and 108, against some 600 short ones that the file has.

## What must hold before it goes in

1. The new tests pass on the merged tree, on both steps.
2. Seeds 1000 to 1800 in eight blocks of 100, on both steps: at most one of the 16 blocks breaks a limit from behind.
3. Of the 432 runs in bends at most 5 a step are over 1.0 m off. The count was not handed in, only the furthest.

If one of them fails, no limit is moved. It comes back with the numbers.

**A later failure.** The limits are not moved, and the seeds neither. 400 seeds, or the 432 bends, are run on both steps, before and after the change. If the rates are the same within two standard errors, that is written in the pull request and comes back here. If not, the change made the chase worse.

## Where it goes

In the pull request of this branch, as a commit of its own, after pull request 1196 is merged and this branch is on top of it. 1196 stays as it is: it does not trip the limits, and the bends were measured with it. If 1196's own merge check fails on these limits alone, the commit goes into 1196. If this branch is ready long before 1196, the bends are measured without it first.

## The documents

They keep the bounds, give the rates of the large samples and name the misses. VEH-29 and VEH-30 stay `done`: what they built is unchanged, and VEH-32 has the misses. The owner may see that otherwise.

**Two packages are filed.** VEH-32: the misses. VEH-33: the other pursuit tests with limits on 16 or 20 runs, which may be as lucky; they were not looked at here.

**Not checked:** how far the pushes of a run go together; whether the three speeds of a bend are as good as three runs that have nothing to do with each other; from beside with 1196; the time in a debug build.

## Measured after the ruling

Release, with VEH-31, on both steps. The conditions hold, and no limit was moved.

- Seeds 1000 to 1800 in blocks of 100: none of the 16 blocks breaks a limit. Held: 62 to 76 on the in-house step, 64 to 72 on the default one.
- Of the 432 runs in bends, 2 on the in-house step and 1 on the default one go over 1.0 m off their way.
