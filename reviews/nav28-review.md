# NAV-28, a lane route that comes back to its own lane: review (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: `4c0e04b4` in `/home/claude/wpart45`, the code, the
tests and the texts, against `reviews/pop20-nav28-ruling.md`. Nothing was built or run. The figures are the
coordinator's.

**Verdict: accepted. Nothing in the code or the tests must change. One sentence in "Built, and what differs" is put
right (S1), and the gate must pass. No second look. The WP stays `review`; a person marks it done.**

## The fourth kind: accepted

My three kinds left out a new way that takes as long as the old one. I overlooked it: a way through the beginning of
the start's lane may tie with the old one after it has come round. Both are quickest ways, both change lanes once, and
the choice does not depend on the run. What the goal promises should be read as "stays, or is replaced by one that is
not slower". Two of 3,000 are no fault, and nothing is to be done to win the old ones back: a rule of its own for them
would cost more than it gives.

**S1. Say less about why.** `cost_s` is an `f32`, and the search adds up in `f64`. So "the same time to the bit of
`cost_s`" may be a tie, or the new way may be quicker by less than an `f32` shows. And of two ways of one time to a
lane the search keeps the one that it met first; the lower node counts only for which place is looked at next. Write:
"2 are others with the same `cost_s`: they come round to the lane beside the start's and can now change into its own
one chunk earlier. Which of two such ways is given is the same on every run." In the goal: "or gives way to one that
is not slower".

## What differs

- **`a_place_behind_the_car` in blocks of 200 m, one lane: accepted.** It tests what it should, the plan at once and
  no turn missed, and it fails on the old search. In blocks of 100 m my text asked for something that cannot be.
- **POP-33: right to file**, and the outline asks the right things. It is not urgent. The case that was common, a
  place behind the car, is the one that this package made cheap; a place with no way at all is seldom, and six plans
  in vain are the most a trip makes. Add to "To settle": "how often a car asks for a place that no way leads to; a
  limit on the nodes may be enough".
- **0 of 300**: the second cause gets no package. The limit in the text stays, as the test looks at ways that are not
  found, not at ways that are not the quickest. The text says both, which is right.

## What I looked at and found right

| | |
|---|---|
| The node | `slots * 2 + 1`, behind the goal's. The list grows to hold it. Numbers of older searches keep it as new, also when the graph has another number of slots than before |
| Its slot | `lane_of` is the only place that works it out, and `look_round` and `finish` use it. It is not asked for the goal, which is taken out before |
| The way back | It ends at the start's node, the only one without a way. The beginning of the start's lane is now a node like others and may stand in the middle |
| What did not change | The order of ways out and changes, the sums, equals, the parts |
| `plain_search` | Only the start is let through. The other lanes are entered once in each way, as before |
| `can_be_reached` | It looks at a lane again only from an earlier place, so it ends, and it is a search of its own: it shares nothing with the planner |
| `behind_on_its_own_lane` | Checks the ends, gaps, the length along the road, and a follower. All 140 lanes, and each against the slow search |
| Trips | A route that comes back into its own street is a list of streets like any other. `plan_beside` still comes first, for a stop a little behind |
| Hashes | Tour and virtual city as before, trips changed: as ruled |

## Before the merge

- S1 and the line in POP-33.
- `bench_trips` was to stay within 5 %. You gave no figure: put it beside `bench_lane_route`'s in the text. If it is
  over, send it to me.
- `cargo run -p xtask -- ci --affected --test-jobs 4` after `git fetch origin main`. If a test that is there needs
  another limit because trips changed, send it to me.
- This file as `reviews/nav28-review.md`.

POP-20's measurement may start on this commit; its hashes and speeds are the ones to compare with. The shares of 0.88
and 0.81 are from before, so run the town without congestion anew.

## Not checked

- The two ties themselves: I go by your description and by the code.
- Whether the suites pass. You did not say that they had finished.
