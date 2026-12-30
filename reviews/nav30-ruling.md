# TERR-45 step 1, and NAV-30: crowds through narrow gaps (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: `d44792e5` and `d5585196` on `nav-trees`, the figures
of step 1 and the diff of the try. Nothing was built or run.

**Ruling: step 1 is accepted, and trees go into the bake as built. File NAV-30 (P5, M) from the text below and do it
now; TERR-45 depends on it. The try is the right idea and becomes its core, with one repair: as written it does not
brake at a wall that is made of pieces. The stall test keeps its limit of 2 ticks. The test of the goal off the mesh
may change, but only after a count over 20 starts. You may go on with TERR-45 steps 2 to 8 meanwhile, in commits of
their own. TERR-45 goes to review after NAV-30, with the measurement run again. POP-19's R1 is closed.**

## Step 1

Every limit on the bake holds with room: 27 to 79 KB for the mean tile where 120 were allowed, and a tile bakes faster
than the empty one. The cost of trees is not in the mesh. You stopped where the text said stop, and that found a fault
that every narrow gap has.

| You asked | Answer |
|---|---|
| "Thick, full size" | The same limits as thick and thicker. It is the honest thick cell; keep all five rows |
| "Inside" only where a top is more than a step up | Yes. That is D4, and feet on a low rock are right |
| Who arrives is taken out | Yes. My text wanted the way measured, not the packing. Write the 6 m into **Built** |
| Go on with TERR-45 meanwhile | Yes, steps 2 to 8 and their tests. None of them touches `crowd.rs`. Not the texts: they give figures that NAV-30 changes |
| A leaning trunk is cut at `height + radius * sin(lean)` | Approved. Mine was wrong |
| Columns that an outline touches are walled for links | Approved. A thin post counts |

**One figure has no limit and needs a package.** One tree felled costs 5 to 11.6 ms for each tile it is on.
`RebuildBudget::from_settings` counts 1 ms a tile, so the default of 2 ms lets two tiles through, about 23 ms in the
forest cell, on the tick's own thread when no jobs are given. The bench that says 0.67 ms for two tiles has tiles of
16 m and voxels of 0.2 m; the default is 32 and 0.15. It is older than trees and not TERR-45's to repair. I file it as
NAV-31, and the guide says it until then.

## The fault, and the try

I follow your cause. A wall forbids reaching it within half a second. The forbidden velocities are a cone, cut off at
the near side. The old line covers the near side only, for the closest point of the wall, so what stands beside the
way brakes as what stands on it. The try takes the side of the cone that costs least. Each of its three lines is safe
for that wall by itself, and that part I accept as it is.

The slack of 0.1 m/s I accept too. The mesh holds the agent's middle, and `integrate` takes the speed from where the
agent really went.

**What is wrong: a wall in pieces does not brake.** Walls come from polygon edges, so one straight wall is often two
or more segments, cut at a tile's edge or a polygon's corner. Take a wall 1 m ahead, in two pieces that meet at the
point the agent walks at, 3.5 m/s:

| | Allowed towards the wall |
|---|---|
| Before | 1.96 m/s |
| The try: the left piece says "pass me on the right", the right one "pass me on the left" | 3.5 m/s, straight at the seam |

The same goes for the inner corner of a room. The mesh still stops the agent, so nobody leaves it. But a pawn that
follows `desired_velocity` runs into the wall at full speed. A path does not aim there; `MoveTarget::Direct` and
brains that walk straight do.

**The repair.** An end where another wall goes on, to the other side of the line of sight, is not an end that one can
pass. In a gap between trees the ends are real ones, so the figures should stay. That is my expectation, not a
measurement.

## The two old tests

**`corridor_repairs_after_swap`: not loosened.** An agent that walks back 0.2 m for 12 ticks has a fault. Yours is one
candidate. Two things I saw while reading:

- 0.05 m is less than one tick at 3.5 m/s (0.058), so a corner can be stepped over without ever being "reached".
  Followers of a field use 0.3.
- `optimise_visibility` gives up a clear straight line when it crosses more polygons than the corridor has there
  (`j + 1 < hit.path.len()`). After an agent slides past a corner into a polygon beside its corridor, `merge_start`
  puts the way back in front, and this may be what keeps it there.

Print the corridor's polygons, its corners and the ray's result for those 12 ticks first. Then mend what they show.
Making 0.05 larger by itself is not a repair: with a wall between the agent and the next corner it would steer into
the wall.

**`a_goal_off_the_mesh_is_waited_for_where_it_left`: count first.** The test wants two things: nobody arrives while
the goal is in the air, and somebody does once it is back. For the second it relied on one agent of 40 standing within
0.3 m of the goal. Agents are 0.4 m in radius, so at most one can, and three that press evenly keep each other out.
Whether one gets in is luck, before and after.

But "a horde that surrounds you never arrives" would be a loss to a game. So, over 20 sets of starts, the old code and
the new: in how many does somebody arrive within 60 ticks of the goal's return, and within 600?

| Result | Then |
|---|---|
| New is at least three quarters of old, at both times | The second half of the test gets agents with `CrowdLod::None`, as `a_small_group_is_served_though_its_goal_never_stops` has. They stand on the spot during the wait, so it is the harder question: nobody has arrived in 1,500 ticks, and they do within 60 after. The first half keeps its 40 with avoidance |
| Fewer | Stop, and send me the counts |

## POP-19, R1

Enough. The tick has not changed, and the list with its room at once is a good find. 3.00 ms is on the limit and not
under it, on a machine that swings between 2.7 and 4.2; the text says so. No package.

---

# For the build spec

Into `docs/game-engine/build/game-ai/navigation.md`, after NAV-29. TERR-45 gets NAV-30 as a dependency.

```markdown
### NAV-30 Crowds through narrow gaps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NAV-24 | todo |

**Goal.** An agent of a `Crowd` walks through every gap that a path leads through, near its full speed. Walls beside
the way do not hold it. A wall ahead still brakes it.

**Read first.** `reviews/nav30-ruling.md`. In `euc_nav`: `src/crowd.rs` (the wall lines in `update_with`, `lp1` to
`lp3`, `steer`, `integrate`), `src/path.rs` (`corners`, `merge_start`, `optimise_visibility`), `walls_near` in
`src/query.rs`. `euc_nav_build/tests/dynamic.rs` and `tests/flow.rs`. The measurement in
`euc_terrain_cook/tests/foliage_nav.rs`.

**Change.**

| File | What |
|---|---|
| `euc_nav/src/crowd.rs` | The line of a wall, in a function of its own; the slack |
| `euc_nav/src/path.rs`, or `steer` in `crowd.rs` | What the 12 ticks show |
| `euc_nav_build/tests/narrow.rs` (new) | Gaps, walls in pieces, corners |
| `euc_nav_build/tests/flow.rs` | The second half of one test, if the count allows it |
| Module spec, `docs/guide/navigation-3d.md`, `progress.md` | See The rest |

**API.** None changes.

**Steps.**

1. **The faults first, on the old code:** `every_gap_with_a_way_is_walked` red, and the count over 20 starts (the
   ruling, "The two old tests").
2. **The line of a wall.** One function takes the wall, the wanted velocity, the horizon and the agent's other walls,
   and gives a line or none. Three lines keep clear of the wall: not up to it within the horizon, or past either end.
   The one that costs the wanted velocity least is taken. The first when they are equal.
3. **Ends that are none.** An end cannot be passed where another wall of the agent's list has an end within 0.02 m of
   it and leads to the other side of the line of sight to it. Such an end's line is taken only if the wanted velocity
   keeps it already by 0.01 m/s; else the wall has the lines that are left. Look for the other wall only when the end
   would be chosen: most walls are beside the way and never ask.
4. **The slack.** An agent may go at 0.1 m/s towards a wall that it is next to, or past the side of one. The comment
   says why: the mesh stops it there, and without it the walls of a gap leave no velocity that a float can hold.
5. **The corner that comes back.** Print the 12 ticks of `corridor_repairs_after_swap`, find the cause, mend it there.
   Steering goes on to the next corner only when the straight line to it is clear. The cause goes into **Built**.
6. **The old test,** by the count.
7. **Measurement, benches, texts, the wider checks.**

**Tests.** In `euc_nav_build/tests/narrow.rs` unless said.

| Test | What must hold | By hand, must fail |
|---|---|---|
| `every_gap_with_a_way_is_walked` | A wall with one gap, 0.9 to 1.6 m wide in steps of 0.05, at 0, 20 and 45 degrees to the voxels. Where `find_path` finds a way through: one agent is past it in at most 1.3 times the ticks of the open floor, and 20 agents all get past. At least 20 of the gaps have a way | The old line; the slack at 0 |
| `a_wall_in_pieces_brakes_as_one` | A `Direct` target 5 m behind a long wall, straight at the seam of two of its pieces, and at an inner corner. In the last half second before the wall the speed is within 0.2 m/s of that at the middle of one piece | Leave out step 3 |
| `a_post_is_passed` | A post 0.5 m wide in the way of a `Direct` target: the agent goes round it. Before, it stood there. If it already did not, say so | The old line |
| `off_a_wall_again` | Agents 0.0001, 0.001 and 0.02 m from a wall, long and short, each side: away from it at full speed after the time that their acceleration needs | Turn the end lines round |
| `a_corner_is_left_behind` | Corners at a tile's edge, in a tile and at the edge of a carved hole; 1.5, 3.5 and 7 m/s; 30 and 60 ticks a second: what is left of the way never grows by more than 0.02 m from tick to tick | Undo step 5 |
| `corridor_repairs_after_swap` (there) | As it is. At most 2 ticks | - |
| `a_goal_off_the_mesh_is_waited_for_where_it_left` (there) | By the count | Let a held goal be arrived at |
| `the_crowd_steps_the_same_at_any_worker_count` (there) | As it is | - |

**Measurement.** `measure_trees_in_the_navmesh` on the finished code, all five cells, beside the old figures: 95 %
arrive in at most twice the ticks of the empty cell, and 0 times inside. Two figures more for each cell: the share of
agents and ticks in which two agents overlap by more than 5 % of their radii, and the deepest overlap. On the old code
too. The share must not be more than 1.1 times the old one where the old crowd arrived (empty, forest, thick); in the
other two it is written down.

**Benches.** `bench_crowd_1000`, its three runs, before and after in turn, medians of at least 5: at most 5 % more.
The measurement's median step, which went from 0.45 to 0.51 ms in the full-size cell with the try, is written down. If
step 3 costs more than that, say what it costs without.

**Settings, goldens.** None. A golden with a crowd in it that moves is a stop: say which.

**The rest.** The module spec, "Crowds and local avoidance", point 3: a wall is a cone with three sides, and what an
end is. Implementation status, `progress.md`. In `docs/guide/navigation-3d.md`, "Many at once": a crowd goes through
any gap that the bake lets it through, one at a time where it is narrow; wider doors are quicker.

**Limits.**
- Two streams that meet in a gap for one still have to sort it out. Nobody gives way on purpose.
- An agent walks along a wall with nothing to spare: the mesh has its radius in it already.
- `SeparationOnly` and `None` look at no walls, as before.

**Not in it.** Queues and priority at doors. The packing around a goal. The cost of a rebuilt tile (NAV-31). Flyers.
New settings.

**Done when.** The tests hold and every control by hand has failed once; the measurement and the benches are inside
their limits and in **Built**; the cause of step 5 is written down;
`cargo run -p xtask -- ci --affected --test-jobs 4` passes.

**Review.** To the Decision Maker, with the count over 20 starts, the 12 ticks, the figures and what is different from
this text.

**If it grows past an M.** Step 5 with its test goes to a package of its own if its cause is in the baked mesh or in
`repair`. Then stop and tell me, since the old test must not be red on a branch that merges.

### NAV-31 What a rebuilt tile costs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-05, TERR-45 | todo |

**Scope.** Outline, filed by `reviews/nav30-ruling.md`; expand before starting. At the default 32 m and 0.15 m voxels
a `TileCache` tile takes 5 to 12 ms to build again, on the build container. `TILE_REBUILD_COST_MS` says 1, so
`nav.rebuild_budget_ms` lets through about ten times what it promises, and `bench_tilecache_carve` measures tiles with
a seventh of the cells. Let the budget count cells, or what the last tiles took to build in work and not in time,
since a clock may not decide in a shared crate; give the bench the default bake; then see what of a rebuild is spent
where. To settle: what a tile over the whole budget does, and whether a rebuild without jobs should be split over
ticks.
```

In `docs/guide/navigation-3d.md` (with TERR-45's texts), at the row for `TileCache`: a tile of the default size takes
5 to 12 ms to build again, so give `rebuild` jobs, or bake smaller tiles where much falls (NAV-31).

## Order

1. NAV-30, with TERR-45 steps 2 to 8 beside it if you have the hands. One commit for each package.
2. NAV-30's review. Then TERR-45's, on top of it, with the figures of the finished crowd.
3. POP-33 and POP-24, as ruled.

If step 3 of NAV-30 makes any row of the measurement miss, do not take it out again: send me the rows with and without.

## Not checked

- No engine code ran. The seam (1.96 and 3.5 m/s) is from a small model of the diff's wall lines, not from the crowd.
- The cause of the 12 ticks is unknown. Both of my candidates are from reading.
- I did not look for games that depend on the old braking. None in this repository steps a `Crowd` outside tests.
- The limits of 1.3 times, 1.1 times, 5 % and three quarters are my choice.
- "A seventh of the cells" is a sum from 16 m at 0.2 and 32 m at 0.15, without the borders.
