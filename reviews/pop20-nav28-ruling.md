# NAV-28 and POP-20: a route back to its own lane, and congestion (2026-12-29)

From the Decision Maker, delegated by the project owner. Read in `/home/claude/pop31` at `cd151441`: `lane_route.rs`,
`lane.rs` and `lane_follow.rs` of `euc_nav`, `tests/lane_routes.rs` of `euc_nav_build`, `trips.rs`, `lane_router.rs`,
the planning part of `traffic.rs` and `tests/trips.rs` of `euc_population`, both outlines, and the rulings of POP-16,
POP-23 (speed) and NAV-27. Nothing was built or run. "Estimate" marks what I worked out by hand.

**Ruling: NAV-28 goes first, S, as below. It mends a fault, it is small, and it changes the hashes of towns with
trips, which POP-20 is measured against. POP-20 follows, S, but it begins with a measurement and stops there if that
does not show a gain. It is off unless a game asks for it, so no town changes, with trips or without. For what a
player sees, POP-19 (lights that answer the traffic) comes before POP-20: it helps every car, also the ones that
wander, and most cars wander. No golden, protected path, setting, file format, crate edge or new crate in either.**

## Is POP-20 worth it?

Not for the speed alone, as far as the figures go.

- 0.12 and 0.19 are the most there is to win, not what congestion gives. A part of it is that a car that goes
  somewhere turns more often than one that wanders, and that stays. My estimate is 0.03 to 0.08 of the wandering
  speed.
- Only cars on trips plan. The cars that `TrafficDensity` makes, and those that drive off, choose at random and read
  nothing. In a game that sends nobody the package does nothing at all.
- Nobody on the pavement sees that a car took the other street.

What speaks for it is another thing, found by reading. **A car that finds its street full gives the way up, plans anew
in the next street, and nothing tells the plan that the street is full.** So it may be led back to the same one, up to
six times, and then its trip is given up. That happens where a player or a mission blocks a street. Whether it happens
often is not known. So the measurement looks at that town too.

**Something cheaper** is worth a look in the same measurement. In a grid many ways take the same time, and the planner
always gives the same one of them ("ties break by lane slot"). If each driver found each road up to a fifth longer or
not, by its seed, they would spread without anything being measured, written or smoothed. It cannot see a blocked
street. Try it by hand in one line; if it wins, I rule on it.

**What helps more**, I think: POP-19. With lights all cars wait at fixed times whether anybody comes the other way or
not. That is not measured either. Its outline is ready to be expanded.

## Your points

**NAV-28**

1. *May a route that is found today change?* **Yes, and only to a quicker one.** "None should" in the outline was too
   strong. A way that comes round the block into the lane it began on, and from there changes to the lane beside it,
   does not exist for today's search, so today it gives a slower way round. Every other route stays: the new node only
   adds ways that begin with a whole loop, so it is never on a quickest way that was found without it, and the order
   in which equals are looked at does not change. The test asks for just this: the same to the bit, or quicker.
2. *Cost of a search.* A node or a few more, 0.3 µs each, for a route that is found today. For a place behind the
   start it
   is much cheaper than now: **today that search looks at every lane that can be reached before it says no**, some
   29,000 nodes or 9 ms in the town of 14,784 lanes (estimate), in one tick, as a car's plan is not done in parts.
3. *The second cause*, a lane reached by a change at a place too far on: count it, do not mend it here.

**POP-20**

1. *Who owns a street that a game closed.* While the traffic measures, only it may write
   `set_congestion` (nothing checks that). The game gives its own seconds to the traffic (`set_delay`), which adds
   them to what it measures.
   While it does not measure it writes nothing, and the game writes to the graph itself, as today. Never two writers.
2. *`TrafficDensity` and parked cars that leave: nothing changes.* The outline's "fewer new cars there" is dropped. A
   district has a number of cars; one that is not made in the jam is made round the corner. A jam keeps new cars out
   by itself, as `insert` needs a gap and `may_pull_out` too. Cars that wander do not read the value.
3. *Hashes.* Off: all stay, with trips and without. On: towns without trips drive the same, as nobody plans, but the
   hash holds what was measured, so it is another number. Towns with trips change. That is what it is for.
4. *A search in parts* (virtual trips) may see a value change on its way. It does not matter: values only make lanes
   dearer, so the search stays right in what it can reach and may give a way that is a little off the quickest. A lane
   is written once a second at most, in a fixed order, so it is the same on every run.

## Approved, and not

| | |
|---|---|
| `LanePlanner`: a node of its own for the start | Approved. No public name changes |
| `plain_search` in `tests/lane_routes.rs` (NAV-28): the start does not count as having entered its lane | Approved. It is the fault that the test copied |
| A digest of routes by hand, as in NAV-27, compared by the rule "same or quicker" | Approved |
| `TrafficFlow::measure_congestion`, `set_delay`, `congestion`, and the first two on `TrafficVehicles` (POP-20) | Approved, **if the measurement passes** |
| Baseline entries, changed limits of `bench_lane_route` or `bench_trips` | No |
| A blessed golden, another limit in a test that is there | No. If one fails, send it to me |
| A second mend in the search, a cost by seed, a change in how cars that wander choose | Not without a ruling |

## For the build spec: NAV-28

Replace the outline by this.

```markdown
### NAV-28 A lane route that comes back to its own lane

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-27 | todo |

**Goal.** A place behind the start on the same lane has a route: round the block. Every route that is found today stays,
to the bit, or becomes quicker.

**Read first.** `reviews/pop20-nav28-ruling.md`, `reviews/nav27-review.md` (S3). `euc_nav/src/lane_route.rs`; in
`euc_nav_build` `tests/lane_routes.rs`; in `euc_population` `plan` and `plan_beside` in `src/trips.rs`.

**Change.**

| File | What |
|---|---|
| `euc_nav/src/lane_route.rs` | A node for the start |
| `euc_nav_build/tests/lane_routes.rs` | The tests below; `plain_search` |
| `euc_population/src/trips.rs`, `tests/trips.rs` | The comment of `plan_beside`; one test |
| Module specs of navigation and population, `docs/guide/traffic.md`, `progress.md` | The limit goes |

**API.** None changes.

**Steps.**
1. **On the old code** print a digest of NAV-27's 3,000 routes: for each its steps, `eta_s` and `cost_s` by their
   bits, or that there is none. Keep it as a file outside the repository.
2. **The fault first**: `behind_on_its_own_lane` below, red.
3. **The node.** The list has one more, after the goal's: `slots * 2 + 1`. `begin` puts the start there, with the slot
   of its lane in `Search`. One small function gives the slot of a node, and whether it was reached by a change: the
   start's is the start's lane, and it was not. `look_round` and `finish` use it in place of halving
   the node's number. Nothing else changes: not the order in which ways are looked at, nor how equals are treated.
4. **The digest again**, and compare each pair: the same bits; or a lesser `cost_s`; or a route where there was none.
   Anything else is a fault. Print how many of each.
5. **What is left without a route**: `why_there_is_none` below.
6. **Population.** `plan_beside` stays: a stop a little behind the car is still a stop here. Its comment loses NAV-28.

**Tests.** In `euc_nav_build/tests/lane_routes.rs` unless said.

| Test | Shows | By hand, must fail |
|---|---|---|
| `behind_on_its_own_lane` | `grid(6)`, 30 m back on the same lane, from every lane that has a way round: there is a route, its last step is on the first step's lane, its points go on without a gap (none over the longest step between two of a lane's points), `along_m` only grows, and a `LaneFollower` that is moved along it comes to the end without a jump back. 30 m ahead: still one step | The start in the node of its lane's beginning, as now |
| `no_route_is_quicker` (there) | Its plain search does not count the start as an entry of the lane; the rest stays. 200 pairs, and 200 more with the place behind the start | As above |
| `a_kept_planner_gives_the_same_routes`, `a_route_in_parts_is_the_same`, `chunks_come_and_go` (there) | As they are. The number of routes found goes up | |
| `why_there_is_none` | 300 of the pairs without a route in towns without the random costs of width and radius: a slow search in the test that may enter a lane again at any place where that is earlier along the lane. Print how many it finds that the planner does not. It asserts only that the planner finds none that the slow search does not | |
| `src/lane_route.rs`, `the_number_of_a_search_runs_over` (there) | As it is: the start's node is cleared too | |
| `euc_nav/tests/lane_alloc.rs` (there) | As it is | |
| `euc_population/tests/trips.rs`, `a_place_behind_the_car` | Alone in `grid(4)`, a place 60 m behind it in its own lane: it is there, with one plan, after four junctions or fewer, and has missed no turn | The old search: it wanders first |

In `euc_population` the hashes of towns without trips are those from before. Those with trips may change, and so may
virtual trips, which now go round the block and not straight there. Every assertion stays.

**Bench.** No entry. `bench_lane_route` and `bench_trips` within 5 %. Print for `grid(45)`, 300 places 30 m behind the
start: the time before (no route) and after, median and worst. And one search for a place that no way leads to: that is
the longest a car's plan can take.

**Settings, goldens, file formats, crate edges.** None.

**Limits to write down.**
- In place of the one that goes: "A lane that is reached by a change of lanes is not tried again from a place further
  back. So a place in it that is behind that change may have no route, or not the quickest", with the number that
  `why_there_is_none` printed.
- To find that there is no way takes a look at every lane that can be reached. Cars do not do that in parts.

**Not in it.** The mend for changes. U-turns. A car's plan in parts. If the search without a way takes over 2 ms, file
that as a package of population's.

**Done when.** The tests pass and the changes by hand fail as told; step 4 shows nothing but the three kinds; the hashes
without trips are those from before; the benches are as said; the usual gate passes.

**Review.** The Decision Maker, with the counts of steps 4 and 5 and the times. No pictures.
```

If over 1 % of the 300 have a way that the planner misses, send me the number; I will say whether that gets a package.

## For the build spec: POP-20

Replace the outline by this.

```markdown
### POP-20 Congestion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-23, NAV-28 | todo |

**Goal.** Cars that drive to a place keep out of streets that are full or blocked, if a game asks for it. If it does
not, every town runs as before, to the bit. **The package begins with a measurement, and ends there if there is no
gain.**

**Read first.** `reviews/pop20-nav28-ruling.md`, `reviews/pop23-speed-ruling.md`. `src/traffic.rs` (`Traffic::step`,
`plan_ways`, `draw_again`), `src/trips.rs` (`plan`), `tests/trips.rs` (`drives`, `a_blocked_street_is_driven_round`);
`LaneGraph::set_congestion` and `look_round` in `euc_nav`.

**Change.**

| File | What |
|---|---|
| `src/congestion.rs` (new, private) | What is measured of each lane, and the seconds it makes of that. Unit tests |
| `src/traffic.rs` | The switch, the sampling, the hash; `Traffic::step` writes |
| `src/traffic_vehicles.rs` | Passes the switch and a game's delays on |
| `euc_nav` `src/lane.rs` | The comment of `set_congestion`: one writer, and who |
| `tests/congestion.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| Both module specs, `docs/guide/traffic.md`, `progress.md` | Below |

**API.** On `TrafficFlow`; the first two on `TrafficVehicles` too.

    /// Whether it measures how much time cars lose on each lane, so that trips keep out of full streets. Off at first.
    /// While it is on, nobody else may write [`LaneGraph::set_congestion`]. Turned off, it takes back what it wrote.
    pub fn measure_congestion(&mut self, on: bool);

    /// Seconds that a lane costs a trip beside what is measured, 0 to 600: for a street that is closed. 0 takes it
    /// back. It is forgotten when the lane's cell goes, as signal states are, and does nothing while
    /// nothing is measured. It keeps trips out, not cars that wander: put something in the road for them.
    pub fn set_delay(&mut self, lane: LaneId, seconds: f32);

    /// How full a lane is: 0 where cars go as fast as they may, 1 where they stand. 0 if nothing is measured.
    pub fn congestion(&self, lane: LaneId) -> f32;

**Steps.**
1. **Measure first.** Build steps 2 to 4 roughly, on a branch, and run each town below with trips, seeds 7, 8 and 9, for
   20 minutes: without, with it, and, by one line in `look_round`, with each road up to a fifth dearer by a
   hash of the car's seed and the road.

   | Town | Look at |
   |---|---|
   | `grid(4)`, 150 cars, with lights and without | Mean speed as a share of the wandering town's |
   | `grid(4)`, 100 cars, no lights, a street in the middle blocked in both lanes by somebody who stands there | Trips there, trips given up, plans, cars that come into the blocked street |

   **It goes on if** the share without lights rises by 0.03 or more and the one with lights falls by no more than
   0.01; **or if** in the blocked town a tenth more trips arrive, or half as many are given up, and neither share
   falls by more than 0.01. Means of three seeds. Otherwise stop: send the figures, and nothing is merged but them. If
   the third way is as good as the first in the first town, send the figures too before going on.
2. **Sampling.** A lane has its turn once a second: when its slot, modulo the ticks of a second, is this tick's number.
   In the pass over the cars after they have moved, a car whose front is on a lane that has its turn adds 1 to its
   cars and its speed, no more than the limit, to its speeds. Not one in a junction, and not one at the kerb (coming in
   it counts, standing not).
3. **Smoothing.** For each lane with something on it, `cars` and `speeds` go a sixtieth of the way to what was just
   counted. A lane under 0.01 cars is forgotten, and 0 is written. The list is sorted by lane, and lanes that went
   are dropped at a turn.
4. **The value.** `v = (speeds + 0.25 * limit) / (cars + 0.25)`: as if a quarter of a car always drove there freely, so
   that an empty lane is free and one car that stops for a moment is no jam. The seconds are
   `length / v - length / limit`, at most 120, and the game's delay on top. `congestion` is `1 - v / limit`.
   For 100 m at 13.9 m/s: one car that stands for good 29 s, four 115 s.
5. **Writing** in `Traffic::step`, after the cars, only the lanes that have their turn. The delays of a game are
   written at the lane's turn too, on lanes without cars as well.
6. **The hash** gets the lanes, their two numbers and the delays, only while it is on.
7. **Nothing else reads it.** `plan` and `LaneRouter` have weight 1 already. `TrafficDensity`, parked cars and cars that
   wander stay as they are.

**Tests.** `tests/congestion.rs`, unless said.

| Test | Shows | By hand, must fail |
|---|---|---|
| `src/congestion.rs`: `what_a_lane_costs` | The figures of step 4; a car at nine tenths of the limit under 1 s; a jam that goes is under 1 s after 6 minutes; never less than 0, over 720 or not a number, for a lane without a limit and one of 0.1 m too | Leave out the quarter of a car: an empty lane keeps its jam |
| `off_is_as_before` | The town with trips and the town without: flow, store and paths tick for tick as in a world that never heard of it, and every lane of the graph at 0. On, then off: 0 again | |
| `a_town_that_wanders_does_not_care` | On against off, without trips: every car at the same place in each tick, 10 minutes | |
| `they_keep_out_of_a_blocked_street` | The blocked town of step 1, seed 7: what the measurement gave, less a third of the gain. Once the street is free and 6 minutes have gone, it is used again | Do not write: as many go in as before |
| `a_closed_street` | `set_delay` of 600 on a street's lanes: within 2 s no new plan leads through it, but for a place in it. Taken back: they come. The cell goes and comes: nothing is left. | Do not add the delay |
| `it_does_not_swing` | Two ways of the same length between two places, 60 cars to and fro for an hour: neither has more than 70 % of the cars of any 5 minutes after the first ten. Print the shares | Smooth over 2 s in place of 60: print, it need not fail |
| `a_town_of_trips_keeps_moving_with_it` | 250 cars in `wide_grid` and `grid`, 20 minutes: no touch, the limits of `a_full_town_of_trips_keeps_moving` | |
| `the_same_with_workers_and_congestion` | 0 and 3 workers, with virtual trips in parts: the same flow and store | |
| `tests/traffic_alloc.rs` | Warm, with it on: a tick allocates nothing | |

Every test that is there passes unchanged, with it off.

**Bench.** No entry. Off: `bench_trips`, `bench_traffic_vehicles` and `bench_minimal_traffic` within 5 %. On, printed
beside `bench_trips`: at most 0.01 ms a tick more for 150 cars. More: send me the figure.

**Settings.** None: a town wants it or not, so the game says so where it makes its traffic. **Goldens, file formats,
crate edges.** None.

**The rest.**
- *Guide*: when to turn it on (a game that sends cars somewhere), how to close a street, and that this does not stop
  cars that wander. The limit "Cars on trips take the shortest way and do not avoid full streets" gets "unless".
- *Module spec*: in "Congestion", take out the virtual aggregates and "and to the density field (fewer new cars on
  jammed streets)", with the reason of the ruling; the API line gets the three functions.

**Limits to write down.**
- Only cars that plan read it. A plan holds for up to 800 m, so a car that has one drives into a jam that came after.
- It knows what was, not what will be: it looks back about a minute.
- Virtual cars are not counted, as they have no lane. They read it.
- A red light counts as time that is lost, as it is.
- A game's delay goes with the cell and has to be set again when it comes back.

**Not in it.** Cars that wander and choose by it. Virtual flow. Queues that are foreseen. A new plan for a car that has
one. Lights (POP-19).

**Done when.** The measurement passes and is in "Built, and what differs"; the tests pass and the changes by hand fail
as told; the hashes with it off are those from before; the benches are as said; the usual gate passes.

**Review.** The Decision Maker, first with the figures of step 1, then with the change. No pictures.

**If the measurement fails**, the outline stays closed with the figures under it, set to `review`, and says "not built".
```

## Order

1. NAV-28, a PR of its own.
2. POP-20's step 1, on top of it: some hours of runs at the most, and it may end there.
3. While that runs, ask for the text of POP-19. I would build it before the rest of POP-20, if both are to be built.

## POP-31's figures

109 in the hour with 32 in the last quarter, never over the ceiling, none in view, 0.018 ms, and the hashes at rate 0:
**as ruled, no second look needed**. 73 cars in three seeds together is what change 2 allowed. `max_cars` 200 in that
test is right: 150 was the test's own members, so the cap and not the rule kept cars back. The example's end, 24 in
thirty minutes, is a living street. It may go on once the suites and the gate pass.

## Not checked

- Whether trips are led back into a full street often. By reading they can be. Step 1 shows it.
- The 9 ms for a search that finds nothing: 14,784 lanes, two nodes each, at NAV-27's 0.3 µs.
- That a sixtieth a second and a quarter of a car are the best numbers. They are chosen so that a red light does not
  turn drivers round. If the measurement is near its bound, try 30 s and 120 s once and print them; do not search
  further.
- Whether a virtual test compares a path that went straight because there was no route. If one changes, send it to me.
