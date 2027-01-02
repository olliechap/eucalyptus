# NAV-35 review: out of dear ground by the short way

2027-01-02

From the Decision Maker, delegated by the project owner. Read: `/tmp/char/nav35.diff`, and `flow.rs` and `path.rs` on
`dearcut` at 6ad47e8a. Nothing of the engine was built or run. All figures are yours, but for the best ways in the
table under "The ruling", which I worked out by hand.

**Verdict: approved as it is built, once S1 and S2 are done and the bench and the dependents pass. Option B: what is
left becomes NAV-38, for both kinds of agent, and is the next navigation package. One condition is in S1: if the
followers as a whole walk dearer than before, NAV-35 waits for NAV-38 and both merge together.** No second review,
unless that happens.

## The ruling: B, with a condition

**Why not now, in this package.** At first I wanted the followers' half here. It does not come apart cleanly:

- `hop` now prices "out by the nearest point, then along the edge". The agent does not walk that. It walks straight to
  the next corner, inside the mud. That gap between price and walk is the whole of your regression.
- The way is priced a second time, by `way_cost` in `cut_back`, and there as it is walked, inside the mud. So if only
  the steering changed, the cut would still think that the way round is dearer than it is, and could lead through the
  mud.
- `way_cost` is shared with `merge_start`, `cut_across` and the line at sight since this change. Once it counts the
  step out, agents with their own paths must walk it too, or they have the same gap.

So it is one change to the price and to both ways of steering, and then all figures of NAV-33 have to be taken again.
That is a package. Your change stands without it: it takes 50 agents of 6,400 that never arrived down to none.

**How bad is what is left?** For the eye, little: the agent goes round the mud, 10 cm inside its edge, where before it
went 6 m deep. For a game in which dear ground hurts it is bad: 15 m in it where 0.1 m would do. It has to be mended,
but it is no reason to keep agents swinging for ever until then.

| Start | Best way, about | Own path | Follower now | Follower before |
|---|---|---|---|---|
| (10.10, 5) | 43 | 102.7 | 105.6 | 77.2 |
| (10.50, 5) | 45 | 62.2 | 68.3 | 73.5 |
| (12, 19.90) | 26 | 65.3 | 65.3 | 71.5 |
| (20, 19.50) | 20 | 29.8 | 22.1 | 29.8 |

The first row costs 2.4 times the best way, and the third 2.5 times.

**Your means cannot see this.** 1.003 to 1.006 is the walk against the plan of `find_path`, and that plan is
string-pulled inside the mud in the same way. The own path's 102.7 is such a plan. So the figure says that followers
now do what own paths do, not that they do well.

## What must change

**S1. Compare followers with followers.** The same 40 maps and seeds, each follower's walked cost now against the old
code, for those who arrive in both: the sum of each, how many are over 1.15 times dearer than before, how many cheaper
by as much, and the worst. The cost by the mesh's own areas at the agent's place, without the 0.1 m that `ground`
allows, since that is the very strip in question. **If the new sum is not above the old one, merge. If it is, NAV-35
waits for NAV-38.** Either way the figures go into **Built**.

**S2. The name and the comment of the test.** `followers_leave_the_mud_they_graze` does not show that they leave it:
all it asks is that they arrive and do not go over 0.8 m deeper than they began. Call it
`followers_keep_to_the_edge_of_the_mud_they_graze` and take "and leave it" out of its comment. NAV-38 has the test
that they leave.

## What should change

- **N1.** `cut_back` has a case that `cut_across` did not have: the way comes back to the first polygon itself. Own
  paths now get it too. I expect it never to arise there, since NAV-33 puts no loop in front any more. Run the random
  floors of NAV-33 on one seed again and say that nothing moved, or what did.
- **N2.** `cost_from` is public and uses the same first step, so its answer for a point in dear ground is lower than
  before. Say so in its doc comment: out by the nearest point of the edge.
- **N3.** `zz.rs` is taken out in the last commit but was committed before it. Squash, so that it is not in the
  history that merges.

## What I checked in the code, by reading

- **Ground of one cost.** Nothing changes for followers: both parts ask for a next polygon that is cheaper. The old
  price stays in the minimum, so a way is never counted dearer than before.
- **Links.** Safe. `aim` stops its look ahead at the first link. The cut ends at the polygon where the link starts,
  and the link's own step is never taken out. Its direction is read afterwards, from the same step.
- **Steps and polygons stay in line** in the new case, where both are cut from the front: as many of one as of the
  other.
- **The second cause** is right, and my outline did not have it. The field counts by the middles of the edges and the
  agent walks by the corners, so the field can send an agent out to the road and back in. Asking for the cut only when
  the first step leaves dearer ground keeps it off nearly every follower.
- **Time.** The two ways are priced only by a follower that stands in dear ground, on its own turn, and over the few
  polygons of its look ahead.

## Does NAV-36 change?

**The text of NAV-36 does not.** Its rule is about goals, and its followers run on a bare floor. **NAV-37 gets one
more dependency, NAV-38,** in the table of its outline: "NAV-35, NAV-36, NAV-38". The point at which an agent steps
out of the mud is a sharp corner, so slowing down for corners has to come after it and take it into account. The note
on NAV-33's cost code in `nav36-review.md` (keep `k`, take only the end and the price from `m`) belongs into NAV-38,
which changes that function. It is in the text below.

---

## The package texts

### NAV-35 Out of dear ground by the short way

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-33 | todo |

**Why.** A follower of a flow field that stands just inside a large mud polygon was led on through it, or went to and
fro at its edge for ever: 50 of 6,400 followers on random floors, with avoidance off. There are two causes.
`FlowField::hop` counted from the agent to the middle of each edge between polygons, and the middle of a long edge can
be far off, at the mud's price. And the field counts by the middles while the agent walks by the corners, so the field
could lead out to the road and straight back through the same mud.

**What.**

1. **Show both faults in tests first,** on the old code.
2. **Count to where the agent would cross** (`hop`). For the polygon that the agent stands on, and into cheaper ground
   only: the smaller of the old price, and the way to the nearest point of the edge at this ground's price and from
   there to its middle at the cheaper one. The field itself does not change, and the edge's ends are read from the
   mesh.
3. **Cut a way that comes back** (`aim`). When the first step leaves dearer ground, the cut of NAV-33 is asked for
   over the look ahead, up to its end or the next link's start. It is one function for both, `cut_back` in `path.rs`.
   It also takes out a loop that comes back to the first polygon itself.

On ground of one cost nothing changes.

**Tests.** In `euc_nav_build/tests/narrow.rs`.

| Test | What must hold | By hand, must fail |
|---|---|---|
| `a_short_cut_keeps_off_dear_ground` (there) | With 40 followers on the 32 m tile too | Step 2 left out |
| `followers_keep_to_the_edge_of_the_mud_they_graze` | Followers set 0.02, 0.1 and 0.5 m inside each side of a large mud polygon arrive, and are never over 0.8 m deeper than they began | Step 2 left out |
| `no_follower_goes_to_and_fro` | Four small floors on which followers swung for ever, two for each cause: all arrive | Step 2 left out; step 3 left out |
| The flow field's own tests, `the_crowd_steps_the_same_at_any_worker_count` | As they are | - |

`bench_crowd_1000` on a shared field: at most 5 % more. A golden with followers in it that moves is a stop: say which.

**Limits.**
- A follower in dear ground takes the right way, but goes straight to its next corner. It can walk along just inside
  the edge for a long way, as agents with a path of their own do (NAV-38).

**Not in it.** How the search and the field cross polygons on their way, which is by the middles of the edges.
Splitting large polygons in the bake. Avoidance that knows costs.

**Built, and what differs.** As written, with these points. Places in angle brackets are for figures that I do not
have.

- **Two causes, not one.** The outline knew the first only. With both steps 0 of 6,400 followers are stuck, 50 before.
  Step 2 alone leaves 32, step 3 alone 11. That is 40 random maps with 40 followers each, four pairs of seed and
  speed, `CrowdLod::None`. Four fresh pairs: 0. With avoidance on: 0.
- **The outline's "leave by the near edge" is not met.** The way is right, but the agent does not step out first. On a
  32 m tile with mud from x 10 to 22 and up to z 20, cost 5, goal (29, 6), the walked cost by the mesh's own areas:

| Start | Own path | Follower now | Follower before |
|---|---|---|---|
| (10.02, 5), road by the mesh | 43.0 | 49.1 | 49.1 |
| (10.10, 5) | 102.7 | 105.6 | 77.2 |
| (10.50, 5) | 62.2 | 68.3 | 73.5 |
| (12, 19.90) | 65.3 | 65.3 | 71.5 |
| (20, 19.50) | 29.8 | 22.1 | 29.8 |

  The second row is a step back: 15 to 16 m along the inside of the edge, where the old way went 6 m deep through the
  middle. The best way there costs about 43. NAV-38 mends it for both kinds of agent.
- **Followers now against followers before,** on the same floors: sum <new> and <old>, <n> dearer by over 1.15, <n>
  cheaper by as much, worst <x>.
- **Walked against planned cost** is 1.003 to 1.006 in the mean. The plan has the same fault at the mud's edge, so
  this does not show it.
- **Own paths share `cut_back`** and with it the case of a loop. NAV-33's floors, seed <n>: <nothing moved>.
- **By hand**, all three tests fail on the old code and with step 2 left out, and `no_follower_goes_to_and_fro` with
  step 3 left out.
- **Bench**, before and after in turn: <ms> and <ms>.

### NAV-38 An agent in dear ground steps out first

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-35 | todo |

**Why.** An agent just inside the edge of dear ground goes straight to the next corner of its way. When that corner
lies on the same edge, it walks along inside the mud to it: 15 m from 0.1 m inside, which costs 103 where stepping out
first costs 43. Agents with a path of their own and followers of a field both do it. The prices disagree too:
`FlowField::hop` counts a step out that nobody walks, and `way_cost` counts the walk inside.

**What.**

1. **Show it in a test first,** for both kinds of agent.
2. **One function for the first stretch** (`path.rs`). When the agent's polygon is dearer than the next one, and the
   step between them is no link: the nearest point of their shared edge, if going there and then on to the next corner
   costs less than going straight to that corner. An agent within 0.02 m of the edge counts as on it, as in NAV-33,
   and has nothing to step out of.
3. **Both steer by it:** `steer` and `aim`. The aim is a little past the edge, so that the agent crosses it and does
   not stop beside it. Say how far, and what happens where the cheap ground is narrower than that. For followers it
   comes after the cut of NAV-35.
4. **Both are priced by it:** `way_cost` counts the same first stretch, so that `merge_start`, `cut_back` and the line
   at sight compare what is walked.
5. **In the same function,** `cost_along` goes on from its own polygon after it has found a later one that is cheaper:
   take the end and the price of the later one, and do not skip those between. Mind that it still gets on when a
   polygon ends where the way stands.

On ground of one cost nothing changes.

**Tests.** In `euc_nav_build/tests/narrow.rs`. Each for an agent with its own path and for a follower.

| Test | What must hold | By hand, must fail |
|---|---|---|
| `an_agent_steps_out_of_the_mud_first` | The mud of NAV-35 and the goal (29, 6), by the mesh's own areas, without an allowance at the edge. From (10.10, 5) the walk costs at most 50, from (10.50, 5) 52, from (12, 19.90) 31, from (20, 19.50) 24. Nobody walks over 0.5 m more in the mud than it stood deep in it. At 1.5 and 3.5 m/s, 30 and 60 ticks a second | The step out left out |
| `who_steps_out_stays_out` | The same walks: the agent comes into the mud again at most once after it has left it, and then no deeper than 0.1 m | The aim on the edge, and not past it |
| `mud_is_crossed_where_that_pays` | Narrow mud, the agent just inside its far side from the goal: it goes through, and does not step out first | A step out without a price |
| `no_follower_goes_to_and_fro`, `a_walk_costs_what_its_plan_does`, `grazing_the_mud_of_the_goal_does_not_lead_through_it`, `a_way_round_mud_keeps_its_link` (there) | As they are | - |

**Measurement.** On the random floors of NAV-33 and NAV-35, by the mesh's own areas: the walked cost of each agent
after against before, as sums, with how many are over 1.15 times dearer or cheaper. The sum must fall for both kinds.
Nobody is stuck, on three seeds of which one is used to tune. `bench_crowd_1000` with own paths and on a field: at
most 5 % more.

**Not in it.** The search's and the field's own way by the middles of the edges. The best angle at which to leave:
straight out is within a few hundredths of it at a cost of 5. Avoidance that knows costs. Slowing down for the turn
(NAV-37).

---

## What next

1. S1 and S2, N1 to N3, the bench and the dependents.
2. If S1's sum is not above the old one: squash, NAV-35 and NAV-36 to `review`, NAV-38 filed as `todo` before NAV-37,
   and the PR. If it is above: start NAV-38 on the same branch, and tell me the figures.
3. NAV-38 comes to me for review, since it touches what NAV-33 decided.

## Not checked

- How often a follower is worse off than before. S1 asks for it.
- The limits in `an_agent_steps_out_of_the_mud_first`: they are the best ways by hand (43, 45, 26, 20) and about 15 %
  to spare. If an agent misses one by little because it turns at a finite rate, say by how much and do not tune for
  it.
- The bench, the dependents and the goldens.
