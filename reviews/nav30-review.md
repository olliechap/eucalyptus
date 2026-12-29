# NAV-30 review: crowds through narrow gaps (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: `51c853e1` on `nav-trees`. Nothing of the engine was
built or run. For the overlaps I wrote a small model of the crowd at a door, outside the repository; what it says is
marked as the model's.

**Verdict: approved, with four small changes (S1 to S4). The missed limit on overlaps is accepted for this package,
but not for the reason that Built gives: the throughput is not the cause. S1 corrects the text, and a package of its
own, NAV-32, takes the two causes. The end-on rule, the funnel, the post, the changed flow test and the mend in
`flow.rs` are approved. `cut_across` needs S2 before it merges. No second review if S2 and S3 go as written; send me
one line for each.**

## 1. The overlaps

**Accepted.** 0.22 % of agents and ticks, 7 ticks long, in a crowd that used to stand still for good. My limit was a
bad one: 1.1 times a figure next to zero, from a crowd that hardly pressed.

**Your reading does not hold.** You doubted it yourself at 3 and 4 m, and rightly.

- "Half a metre or more from a wall" does not clear the walls. A wall gives a line up to 3.5 × 0.5 + 0.1 = 1.85 m
  away. In the thick wood and in a door of 3 or 4 m, nearly everybody is that near to one.
- The model has your doors: 200 agents, ORCA and wall lines after `crowd.rs`, 20 starts for each row. It gives your
  figures closely enough (3 m: 2,515 ticks and 0.29 %, yours 2,309 and 0.257 %). Then I changed one thing at a time:

| Model, mean overlap (median ticks) | 2 m | 3 m | 4 m | 6 m |
|---|---|---|---|---|
| Old lines | 0.041 % (never) | 0.048 % (3,463) | 0.066 % (1,806) | 0.013 % (1,170) |
| New lines | 0.134 % (6,859) | 0.290 % (2,515) | 0.245 % (1,601) | 0.082 % (1,020) |
| New, sides chosen again when there is no way | 0.116 % (6,654) | 0.175 % (2,465) | 0.129 % (1,529) | 0.053 % (1,006) |
| New, 60 m/s² in place of 10 | 0.059 % (6,699) | 0.049 % (1,966) | 0.021 % (1,418) | 0.011 % (979) |

**Two causes, in the model:**

1. **The acceleration, the larger one.** ORCA picks a velocity that is safe now. `integrate` then lets the agent come
   only 0.17 m/s nearer to it in a tick. With a harder limit the flow is the same or better and the overlaps fall to a
   half and to a tenth. So the flow does not make them.
2. **The side of a wall is chosen before the neighbours are looked at.** The line past an end starts at the agent
   itself. It forbids stepping aside in front of that wall even when the wall is 1.8 m away, which the old line
   allowed. When that leaves no way, `lp3` keeps the walls and gives up on the neighbours. Choosing the sides again,
   by the velocity that the neighbours alone leave, takes 13 to 47 % off and costs no time to the door.

**Single runs cannot carry a limit of 10 %.** At 3 m the model's 20 starts spread by a third of their mean (new
lines), and by more than the mean (old). Any later limit is on the mean of 20 starts.

I do not put the repair in here. NAV-30 does what it was for, and both causes need a measurement of their own.

## 2. A wall seen end on

**Approved.** The rule compares the breadth of the wall, as the agent sees it, with 2 cm. I looked for three cases:

| Case | What happens |
|---|---|
| The near end is within 2 cm of the agent, and the wall goes off at any angle up to 90 degrees | It gives no line although it can stand in the way. The agent touches it already, and the mesh stops it. Nothing is lost but the last 2 cm of braking |
| The seam of a straight wall, agent less than 2 cm before it | Exactly on the seam both pieces are "end on". The same: it has braked before it got there |
| A wall of many pieces, each under 2 cm broad | All would vanish. The bake makes no such edges: a corner lies on a voxel, 0.15 m. A cut-off rest at a portal is one piece alone |

None lets an agent run through or fast into anything. Nobody can leave the mesh in any of them.

## 3. The corner

**The funnel: approved.** Who stands on a portal is in the next polygon, which is convex, so the way on from there is
right. At a point where many portals meet, all of them are left out at once, and that is right too. The goal and a
link's start come last and are appended in any case.

**`cut_across`: a link cannot be skipped.** `limit` ends at the polygon where the link starts, and the arrays stay in
step. Before a link the last polygon is never cut to, so a detour there may stay. Fine.

**But it can make a way worse,** in two ways. See S2 and S3.

## 4 to 7

| | Ruling |
|---|---|
| 4. The post | Approved. My expectation was wrong: standing in front costs less than either end until the agent is nearly past |
| 5. The count | 15 against 10 and 20 against 18 pass, and so did the earlier seeds (16 against 17, 20 against 19). The new second half is harder than the old one, as meant |
| 6. `settle_next` | Approved, and a good find. The old code asked the top of the heap, which may be a stale entry that `settle_next` throws away. Now the answer comes from the entry that was settled. No test of its own: the existing one fails without it in debug |
| 7. `off_a_wall_again` | Accepted, with S4 |

## Changes

**S1. Built: say what the overlaps come from.** Replace "It comes from how many people press through, not from the
walls" and what follows up to the table by: the limit is missed and accepted by this review; the two causes above, "in
a model of a door, not measured in the engine"; NAV-32. Say that the tables are single runs. The module spec's line
stays and gets "(NAV-32)".

**S2. A cut must not lead over dearer ground.** `cut_across` compares metres. The search compared costs. Where the way
goes along a road beside mud and crosses the mud at its narrow end, the agent's polygon borders the mud all along, and
the cut takes it straight through. It runs at every change of polygon, not only after a slide.
- `advance` has the filter: pass it on. No cut when any of `polys[0]` and `polys[k]` costs more than the cheapest of
  those left out.
- Test, on `PathCorridor` directly and not through a crowd: road along a wedge of dear ground, `with_area_cost` 5.
  Walk the corridor with `advance` along its corners; the polygons it enters are those of the plan. By hand, must
  fail: leave the rule out.

**S3. A cut must not make the way longer.** Both ways are measured to the middle of the edge where the corridor leaves
the later polygon. The real way may leave it 6 m from there, so with a hole between the two the shorter one by that
measure can be the longer one.
- In a test: 300 single agents with paths of their own (`flow_min_agents: usize::MAX`) over the yard and over one tile
  of trees 2.5 m apart. What is left of the way never grows by more than 0.02 m from tick to tick, as in
  `a_corner_is_left_behind`.
- If it holds, that is enough. If not, measure both ways to the end of this leg, the goal or the link's start, in
  place of the middle.

**S4. Two controls to name in Built.** (a) Which test fails with the end lines turned round: one must, or nothing
guards their side. I expect the gaps and the post beside the way. (b) `a_goal_off_the_mesh...` with a held goal that
can be arrived at; the text asks for it and Built does not have it.

**N1.** `CUT_POLYS` stands between `straight_path` and `funnel`, and only `cut_across` uses it. Put it there.

**N2.** My ruling said that a pawn which follows `desired_velocity` runs into a wall at full speed. It returns where
the agent really went, so that ends at the wall. The repair stays right: without it the agent does not brake.

---

# For the build spec

Into `docs/game-engine/build/game-ai/navigation.md`, after NAV-31:

```markdown
### NAV-32 Agents that press do not run into each other

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NAV-30 | todo |

**Scope.** Outline, filed by `reviews/nav30-review.md`; expand before starting. In a crowd that presses through a door
or a wood, up to 0.5 % of agents and ticks overlap by over 5 % of their radii, 0.35 m at the deepest. A model of a
door names two causes. Avoidance picks a velocity that the agent's acceleration cannot reach in the tick; and
`wall_line` chooses the side of a wall by the wanted velocity alone, so that at times no way is left that keeps clear
of the neighbours too. First measure both in the engine, over 20 starts for each door of 2 to 6 m and in the woods of
`measure_trees_in_the_navmesh`. Then: choose the sides again, by what the neighbours alone leave, when the first
choice leaves no way; and let avoidance know what can be reached, or let an agent brake harder than it speeds up. To
settle: which of the two, what it does to how a walk looks, and a limit on the mean of 20 starts. Not dearer than 5 %
in `bench_crowd_1000`.

### NAV-33 Short cuts keep off dear ground

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-30 | todo |

**Scope.** Outline, filed by `reviews/nav30-review.md`; expand before starting. `PathCorridor::optimise_visibility`
takes a straight line when nothing blocks it, and does not look at what the ground on it costs. So an agent of a
`Crowd` with a path of its own can walk through mud that its search went round. Found by reading: show it in a test
first. A short cut then counts only if it does not cost more than the way it replaces, as `cut_across` does since
NAV-30. To settle: whether the followers of a flow field do the same when they see their goal.
```

## What next

1. S1 to S4, and the checks. Then TERR-45's review, with the measurement on this code.
2. POP-33 and POP-24, as ruled. NAV-33 goes before NAV-32: it is small, and a wrong way is worse than a brush.

## Not checked

- The model is not the engine: a door of two blocks, no polygons, no flow field, a simple slide along walls. That it
  meets your figures speaks for it. The causes in the engine are for NAV-32 to show.
- S2 and S3 are from reading; I have not seen either go wrong.
- NAV-33 is from reading too.
- The wider suites had not run.

The model and its output are `/tmp/char/nav30-door-model.cpp` and `/tmp/char/nav30-door-model.txt` (modes: 0 old, 1
new, 2 sides chosen again, 3 always chosen by the neighbours, 5 new at 60 m/s², 6 old at 60 m/s²). They do not go into
the repository.
