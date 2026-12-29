# POP-23: the experiment, and what a plan costs (2026-12-29)

Decision Maker (delegated by the project owner). Read: your figures; `bench_trips`, `src/trips.rs`,
`src/lane_router.rs` and `LaneGraph::nearest_lane` as they stand in the worktree; the budgets in
`modules/game-ai/population.md`. Nothing was built or run.

**Ruling: A is settled, 0.75 and 0.85 stand. B: option 1. POP-23 is finished with plans as they are, and `euc_nav` is
not touched in it. NAV-27 gets both costs, moves to P4 and comes next, before POP-25, because the virtual trips pay
the same costs up to four times in a tick.**

## A. The experiment

- The rules of step 4 cost 0.015 on the mean, under the 0.05 that I set. No seed as built is under its limit. So 0.75
  without lights and 0.85 with them stand.
- The rules do their work: 1.2 to 2.1 % of the turns are missed with them, 6.3 to 7.6 % without. Put these figures in
  the test's row. They are the only proof that cars get over in traffic, for `it_gets_over_in_time` has an empty
  street.
- My control "set `need` for a turn" was wrong, and yours is the right one. Write it into the row in its place: "a car
  whose turn needs a change stops where the change would have to begin".
- `two_that_need_each_others_lane` is as D3 means it: neither gets over, both go round. Say so in the row. It shows
  that nobody is held up, and not that anybody gets over.

## B. What a plan costs

**Accepted, for these reasons.**

- The mean is what the entry is for: 0.0185 ms, target 0.05, limit 0.15. Both stay.
- One tick in about 75 takes 0.7 ms more here. The worst whole tick was 1.54 ms. That is at the hard limit of the row
  for P4's traffic, 1.5 ms. That row is measured as a mean by `bench_traffic_vehicles`, so it is not broken, but there
  is no room left for a second such cost in the tick.
- The worst case for a game is many sent at once: 20 plans a second, 0.25 ms a tick on the mean (0.73 / 3), with
  single ticks as above. 30 cars are planned in 1.5 s.
- A town of 2,025 loaded junctions is large. Both costs grow with what is loaded, so a smaller one pays less.
- The parts stay at 800 m. 500 m doubles the plans and saves a tenth of each.

My estimate of 0.3 ms for a plan was wrong: it left out `nearest_lane`, and took `route` from a quiet run. The cause
of the slower `route` is open. That a second one straight after takes 0.23 ms fits cold caches, and proves nothing.

**The wait.** Accepted: at most 3 ticks from when a car may plan. The 23 s are a car that stands too near its line,
which is step 5 as written. The bench prints the time without a plan; name it so in the spec, and give both figures.

**Write down**, in the spec's limits and the guide: "In a town of 2,025 loaded junctions one plan takes 0.7 ms, 1.1 at
worst, in one tick; at most one is made every third tick (NAV-27)."

**Not options 2 and 3.** The package is finished but for the example and the documents. A new search in `euc_nav`
needs its own tests that every route stays the same, and would hold it up for a cost that a player does not see.

## NAV-27 is worth more than I said

`LaneRouter::route` calls `nearest_lane` twice and `route` once, over any length, and `VirtualSimConfig` lets it do so
up to four times a tick. By your figures that is about 3.5 ms in a tick for four trips of 800 m, and up to 10 ms for
trips of 2 km (estimates: 4 x (2 x 0.26 + 0.35) and 4 x (0.52 + 1.98)). The virtual simulation's hard limit is 0.8 ms.
So the larger fault is there already, and not in POP-23. It is not measured: `routes_per_tick` is a ceiling, and I do
not know how often it is reached.

Replace the outline of NAV-27 with this:

### NAV-27 Lane routes and nearest lanes in a large town

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-06 | todo |

**Scope.** Outline, filed by `reviews/pop23-ruling.md` and `reviews/pop23-bench-ruling.md`; expand before starting. In
a town of 2,025 junctions and 14,784 lanes, measured in POP-23's bench: `nearest_lane` looks at every lane, 0.26 ms,
0.35 at worst; `route` allocates and clears four lists of the graph's size, 0.35 ms for up to 800 m, 0.81 at worst. A
car's plan makes one call of each, a virtual trip two and one, and up to four trips are routed in a tick.

- *Nearest lane.* Pass over whole chunks by their bounds, as single lanes are passed over now. The same answer as
  today for every place, also for ties and with a heading.
- *Routes.* A planner that the caller keeps, its lists stamped by search. Nothing allocated once warm, and the same
  routes as `LaneGraph::route`, step for step, also after chunks came and went.
- *Users.* Trips in `euc_population`'s traffic, and `LaneRouter`.

To settle: whether a search can stop after so many steps and go on in the next tick; what `routes_per_tick` should be
once the cost is known. First measure the virtual simulation's tick with four routes in it, of 800 m and of 2 km, in
the same town: that is the figure to better. A bench for each of the two calls, with targets.

## Order

POP-23, then NAV-27, then POP-25. Send me the outline to expand when POP-23 is in review, with that first measurement
if you have it.

## Not checked

- Whether the test machine is faster or slower than the one that the budgets are for. All figures are your
  container's.
- How much of a town a game keeps loaded.
- The virtual simulation's cost, as said above.
