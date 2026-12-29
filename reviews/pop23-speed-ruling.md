# POP-23: the speed of a town of trips (2026-12-29)

Decision Maker (delegated by the project owner). Read: your figures; `src/trips.rs` and the town tests of
`tests/trips.rs` as they stand uncommitted in the worktree; `tests/support/roads.rs`. Nothing was built or run.

**Ruling: 0.85 with lights stays. Without lights the limit is 0.75, once one experiment by hand shows that the rules
for trips are not what costs the speed. The 113 of 1,207 given up are accepted as a printed figure, with a loose guard
of 80 % `There` for the towns of 250 cars.**

## 1. The speed

My 0.85 was an estimate for both towns, and for the one without lights it was wrong. The new limit is set after the
measurement. So it proves nothing about the cause: it only catches a later change for the worse. It is worth having
for that, and the cause needs its own answer.

What the limit is for: a car on a trip must not hold up others because of its trip. That the shortest ways turn more
often and meet in the middle is no fault of this package. Whether the loss comes from turns or from crowding does not
matter here, for both come from which streets are chosen. So crowding need not be proven, and wandering cars at the
density of the middle are not needed. They would also show little: cars that are held up raise the density themselves.

What has to be ruled out is the other cause, the rules of step 4. They are the only place, besides the choice of
streets, where a trip that does not stop touches how a car drives.

**The experiment, by hand.** Town of 150 cars, no lights, 20 min, seeds 7, 8 and 9: wandering, trips as built, and
trips with both rules of step 4 left out (changing lanes for a turn, and not leaving the right lane for a gain).
Compare the mean of the three ratios to wandering.

| Result | What follows |
|---|---|
| Without the rules the mean ratio is higher by 0.05 or less | The rules are not the cause. 0.75 stands |
| Higher by more than 0.05 | The rules cost speed. Do not set 0.75; send me the numbers |

In the same runs, and in three with lights, look at each seed as built. If one is under its limit (0.85 with lights,
0.75 without), send me the numbers and do not move the limit. The test itself keeps the seed it has.

One thing to change first: `Again::next` draws the places from the member and the count alone, so all seeds share the
same places, and most of the pattern of load with them. Put the seed of the run in, or three seeds say little. The
figures of the tests change a little with that; the limits do not.

More cars will miss their turn with the rules left out, so the streets differ a little too. That is why the bound is
0.05 and not less.

**Comment in the test:** "Cars on trips are slower than wandering ones: the shortest ways turn more often, and more of
them lead through the middle. Without lights 0.81 was measured, so the limit there only catches a change for the
worse. See reviews/pop23-speed-ruling.md." Say "more of them lead through the middle", which you measured, and not
that crowding is the cause.

## 2. Those that give up

Accepted. The 95 % was for 150 cars and holds there: all of 927 with lights, 1,410 of 1,417 without. In the full
`wide_grid` 91 % arrive. That town is the hardest there is: 250 cars on 16 junctions, no lights, and lanes that end.
And the rule is strict near the place: a car that has once planned from 60 m away can hardly plan from 50 m nearer, so
from there on nearly every new plan counts. It has six tries, and then the game is told. That is what D6 meant.

- `a_full_town_of_trips_keeps_moving` prints it already. Let it also assert at least 80 % `There` in each. This too is
  a guard and no proof.
- Do not change six plans or 50 m to get a better figure.
- Write the limit down, in the spec and the guide: "In full streets a car may give up near its place: 9 % did in the
  fullest test town. The hook says so; send it again if it matters."

## 3. In the documents

- The row `a_town_of_trips_keeps_moving` in the build spec, with the two names the test has now: "at least 85 % of the
  wandering town's mean speed with lights, 75 % without", "at least 80 % `There` with 250 cars", and under *by hand*
  the experiment with its figures. `reviews/pop23-ruling.md` stays as it is; this file goes beside it.
- One more limit: "Cars on trips take the shortest way and do not avoid full streets, so the middle of a town fills
  (POP-20)."
- POP-20's outline gets your figures: 0.90 and 0.81 of the wandering speed, and the samples for the middle and the
  corner streets. It is the package that can win this back.

The missed turns, 1.8 % and 1.1 %, are far under the one in ten at which I wanted a package for making room. None is
needed for these towns. The 746 in the full `wide_grid` have no number of turns beside them; print that too.

## Not checked

- The cause. Turns and crowding are both your reading, and I hold them likely, no more.
- How much the ratio differs between seeds. You gave 0.81 after 20 min and 0.84 for seed 8 after 8 min; 0.75 leaves
  0.06 below the lower one, which is a guess at the spread until the three seeds have run.
- Why cars in the full `wide_grid` miss so often, whether for want of a gap or after 2 s of waiting.
