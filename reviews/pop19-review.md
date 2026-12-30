# POP-19, Lights that answer the traffic: review (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: `38558b5d` on `lights` in `pop31`, `src/signals.rs`,
`tests/lights.rs`, POP-19's text with its table, the module spec and the guide. Nothing was built or run. The figures
are the coordinator's, estimates are marked.

**Verdict: accepted. Longer greens are rightly left out. Before the merge: the two figures of `bench_signals`, which
are not in the build spec (R1), and three places in the texts (R2 to R4). No second look is needed. The default green
stays at 12 s; the line in the guide does, made a little better (R4).**

## Before the merge

**R1. `bench_signals`.** The ruling asks for it off within 5 %, and for the tick after a chunk came to be no longer
than before (limit 3 ms, 2.2 to 3.0 so far). Neither figure is given. `Junction` and `SignalPlan` have grown, so
please run it on `38558b5d` and on the commit before, and write both down. If the tick after a chunk came is over 3
ms, send it to me. The allocation test still runs as before; it needs nothing new, as nothing in the change allocates
in a warm tick.

**R2. `force_phase` with an offset.** Its comment says that the plan then goes on with the phase after it. With an
offset the clock says which phase is next, and that can be the forced one again. Say so in the comment and in the
guide: "in a plan with an offset, the one that is due by the clock". The code is as ruled.

**R3. The guide's "about 5 s in which nobody goes"** is my estimate and is written as a fact. Write "in each change
nobody goes for some seconds". In the example use `SignalPlan { phases, ..SignalPlan::none() }`, as `docs/games.md`
asks of games, so that the next field breaks nobody.

**R4. How to have 24 s everywhere** belongs beside "a busy junction wants a longer green", since a game would
otherwise have to find it out: for each junction of `lanes.junctions()`, once its cell is there, clone
`signals().plan(id)`, set `green_s` of its phases and give it to `set_plan`, which keeps it while the junction is
unloaded. And the price in seconds, below.

## Your question: 24 s for every town?

**No. 12 s stays, and no package.**
- *Who gains.* The towns measured have 150 and 250 cars on 24 streets of 100 m, 60 and 100 cars to the kilometre. The
  bench that stands for a game's streets has 40. The fuller the town, the more 24 s gives: 14 % at 250, 6 to 9 % at
  150. What it gives in a quiet street was not measured, and is likely nothing, since there is no line to work off.
- *Who pays.* The player at a red light. With two phases the longest wait is the other green and what lies round it:
  about 21 s now and 33 s then, with an ordinary junction to empty (estimate). It is 12 s more, with often nobody
  coming, because a green that nobody uses runs its time. That is what a player remembers, and not that 6 % more cars
  passed.
- *What it changes.* Every town of every game, and every hash.
- *The one thing that speaks for it* is the longest stand with 250 cars, 257 s against 52. It is a very full town, where
  the test already allows one seed of three such a stand. A game that fills its streets like that has the guide's line.
- *When to ask again*: with POP-21, when lights know of the player and a green that nobody uses can end early. Then a
  longer green costs nothing. Put into POP-21's outline: "and then look at 24 s as the default green
  (`reviews/pop19-review.md`)". Both actuation settings wait for that too: POP-21 uses them or takes them out.

## The figures of step 1

The rule was used rightly. From 3 cars: against 24 s -1.0, -3.9, -2.6 and +2.6 %. It needed +3 in one run and no worse
than -3 in any, and fails both. From 2 cars: +0.6, -4.4, -2.3 and +5.1 %. That fails by the second run alone; it was
not near enough to go on searching. The control did its work: without the column for 24 s, longer greens would have
been built, for 10 % in the cross that a number in the plan gives nearly as well.

## What I looked at and found right

| What | Found by reading |
|---|---|
| A plan without an offset | The same phase, green and first share as before; `light` only gathers the lines that were there |
| `by_the_clock` | Reckoned from the tick at each start, in whole ticks, so nothing adds up. All junctions of a wave have the same cycle if their plans are alike |
| Late over half a cycle | Taken as early: one long green, and the clock has it again. Right for a junction that a car blocked |
| New, changed or after a forced phase | The phase that is on by the clock, or the next one early if under 3 s are left of it |
| `rem_euclid` with the offset taken off | Right in the first cycle too, when the tick is less than the offset |
| `force_phase` in green, amber and red | Its own green: from now. Another's: through amber and red. Pending: the last call counts |
| ... with a new plan that waits | `!j.changed` keeps the old green from being taken for the new plan's phase of that number |
| ... and an empty junction | Goes through `Clearing` like every other; your control by hand shows it |
| Forgotten | `set_plan` clears it, a junction that comes again is made anew |
| One phase, no lights | Nothing to do, and refused |
| `match_junctions` | Two constants more, nothing read from the graph |
| `an_offset_is_kept_with_traffic` | 6.2 s at most of the 10 I guessed. Every green kept 5.8 s of its 12 |
| `a_green_wave` | 0 against 20 is a clear picture. It is one group on an empty road, and the limits say so |

`nobody_asked` fell away rightly: the three hashes say the same.

## Order

R1 to R4, then it goes on top of the stack as one more package of the PR after 1216, by the terms of
`reviews/build54-ruling.md`: its own commits, its review in the PR's text. Do not hold that PR up for it if the check
has already begun. Status stays `review`; a person sets `done`. File this as `reviews/pop19-review.md`.

## Not checked

I ran nothing. I did not read `/tmp/pk/longer_greens.patch`, so the outcome of step 1 rests on your figures and not on
how the count was built. The waits of the player are worked out from the times of the lights, not measured.
