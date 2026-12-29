# POP-20, Congestion: review of the figures and the change (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: `7c8e26da` on `congestion` in `wpart45`, its diff from
`ca52ad97`, POP-20's text, and `git diff` in `pop31`. Nothing was built or run. The figures are the coordinator's.

**Verdict: accepted. The measurement passes and the change is what was ruled. Before the merge: one short measurement
of the smoothing time by the rule in R1, which may change one constant, and two texts (R2, R3). No second look is
needed if it comes out as told there. The small change in POP-31 is all right as it is.**

## Before the merge

**R1. Measure 30 s, and 20 s only if 30 fails.** You are right to ask. My 60 s was a judgement and it swings.
- *It is a real swing.* 1,526 trips an hour are about 127 in 5 minutes. If each driver tossed a coin, a share would be
  off by 0.044 (one standard deviation), and the worst of ten windows would be about 0.60. 0.68 is four deviations, and
  0.55 over 2 s is steadier than coins. One seed at 0.68 against a limit of 0.70 also says little about the next seed.
- *My reason for 60 s does not need 60 s.* It was that a red light must not turn drivers round. I worked it out for a
  lane of 100 m on which one car stands 20 s of every 33 (a small model of the formula, not the traffic):

| Smoothing | Seconds a red light seems to cost | One car that stops for 5 s | A jam of four is under 1 s after |
|---|---|---|---|
| 60 s | 15 to 19 | 2.3 s | 282 s |
| 30 s | 13 to 21 | 4.5 s | 140 s |
| 20 s | 12 to 22 | 6.5 s | 93 s |
| 10 s | 7 to 26 | 11.7 s | 45 s |

  So 30 s is nearly as steady at a light as 60 and forgets a jam in half the time. 10 s sees single phases of a light
  and makes a short stop dear. Do not measure it.
- *The runs.* `it_does_not_swing` with seeds 7, 8 and 9 at 60 and 30 s, and the three towns of step 1 with it on, the
  same seeds, at 30 s.
- *The rule, set before the figures.* Take 30 s if, in the swing test, no window after the first ten minutes is over
  0.65 in any of the three seeds; and if the shares of the wandering speed are at least 0.971 without lights and 0.999
  with them; and if at least 3,260 trips arrive in the blocked town (that is 0.01 and 3 % less than at 60 s). If it
  fails, the same for 20 s. If that fails too, 60 s stays, and the worst share of the three seeds goes into the limits.
  Do not search further.
- *Then.* The test runs the three seeds, with 0.65 as its limit (at 60 s: the worst share plus 0.05). In
  `what_a_lane_costs` only the bounds of the 5 s stop change: 4 to 5 s at 30 s, 6 to 7 s at 20 s. `they_keep_out` gets
  its limit from the new figure less a third of the gain. "About a minute" becomes "about half a minute" in the comment
  of the module, the module spec and the guide. The table of step 1 gets the new column; the 60 s one stays beside it.

**R2. The density field: put my reason in place of yours.** Yours says that fewer cars in the jam would empty the
streets round it. It is the other way: they would fill. For the module spec:

> and the density field does not read it: a district has a number of cars to reach, so one that is not made in the jam
> is made round the corner, where it joins the queue. A jam keeps new cars out by itself, as each needs a gap.

**R3. Two figures for one test.** The build spec says 1,088 against 880 for `they_keep_out_of_a_blocked_street`, its
comment "880 and 1,102", and the limit 148 comes from 1,102. After R1 write the figure of the finished code in both.

## Your points

1. **The swing**: R1.
2. **A closed street, 35 without a plan: accepted as a limit.** I read `draw`: a car whose trip has no plan at hand
   draws at random, as one that wanders does, so it is the known way in and not a fault of this package. The test is
   right to keep the three kinds apart, and 0 against 124 shows what it should. The guide says it already ("so may one
   that missed its turn"). It does mean that as many come in without a plan as go to a place there. A game that must
   have the street empty puts something in the road, which the guide says as well. Do not add a rule to `draw` for it.
3. **The blocked town: right.** Ten cars fill a street of 72 m, so nobody can come in either way. Trips that arrive
   were the other measure of the ruling, and the better one.
4. **The density field**: R2.
5. **The bench: passes** (at most 0.01 ms more was allowed). Quieter streets explain a tick that is shorter. Please also
   give "off" against `ca52ad97`: the ruling asks for 5 %, and 0.070 ms alone does not say it.

**The measurement.** Share without lights +0.156 (0.03 asked), with lights +0.108 (no worse than -0.01 asked), blocked
town 27 % more trips (10 % asked). The third way, 0.843 and 0.909, is not near. That settles it: what helps is knowing
where the jam is, not spreading cars about. The number given up does not fall, and need not.

## What I looked at and found right

| What | Found by reading |
|---|---|
| Off | The measuring returns at once, nothing is hashed, no lane is written. A delay set while off waits |
| On, then off | `take_back` writes 0 on every lane with a mean or a delay, once; the delays stay for the next time |
| A lane that goes | Its mean and delay are dropped at its turn. Ids carry a generation, so a lane that comes back starts anew |
| A delay of 0 | Kept until the lane's turn, written, then dropped. Both the lane with cars and the free one are covered |
| The order of sums | Cars are sorted by lane and then speed, so the order they came in does not count |
| Allocation | Room is taken by the graph's slots and by the number of cars; the sorts are the unstable ones |
| Who is counted | Not in a junction, not at the kerb; a car's speed at most the limit, as ruled |
| Writing | Does not touch the graph's revision, so signals and curves are not matched anew |
| One writer | Said in `set_congestion`, `measure_congestion` and the guide |
| The helpers moved to `support/again.rs` | The same code as in `trips.rs`, with `Goes::KeepClear` added |

Two small things, neither asked for: a single car that stands on a very long lane costs the full 120 s, which is right
for a blocked lane and harsh where there are two; and the limit "it knows what was" covers what is left of the swing.

## The small matter in POP-31

**All right as it is in `git diff`.** `kerb > 2 * minutes` asks whether the town is busy enough for the test to mean
something. What is tested, one holder for each spot, is looked at in every run. In 2 minutes few cars have come to their
stop, and more than 0 still fails if none ever stops. The optimised run keeps 20 in 10 minutes, and that is the one
that counts. The comment says why. Nothing more to do there.

## Order

R1 to R3; the hashes with it off once more (TOURHASH, TRIPHASH, CITYHASH); the bench off against `ca52ad97`; then the
pre-merge check of `AGENTS.md`. NAV-28 and what lies under it go in first. Status stays `review`; a person sets `done`.
File this as `reviews/pop20-review.md`.

## Not checked

I ran nothing. The table in R1 is a model of one lane, not of traffic, so the measurement decides and not the table. I
did not compare the new test helpers line by line with the old ones beyond their diff, and did not read `AGENT.md`.
