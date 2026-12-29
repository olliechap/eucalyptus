# What comes after POP-19: ruling, with POP-33 and POP-24 (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: the outlines of POP-33, POP-24 and the eight packages
named, `src/trips.rs`, `plan_ways` in `src/traffic.rs`, `lane_route.rs`, `lane_router.rs`, `tests/bench.rs`,
`docs/guide/ground-3d.md`. Nothing was built or run. Estimates are marked.

**Ruling: TERR-45 (trees and rocks in the navmesh) comes first. Then POP-33, which is small and ends a real hitch.
POP-24 is a measurement of an hour or two (estimate) that may close with its figures; do it when the bench machine is
free. After these, population has nothing left for P4, and traffic can rest.**

## Why TERR-45 first

Traffic now drives, parks, turns, gives way and answers a mission. What is left in it is seen by few. TERR-45 is seen by
everybody who grows terrain: since TERR-44 a tree is solid, so a body that follows the navmesh walks into the
trunk and stops there. The guide has to say so ("Characters that walk a navmesh do not know of trees, and walk up to
them"). In a game with many enemies that come at the player, it is the first thing one sees. What it needs is there:
TERR-11 is done, TERR-44 is built. It is CPU work that can be tested headless.

| Outline | Why not first |
|---|---|
| LGT-67, a room's own probes | The next after TERR-45, I think: daylight in a closed room is seen by everybody too. It is GPU work and has more to settle |
| LGT-68, lamps, lightmap UVs and materials to the bake | Matters to a game that bakes its world by commands; there is a way by hand |
| GAME-64, session-world agent commands | For agents that test games, not for a game. Good when another gameplay package waits |
| TERR-38, marks that last | Pretty, and nobody is stuck without it |
| NARR-10, phone messages | A game can build it on NARR-09 now |
| CHAR-50, CHAR-52 | P6, and hardly seen |
| POP-06, people in the streets | The biggest gap a city has, but it waits for BEH-14 and NAV-09, and those for others |

TERR-45 is an outline. Ask me for its text; two things in it are open (where the cook learns a type's radius, and what
a felled tree does to the mesh), so it wants its own ruling.

## POP-33: what I found

- **It is six hitches, not one.** A trip ends after six plans in vain (`IN_VAIN`), and each looks at every lane that
  can be reached: six times 6.3 ms, one in each street the car comes into. A game that sends one car to an island has
  that.
- **Only this case is dear.** A plan covers 800 m at the most (`PART_M`): 0.18 ms in the median, 0.5 at worst. At about
  0.3 µs a node that is under 2,000 nodes (estimate). The search of 6.3 ms is some 21,000.
- **So parts can leave every town as it is.** With 2,000 nodes in the first tick, a usual plan ends in the tick in
  which it began, as today, to the bit.
- **The car hardly moves meanwhile.** 21,000 nodes are 11 ticks, 0.2 s, 3 m. So no rule is needed for a car that
  drives on: if it has left the street, the plan is dropped and it asks again.
- **A cap on the nodes instead would be wrong**: a place across a river, 800 m off with the bridge far away, is found
  today and would be given up.

| Decision | |
|---|---|
| D1 | 2,000 nodes a tick, a constant. One search at a time, and nobody else plans while it runs |
| D2 | While a search runs it goes on in every tick, not in one of three as plans begin |
| D3 | When it ends, the car must be in the same street, on the same trip and still far enough from the line (`may_draw_anew`). If not, the plan is dropped, does not count as one in vain, and the car keeps its place in the order |
| D4 | A chunk that comes or goes ends the search; it begins again |
| D5 | Not in it: remembering places that no way leads to. Measure what a crowd sent to one does to the others, and write it down |

## For the build spec: POP-33

```markdown
### POP-33 A car's plan in parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-28 | todo |

**Goal.** No car's plan takes more than about 0.6 ms of a tick, also to a place that no way leads to. Today that is
6.3 ms, six times for each such trip. Towns whose plans are short run as before, to the bit.

**Read first.** `reviews/pop33-24-ruling.md`. `src/trips.rs` (`plan`, `plan_beside`, `Trip::plan`, `note`, `IN_VAIN`),
`src/traffic.rs` (`plan_ways`, `set_trip`, `may_draw_anew`, `state_hash`), `src/lane_router.rs` (the same for virtual
trips), `LanePlanner::begin` and `go_on` in `euc_nav`.

**Change.**

| File | What |
|---|---|
| `src/trips.rs` | `plan` in two: what is searched for, and what is made of the route |
| `src/traffic.rs` | The search under way; `plan_ways` begins it and goes on with it; the hash |
| `tests/trips.rs`, `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| Module spec, `docs/guide/traffic.md`, `progress.md` | Below |

**API.** None. `TrafficStats` stays.

**Steps.**

1. **Count first.** For each plan, the nodes it takes: in the towns of TRIPHASH and CITYHASH, in `bench_trips`, and
   for 300 random places 800 m off in `grid(45)`. Print median and most. If the most is over 2,000, take the next full
   thousand above it, up to 4,000. If that is not enough, send the figures before going on.
2. **A search under way.** The flow keeps, beside its planner: the car's id, the place it goes to, the number of the
   street it was in, where on the lane it began, the end of this part of the way and whether it is the last. One at
   most.
3. **Beginning.** As now: one tick in three, the car that has waited longest. `plan_beside` and what fails at once stay
   in that tick. Then the search gets the tick's nodes; if it is done, everything is as today.
4. **Going on.** In each tick after that, at the same place in the step, with the same number of nodes. Nobody else
   begins. `asked` of the car stays until its plan is taken, so it keeps its place in the order.
5. **The end.** The car is looked up by its id. It gets the plan, or the one in vain, if it has the same place to go
   to, is in the same street and in no junction, is not at the kerb, and `may_draw_anew`. Otherwise the search is
   dropped and nothing is counted. How near it came (`nearest_m`) is reckoned from where the search began.
6. **Dropped at once** when the car gets another trip or is taken out, and when `go_on` says `LanesChanged`.
7. **The hash** gets the search while there is one: the id, the street, where it began, and in which tick.

**Tests.** `tests/trips.rs`, unless said.

| Test | Shows | By hand, must fail |
|---|---|---|
| `a_place_that_no_way_leads_to` | `grid(20)` and a street apart from it, one car sent there: the search runs over more ticks than one, the trip ends as given up after six plans, and the car drives on all the while | |
| `a_long_way_round_is_found` | A place 300 m off across a gap, and the only way there several kilometres long: found, and it arrives. With 50 nodes a tick, by a constant for tests, too | Give up after the first tick's nodes |
| `parts_do_not_change_the_way` (unit test) | 100 random trips in `grid(12)`, a car that stands: the plan with 20 nodes a tick is the one in one go | |
| `a_plan_for_a_street_that_is_behind` (unit test) | The car passes its line while the search runs: dropped, nothing counted, and it plans in the next street. The same with a new trip, with the car taken out, and with a chunk that goes | Take the plan whatever the car did |
| `others_plan_meanwhile` | 100 cars on trips and 20 more sent to the street apart: everybody gets a plan in the end. Print the longest wait for one; at most 60 s | |
| The same twice, with one such search under way | Cars put in forwards and backwards: the same hash in each tick | |
| `tests/traffic_alloc.rs` | A tick in which a search only goes on allocates nothing once warm | |

TOURHASH, TRIPHASH and CITYHASH stay. If one moves, a usual plan took more than a tick: see step 1.

**Bench.** No entry. `bench_trips` within 5 %. Printed beside it: in `grid(45)`, one car sent to a street that no way
leads to, the worst tick against the one before this change, with the median of the ticks of the search; at most 1 ms,
0.6 is what I expect.

**Settings, goldens, file formats, crate edges.** None.

**The rest.** *Guide*: the limit about places that cannot be reached, if there is one, gets "takes up to a few seconds
until `GaveUp`, and costs no hitch". *Module spec*: a line in "Built" under POP-23 and the limit below.
*`navigation.md`* line on 6.3 ms: "in parts since POP-33".

**Limits to write down.** While one car searches far, the others wait for theirs, about 0.2 s among 15,000 lanes; many
that are sent where no way leads hold up the rest by six times that each. Congestion counts as it is when the search
comes to a lane.

**Not in it.** Remembering places that cannot be reached. Two searches at once. Virtual trips (they have it since
POP-30). A budget shared by both: together they are at most 2,600 nodes, about 0.8 ms.

**Done when.** The tests pass and the changes by hand fail as told; the three hashes are those from before; the bench
is as said; the usual gate passes.

**Review.** The Decision Maker, with the counts of step 1, the bench and the longest wait. No pictures.
```

## For the build spec: POP-24

```markdown
### POP-24 What making cars costs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-15 | todo |

**Goal.** Know where the tick of `bench_traffic_density` goes, and take out what is cheap to take out. **It begins
with a measurement and may end there.** The target of 0.5 ms is kept today, so nothing waits for it.

**Read first.** `reviews/pop33-24-ruling.md`, `reviews/pop15-review.md`. `Drive` and `bench_traffic_density` in
`tests/bench.rs`, `src/traffic_density.rs`, `population_tick_on_lanes`, the making and taking out of members in
`src/plugin.rs` and `src/traffic_vehicles.rs`.

**Steps.**

1. **Measure**, on a quiet machine, on a branch that is thrown away. Timers round the parts of a tick of `Drive`: the
   flow and the signals; counting and targets; looking for places; making a car (its record, its entity, its hooks)
   and taking one out; the paths of the cars; the rest. For each: the mean of a tick, the mean of a tick in which a
   car is made or goes, and the worst tick. For the worst, run the same ticks five times from one cloned state and
   take each tick's best, or the machine is what is measured. Write the table under "Built, and what differs".
2. **Stop here if** the whole is at most 0.25 ms in the mean, no tick is over 1 ms by its best of five, and no part
   but the flow takes over 0.05 ms in the mean. The package is then its table, and goes to `review` as "measured,
   nothing changed".
3. **Otherwise** take the largest part that is over its line, and only that one. No hash may move: no fewer cars made,
   none later, no other order. If it cannot be had without that, or takes more than about 200 lines, stop and send the
   table with what you would do.

**Tests.** None new if nothing is changed. If something is: a test that the drive makes the same cars in the same ticks
as before, by CITYHASH and by the hash of `Drive` over 60 s, printed on the commit before; `density_alloc.rs` as it is.

**Bench.** `bench_traffic_density`, before and after. Entry, target and limit stay.

**Settings, goldens, API, docs.** None, but for the build spec's table and `progress.md`.

**Not in it.** Fewer looks for places a second, making cars in parts, other caps: all of these change towns.

**Done when.** The table is in the build spec, and either step 2 holds or the one part is cheaper with every hash as
before.

**Review.** The Decision Maker, with the table. No pictures.
```

## Order

1. The PR after 1216, with POP-19 on top if its check has not begun.
2. Ask for TERR-45's text; I can write it while the check runs.
3. POP-33, best by whoever still has the traffic in mind. It and TERR-45 touch no file in common but `progress.md`.
4. POP-24's table, when nothing else runs on the machine.

## Not checked

How many nodes a usual plan takes: 2,000 is worked out from times and step 1 counts it. That cars wait at most 60 s
behind twenty searches in vain is a guess (6 plans of 11 ticks for each are 22 s in all, but plans in between begin
only one tick in three). What the tick of `bench_traffic_density` is today with POP-25 to POP-31 in. Whether TERR-45's
and LGT-67's prerequisites have more open points than their outlines say.
