# NAV-38 review: an agent in dear ground steps out first

2027-01-02

From the Decision Maker, delegated by the project owner. Read: `/tmp/char/nav38.diff`, and `path.rs`, `flow.rs` and
`crowd.rs` on `dearcut` at 4c2c4402. Nothing of the engine was built or run. All figures are yours.

**Verdict: approved, to merge together with NAV-35, once S1 to S3 are done and the dependents pass. Your addition to
the search stays. The followers' limits are accepted. No second review, unless S1 finds somebody stuck or S2 finds a
new kind of fault.** The condition of NAV-35 is met: its followers' sum falls by 6.2 %.

## Your questions

**The search's first step (3): yes, it stays.** I wrote "not in it" about the middles of the edges on the way. The
start is another matter: there the agent stands at a known point, and by this package it walks out by the nearest one.
A search that prices something else picks the wrong way, as your 28.2 shows. It is the same rule as in `hop`, and now
`find_path`, `PathCostQuery` and the field agree about a start in dear ground. By reading it is sound:

- The estimate to the goal stays below the true cost. The step by the edge is never shorter than the straight line,
  and is never priced below the cheapest ground.
- It applies to the first polygon only. The old price stays in the minimum, so no cost rises.
- `NavHierarchy` uses this search from each of its nodes, so an edge of its graph that starts in dear ground is now a
  little cheaper too. Its tests pass, as you say. Name it in **Built**: a route of many clusters gets this discount at
  each node, the plain search only once.

I have taken it into the text.

**The followers' limits: accepted.** They cut the corners of the mud because the field leads over them, not because
they fail to step out. It is also older than these packages: a follower from (10.02, 5), on the road, cost 49.1
against 43.0 for an own path before NAV-35 as well, and 6 more is what two corners with 0.75 m of mud each cost. At
0.29 m deep and at most 1 m long it is no reason for another package now. It goes into the limits of the text. Your
form of the test, by corners, is a good one.

**No exemption within 0.02 m: right.** My rule would have left an agent in the mud for good, 2 cm inside. The price
does the work.

**The merged tests** are fine. So is the control for "past the edge" that fails in another test than the one I named.

## What must change

**S1. Floors with walls, and with avoidance on.** As far as I can see, every floor that you measured is bare. The step
out is the first thing in these packages that sends an agent somewhere which is not a corner of its way, and it aims
0.1 m past the edge without asking what is there. Where the nearest point is the end of an edge, beside a wall, the
aim can lie behind that wall. By reading the agent slides along it into the next polygon, and only a wall that leaves
the edge at a very sharp angle would hold it. Show that: the random floors with 8 patches of mud and about 12 boxes as
well, for own paths and followers, one seed with avoidance off and one with it on. Nobody stuck who was not stuck on
NAV-33's state, and the sums as in your other figures. No new test is needed if it is clean; the numbers go into
**Built**.

**S2. Trace the two worst walks,** 23.7 to 42.6 (follower, seed 23, map 17, k 3) and 26.7 to 42.8 (own path). The last
two times that we looked at a worst walk, it was a fault in the code and not bad luck. If it is a way that the middles
of the edges pick, write that and leave it.

**S3. The guide.** `docs/guide/navigation-3d.md` shows a game how to walk a pawn by itself: `find_path`, then
`corners(&navmesh, 1)` each tick. Such a pawn does not step out: only `Crowd` does. Say so there in one sentence, and
in the doc comment of `PathCorridor::corners`. The price of its way now counts the step out, so for it the plan is a
little too cheap.

## What should change

- **N1. A goal just past the edge.** `steer` runs to the step out at full speed (`toward(a, out, false)`), also when
  the next point is the goal and lies close behind the edge. A fast agent then starts to brake too late, which NAV-36
  had mended. When `next` is the goal, take the smaller of the full speed and the speed for the goal's own distance.
  Followers the same.
- **N2. Followers near their goal.** `at_goal` is false while a follower steps out. So one that stands in mud within
  its arrive radius of a goal on the road does not arrive until it is out. An own path arrives there, since `steer`
  asks `there` first. Make them alike: no step out within the arrive radius.
- **N3. Time beside cost.** At the edge the agent turns square to its way for a moment. Give the median time to the
  goal before and after on the random floors. If it is over 2 % longer, tell me. Otherwise it is one line in
  **Built**.

## What I checked in the code, by reading

- **`step_out`.** The side is right: `portal` gives the left and the right end as seen from inside, so `out` points
  out of the dear ground. At the edge itself both prices are equal and nothing is asked. Where the corner lies beyond
  the edge only the part inside is charged as dear.
- **Swinging.** The step is taken only while the agent's own polygon is the dear one, and only towards the next
  polygon of its way. Once it has crossed, its polygon is the cheap one and the rule is silent.
- **Price and walk agree** now in all four places: the merge, the cut, the line at sight and the steering.
- **Mud of several polygons.** The rule needs a next polygon that is cheaper. An agent whose way goes on into another
  polygon of mud does not step out, but the search and the field now price the near edge, so they send it that way
  first.
- **Links.** A first step that is a link is left alone. An agent beside a link's start that stands in mud steps out
  first and takes the link then.
- **`cost_along`.** It always gets on: either the way moves forward or the next polygon is asked. The look from the
  furthest polygon touched is right, and the weak place that I noted is gone.
- **Ground of one cost.** Nothing changes, in the search either.

## Cost

One thread on a shared field is +2.2 % for this package and +3.8 % for NAV-35 and NAV-38 together, and own paths +1.6
% and +2.5 %. All are under 5 %. Together they are close enough to it that the next package on this path should be
measured against the state before NAV-33 as well.

---

## The package text

### NAV-38 An agent in dear ground steps out first

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-35 | todo |

**Why.** An agent just inside the edge of dear ground went straight to the next corner of its way. When that corner
lies on the same edge, it walked along inside the mud to it: 15 m from 0.1 m inside, which cost 103 where stepping out
first costs 43. Agents with a path of their own and followers of a field both did it. The prices disagreed too:
`FlowField::hop` counted a step out that nobody walked, and `way_cost` counted the walk inside.

**What.**

1. **Show it in a test first,** for both kinds of agent.
2. **One function for the first stretch** (`step_out` in `path.rs`). When the agent's polygon is dearer than the next
   one, and the step between them is no link: the nearest point of their shared edge, if going there and then on to
   the next corner costs less than going straight to that corner.
3. **Both steer by it:** `steer` and `aim`, for followers after the cut of NAV-35. The aim is 0.1 m past the edge, so
   that the agent crosses it and does not stop beside it. Where the cheap ground is narrower than that, the agent aims
   again once it is on it. Nobody steps out within the arrive radius of its goal, and who steps out just before its
   goal already brakes for it.
4. **All are priced by it:** `way_cost` counts the same first stretch and pulls the string again from there, so that
   `merge_start`, `cut_back` and the line at sight compare what is walked.
5. **The search's first step** (`Search::expand`) is priced as in `hop`: out of dear ground by the nearest point of
   the edge and then along it, or to its middle, whichever is cheaper. The cost that `find_path` and `PathCostQuery`
   give from a start in dear ground falls by this.
6. **In `cost_along`** the way stays on its own polygon while it lasts, and a later one that is cheaper gives the end
   and the price only. It looks 8 polygons past the furthest that it has touched.

On ground of one cost nothing changes.

**Tests.** In `euc_nav_build/tests/narrow.rs`. Each for an agent with its own path and for a follower.

| Test | What must hold | By hand, must fail |
|---|---|---|
| `an_agent_steps_out_of_the_mud_first` | The mud of NAV-35 and the goal (29, 6), by the mesh's own areas, without an allowance at the edge. From (10.10, 5) the walk costs at most 50, from (10.50, 5) 52, from (12, 19.90) 31, from (20, 19.50) 24. An own path walks at most 0.5 m more in the mud than it stood deep in it, a follower 0.4 m and 0.8 m for each corner that it passes. Either comes into the mud again at most once a corner, an own path no deeper than 0.1 m, a follower 0.35 m. At 1.5 and 3.5 m/s, 30 and 60 ticks a second | The step out left out; the search's first step left out |
| `mud_is_crossed_where_that_pays` | Narrow mud, the agent just inside its far side from the goal: it goes through. Ground that costs 1.2: it leaves on its straight way | A step out without a price |
| `no_follower_goes_to_and_fro` (there) | As it is | The aim on the edge, and not past it |
| `a_walk_costs_what_its_plan_does`, `grazing_the_mud_of_the_goal_does_not_lead_through_it`, `a_way_round_mud_keeps_its_link` (there) | As they are | - |

**Measurement.** On the random floors of NAV-33 and NAV-35, by the mesh's own areas: the walked cost of each agent
after against before, as sums, with how many are over 1.15 times dearer or cheaper. The sum must fall for both kinds
and nobody is stuck. The same with walls on the floors, with avoidance off and on. `bench_crowd_1000` with own paths
and on a field: at most 5 % more.

**Limits.**
- A follower cuts each corner of the mud that it passes, by up to 0.3 m and for up to 1 m. The field counts by the
  middles of the edges and leads over the corner. It did so before.
- A game that walks a pawn by `PathCorridor::corners` itself gets no step out. Only `Crowd` does it.

**Not in it.** The search's and the field's way by the middles of the edges, after the first step. The best angle at
which to leave: straight out is within a few hundredths of it at a cost of 5. Avoidance that knows costs. Slowing down
for the turn (NAV-37).

**Built, and what differs.** As written, with these points. Places in angle brackets are for figures that I do not
have.

- **No exemption at the edge.** The outline had 0.02 m within which an agent counts as out. It would have stayed in
  the mud there. The gain goes to nothing at the edge by itself.
- **The search's first step** was not in the outline. Without it an own path from (20, 19.50) costs 28.2, where the
  best way is about 20. `NavHierarchy` searches from each of its nodes, so its costs fall by this at each node in dear
  ground.
- **Followers cut the mud's corners** and so have their own limits in the test: 0.85 to 1.02 m in the mud for each
  corner, 0.05 to 0.29 m deep. Own paths are at most 0.12 m over the way out, and come in again at most 0.04 m deep.

| Start | Best way, about | Own path | Follower |
|---|---|---|---|
| (10.10, 5) | 43 | 43.3 to 43.8 | 47.7 to 49.4 |
| (10.50, 5) | 45 | 45.0 to 46.1 | 49.9 to 51.8 |
| (12, 19.90) | 26 | 26.3 to 26.6 | 29.2 to 30.1 |
| (20, 19.50) | 20 | 20.3 to 21.0 | 23.1 to 23.8 |

  Random floors of 48 m with 8 patches of mud, by the mesh's own areas. "Before" is NAV-33. Who was stuck before is
  not in the sums. No seed was used to tune.

| | Walks | Sum before | With NAV-35 | With NAV-38 | Over 1.15 times cheaper, dearer | Worst | Stuck before, now |
|---|---|---|---|---|---|---|---|
| Followers | 6,400 | 226,064 | 226,969 | 211,989 | 614, 13 | 1.80 | 50, 0 |
| Own paths, 3.5 m/s, seeds 5, 11 and 23 | 4,800 | 170,259 | - | 163,801 | 305, 6 | 1.60 | 0, 0 |

- **The two worst walks:** <cause of each>.
- **With walls:** avoidance off <sums, stuck>, on <sums, stuck>.
- **Time to the goal,** median, before and after: <s> and <s>.
- **By hand** each control in the table fails its test. The narrow mud alone did not show a step out without a price,
  so the ground at 1.2 was added.
- **`bench_crowd_1000`,** medians of 10 in turn, before and after this package: on a shared field 3.017 and 3.083 ms
  on one thread, 1.299 and 1.329 ms on all; own paths 3.842 and 3.902 ms. Against the state before NAV-35, one thread
  is 3.8 % up and own paths 2.5 %.

---

## The Built text of NAV-35

Put into it: followers now against followers before, 226,969 and 226,064; 100 dearer by over 1.15, 81 cheaper, worst
2.83; 50 stuck before and 0 now. So it did not merge alone, and NAV-38 takes the sum to 211,989. NAV-33's floors, seed
11, 1,600 own paths: no walk changed. Its **Limits** line about walking along inside the edge goes, since both merge
together. So does the table of starts there: this one takes its place.

## What next

1. S1 to S3, N1 to N3. The random floors again after N1 and N2 on one seed, to see that nothing moved by much.
2. The dependents, then `cargo run -p xtask -- ci --affected --test-jobs 4` after `git fetch origin main`.
3. Squash (without `zz.rs`), NAV-35, NAV-36 and NAV-38 to `review`, NAV-37 filed as `todo` with NAV-38 among its
   dependencies, then the PR.

## Not checked

- Walls and avoidance with the step out (S1).
- The cause of the two worst walks (S2).
- How much the costs of `NavHierarchy` moved. I know only that its tests pass.
- The dependents and the goldens, which were still running.
