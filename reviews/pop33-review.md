# POP-33, a car's plan in parts: review

2026-12-29. From the Decision Maker, delegated by the project owner. Read: `61495179` on `nav-trees`, with
`reviews/pop33-24-ruling.md`, **Built**, `lane_route.rs` and the callers of `set_trip`; and `a502e54e` for TERR-45.
Nothing of the engine was built or run.

**Verdict: approved, with one change in the code (S1), one bench to run again (S2) and two small ones (S3, S4). No
second review is needed if they are done as written; a line for each, with S2's figures.** The search never outlives
what it was for, and the split leaves short plans as they were. One case is left in which a single car can keep the
whole town from planning.

## The three questions

**Does the search outlive what it was for?** No, found by reading. Every way out is covered:

| What happens to the car | What ends the search |
|---|---|
| Another trip, the same place too, or none | `set_trip` stops it |
| Taken out, or a car with its number comes in | `remove` stops it |
| Lost with its lane inside `step` | `plan_ways` runs in the same step and does not find the car |
| It arrives, gives up, stands at the kerb, or gives its turn up | `asked` is none after `note`, so `go_on` drops it |
| It comes into another street | `streets` has changed |
| It is in the junction, or too near its line, when the search ends | `may_draw_anew`, and nothing is counted |
| A chunk comes or goes | `LanesChanged`, and nothing is counted |

A change of lanes in the same street does not matter, since a plan is made of streets.

**Is a car starved?** By cars that nothing leads to: no. The oldest goes first, and one that has searched in vain asks
again in its next street, behind the others. By a car whose search is **dropped**: yes, it can happen. See S1.

**Does the hash miss something?** Nothing new that matters. The end of the part, `left_m` and the open nodes follow
from the car, the place, the lanes and the tick it began. Only congestion seen in earlier ticks is not in it, and two
towns that differ there had other hashes in those ticks. `asked` and `nearest_m` are not hashed and do decide the
future. That is older than this package, and hashing them would move TRIPHASH, so leave it. A difference shows a
little later, when a car plans.

## Changes

**S1. A search that is dropped puts its car at the back.** This corrects D3 and D4 of my ruling. They let the car keep
its place in the order, so it is the oldest still and begins again before everybody else. If its searches are dropped
each time, nobody in the town plans.

- Where it can happen: chunks that come or go more often than about every 13 ticks (a search of 11 and up to 2 before
  the next begins), as when a player drives fast through a streamed town. Before POP-33 each plan was done in its
  tick, so this is new. My estimate is that it is rare, but the whole town pays for it.
- Change: when a search that is under way is dropped and the car still wants a plan, its `asked` becomes the present
  tick. This holds for a chunk, another street, and too near its line. A new trip asks anew already. Usual plans end
  in the tick in which they begin and are never dropped, so the three hashes stay.
- Test, unit, in `src/traffic.rs`: two cars, few nodes a tick, the first sent to a street that no way leads to, the
  second a little later to a place near by whose plan fits in one tick. A chunk far off comes or goes every 5 ticks.
  The second has its plan within 30 ticks. By hand, must fail: the car keeps its `asked`.
- Put the rule in the comment of `plan_ways`, and under *Differs*.

**S2. `bench_trips`, measured in turn.** 0.0116 ms against 0.0098 is 18 % more, from one run each, and the limit is 5
%. That it is the spread is likely, as the figure is a difference of two towns, but one run each does not show it. Run
both commits in turn, at least 5 times each, and write down the medians and the spread. If the medians are within 5 %,
or closer to each other than the runs of one commit are among themselves, it is accepted. If not, send me the figures.

**S3. The hash is seen to hold the search.** No control by hand covers it. In `a_plan_for_a_street_that_is_behind`,
with a search under way: the hash of the flow is not that of a clone whose search was stopped. By hand, must fail:
leave `ways.hashed()` out.

**S4. What the 98 s are.** The test counts a car as waiting while it has no plan. The 20 never find one to the end, so
theirs is mostly the time through six streets until they give up, and not a wait in the queue. **Built** says that
both come from cars too near their line. Say it for the 100 only, and for the 20 "until they gave up". My limit of 60
s was for those that can get a plan; 27.2 s holds it.

## Notes

- **N1.** 2,000 nodes is right by the counts: the most is 1,039.
- **N2.** 0.49 ms in the median and 0.51 at worst is what was asked for (1 ms at most). "32 ticks of searching in all"
  is within the one minute that is measured, about three of the six searches; say so.
- **N3.** That the search is dropped at once and not at its end is better than my text. So are the unit tests in
  `src/traffic.rs`. A plan that is found allocates its list of streets as before: accepted.
- **N4.** The guide's "up to a few minutes until `GaveUp`" is right, and my "a few seconds" was wrong.
- **N5.** Line 1841 of `navigation.md` is over 120 characters since the change. Wrap it.

## TERR-45, `a502e54e`

Looked at, not reviewed again: S1 to S4 are as asked. You were right to add the row at z 13.5, where the control
fails. N1 is closed: 3.29 ms against 3.32 is inside the limit.

## What next

S1 to S4, then `review` for POP-33. Then POP-24, when the bench machine is free. NAV-33 comes before NAV-32.

## Not checked

- No engine code was built or run. Tests, hashes, counts and times are as reported.
- S1 is found by reading; I have not seen it happen. The 13 ticks are for a town of 15,000 lanes, reckoned from your
  11 ticks a search.
