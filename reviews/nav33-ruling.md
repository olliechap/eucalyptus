# NAV-33, NAV-35 and NAV-36: text for the build spec

2027-01-02, second version

From the Decision Maker, delegated by the project owner. Read: the outline, the change in `/home/claude/pop31` (not
committed), `path.rs`, `crowd.rs`, `flow.rs` and `tests/narrow.rs`. Nothing of the engine was built or run. The three
texts below go into `docs/game-engine/build/game-ai/navigation.md`. The first takes the place of the outline, the
others come after NAV-34. Their numbers are not used in `docs` or `reviews` on `origin/main`.

**What is different from the first version.** NAV-33 has the merge at the start of the corridor (step 4) in place of a
change in `steer`, and says how the cost is counted along shared edges. NAV-35 no longer has paths of their own in it.
NAV-36 is new.

**What I settle.** A short cut is judged by its cost, not by a ban on dear ground. The followers of a flow field do
not have this fault: `sees` lets them go straight only over the cheapest ground. What else is wrong with them is
NAV-35.

---

### NAV-33 Short cuts keep off dear ground

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-30 | todo |

**Why.** `PathCorridor::optimise_visibility` takes a straight line when nothing blocks it, and does not look at what
the ground on it costs. So an agent of a `Crowd` with a path of its own walks through mud that its search went round.
On random floors with mud at five times the cost, a quarter of the walks cost over 1.15 times their plan, and a few
agents stood at a corner of the mud for ever.

**What.** All in `euc_nav/src/path.rs`.

1. **One measure.** What a way costs is its metres, height included, times the cost of the ground there, over the
   polygons that it crosses in order. Along an edge that several of them share, it is on the cheapest, however many
   polygons of the corridor lie between. A part of the way that ends on a polygon or its edge may run up to 0.02 m
   beside it; one that leaves it may not.
2. **No dearer.** One function says it for all three rules below: the new way costs at most 1.001 times the old one,
   and at most 0.05 more. The second limit is for long ways: a thousandth of a kilometre is a metre.
3. **The line at sight** (`optimise_visibility`). It is taken when all its ground is as cheap as the cheapest that it
   replaces; that needs no measuring. Otherwise it is taken when it is no dearer than the string-pulled way that it
   replaces, up to the same point.
4. **The start of the corridor** (`merge_start`). An agent that touches a later polygon of its way drops what lies
   between. When something dropped is cheaper than what it enters, both ways are priced, up to the goal or the next
   link's start, and the jump is made only when it is no dearer. Otherwise the polygons that it went through are put
   in front of the old way.
5. **The cut past a corner** (`cut_across`, NAV-30) is made when it is no dearer, up to the same end. This takes the
   place of "shorter, and over no dearer ground". A tie is cut, since it leaves the shorter corridor.

On ground of one cost, 3 and 4 never measure and do what they did before. 5 differs there by ties only.

**Tests.** In `euc_nav_build/tests/narrow.rs`.

| Test | What must hold | By hand, must fail |
|---|---|---|
| `a_short_cut_keeps_off_dear_ground` | Mud between the start and the goal, tiles of 16 and 32 m: one agent, and 40 followers of a field, all get there and are never 0.8 m deep in it. Followers on the 32 m tile are left out (NAV-35) | The old line at sight |
| `a_walk_costs_what_its_plan_does` | 12 floors with 8 patches of mud, lone agents at 1.5 and 3.5 m/s: everyone arrives, at most 1 walk in 30 costs over 1.15 times its plan, none over 2, the mean is at most 1, and a corridor never holds over 6 polygons more than its plan | The old `path.rs` |
| `a_short_cut_over_dear_ground_is_taken_where_it_pays` | A way round mud, then the line over it: taken where the mud costs 1.2, not where it costs 5 | A ban on any dear ground |
| `grazing_the_mud_of_the_goal_does_not_lead_through_it` | Two walks along the edge of the mud that their goal lies in: at most 1.1 times the plan | Step 4; the look at later polygons in step 1 |
| `a_way_round_mud_keeps_its_link` | The way goes round a mud to a link that starts in it. The agent grazes the mud, and the corridor still has the link, in its direction, until the agent takes it. It gets to the goal | A jump past the polygon where the link starts |
| `many_ways_only_get_shorter`, `a_corner_is_left_behind`, `a_cut_keeps_off_dear_ground` (there) | As they are | - |

**Measurement.** Walked cost against planned cost on the random floors, old and new: median, 90 %, 99 %, worst, and
how many never arrive. At 1.5 and 3.5 m/s, with 30 and 60 ticks a second, over several seeds of which only one was
used to tune. `bench_crowd_1000` with paths of their own, before and after in turn: at most 5 % more.

**The rest.** The module spec's Implementation status and `progress.md`. In `docs/guide/navigation-3d.md`, one
sentence: agents go round ground that costs more, except where the way over it costs less.

**Limits.**
- An agent passes a corner a little too wide and pays for some mud there: about 1 walk in 240 costs over 1.15 times
  its plan.
- At 7 m/s an agent runs past its goal and comes back, mud or not (NAV-36).
- A crowd that keeps clear of each other pushes its members into mud. Avoidance knows walls, not costs.

**Not in it.** Flow fields. The search's own way, which goes by the middles of the edges between polygons. Costs in
avoidance. New settings.

### NAV-35 Out of dear ground by the short way

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-33 | todo |

**Why.** An agent just inside the edge of a large mud polygon should step out again. A follower of a flow field is led
on through the mud: `FlowField::hop` counts from the agent to the middle of each edge between polygons, and the middle
of a long edge can be far off, at the mud's price. On a 32 m tile with mud from x 10 to 22 and up to z 20, 4 of 40
followers who graze the edge by 2 cm go 1.7 m deep. With avoidance off, 1 of 1,600 goes to and fro at a mud's edge for
ever; the cause is likely the same, and not proven.

**What.**

1. **Show both faults of the followers in tests first,** on the old code. Trace the one that goes to and fro before
   mending anything. If its cause is another one, say so.
2. **Count to where the agent would cross.** In `hop`, for the polygon that the agent stands on: to the nearest point
   of each edge at this ground's price, from there to the edge's middle at the cheaper price of the two sides, and
   then the field's own cost. The field itself does not change. The crossing keeps its two ends for this, or reads
   them from the mesh: take the one that costs less memory and time, and say which.
3. **No going back and forth.** What is left of the way, in cost, never grows from tick to tick by more than the step
   that the agent made.

**Tests.**

| Test | What must hold |
|---|---|
| `a_short_cut_keeps_off_dear_ground` (there) | With 40 followers on the 32 m tile too |
| `followers_leave_the_mud_they_graze` | Followers set 0.02, 0.1 and 0.5 m inside each side of a large mud polygon leave it by the near edge, unless the way through costs less |
| `no_follower_goes_to_and_fro` | The case that stood for ever, by its seed, and 1,600 more with `CrowdLod::None`: all arrive |
| The flow field's own tests, `the_crowd_steps_the_same_at_any_worker_count` | As they are |

`bench_crowd_1000` on a shared field: at most 5 % more. A golden with followers in it that moves is a stop: say which.

**Not in it.** Agents with a path of their own: NAV-33 prices their way out. How the search and the field cross
polygons on their way, which is by the middles of the edges. Splitting large polygons in the bake. Avoidance that
knows costs.

### NAV-36 A fast agent brakes in time for its goal

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-30 | todo |

**Why.** `toward` in `crowd.rs` slows an agent down over the last two radii before its goal, 0.8 m by default,
whatever its speed. With 10 m/s² an agent at 7 m/s needs 2.45 m to stop. So it runs past its goal and comes back. On
bare floors, 875 of 1,471 walks at 7 m/s were over 1.15 times as long as their plan. A model of the rule on a line of
20 m gives 1.7 m past the goal and 1.24 times the way, and at 1.5 and 3.5 m/s nothing past it.

**What.**

1. **Show it in a test first.** If most of the longer way comes from something else, such as wide turns, say so and
   stop.
2. **The speed before a goal** is also at most what the agent can still brake from: the root of 2 x 0.8 x its
   acceleration x the distance that is left. The smaller of this and today's rule counts, so a slow agent walks as
   before. It holds for a path's goal, a `Direct` target and a follower's goal, which all go through `toward`.
3. **A goal that moves** is run after at full speed as long as it is farther away than that.

**Tests.** At 1.5, 3.5, 7 and 10 m/s, with 30 and 60 ticks a second: nobody gets over 0.1 m past the goal's arrive
radius, and a walk over a bare floor is at most 1.03 times its plan. At 1.5 and 3.5 m/s the walk is the same as
before, tick for tick, at the default acceleration. `a_goal_off_the_mesh_is_waited_for_where_it_left` and the flow
field's tests as they are. The random floors of NAV-33 at 7 m/s, before and after, are written down.

**Not in it.** Braking before corners. An agent may still take them wide. Measure after this package whether that is
worth one.
