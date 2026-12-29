# NAV-27, lane routes and nearest lanes in a large town: the full text (2026-12-29)

Decision Maker (delegated by the project owner). Read: `8cbfe4ba` on `trees`: `euc_nav/src/lane.rs`; in
`euc_population` `virtual_sim.rs`, `route.rs`, `lane_router.rs`, `trips.rs` and their tests; both specs;
`/tmp/pk/keep/zz_virtual.rs`. Nothing was built or run. The measured figures are the coordinator's. "Estimate" marks
what I worked out.

**Ruling: two packages, both before POP-25. First NAV-27, S at its upper edge: a planner that keeps its list, whose
search can also stop and go on, and `nearest_lane` by chunks, with the same answers as today to the bit. Then POP-30,
S: the virtual simulation spends a number of nodes a tick; a trip sets out direct, as it does now without a route, and
is put on its route when that is found. Three baseline entries are approved. No crate edge, setting, golden, file
format or new crate.**

## Your questions, in short

| Question | Answer |
|---|---|
| Is the kept list enough | No. Four trips of 800 m would still take about 0.75 ms and four of 2 km about 4 (estimates). The limit is 0.8 |
| Fewer nodes or a sliced search | Sliced, with the same routes. A better bound needs tables that change with every chunk, and a search from both ends has other ties. Navigation's own invariant 2 says it: work beyond the budget rolls to the next tick |
| What a trip does meanwhile | It goes direct at once. When the route is there it goes over to it, timed from its own start. Nobody sees a record |
| The graph changes in between | A chunk came or went: the search ends without a route and the trip stays direct. It is not begun again, or streaming could hold the queue for ever |
| Signals and congestion change in between | They are read when a node is closed, as now. The virtual router weighs no signals, and nobody writes congestion yet. The route is valid and the same on every machine, for the nodes of each tick are the same |
| Order, workers, a save | One queue, in the order in which trips asked: by tick, then by id. It is worked off in the serial part, so workers do not matter. Records are not saved today, and so neither is the queue |
| `CoarseRouter` is public | It gets one method with a default that calls `route` whole. A game's router compiles and behaves as before |
| `routes_per_tick` | Stays 4: how many trips may ask in a tick, and the only bound for a router that cannot stop. Beside it `route_nodes_per_tick`, 600 |
| Cars on trips | They keep the planner, whole searches, no slices |
| What must come before POP-25 | POP-25 builds on neither. But the limit is broken today, and both are small. If time is short, POP-25 may go before POP-30, not before NAV-27 |

Why not only a lower `routes_per_tick`: with 1, one trip of 2 km still takes over 1 ms, and two trips that start
together lose a route for nothing.

## Decisions

**D1. One search, one code.** `LaneGraph::route` becomes "a new planner, one whole search". So there are not two
searches to keep equal, and every test of routes that is there tests the new one. That the new one gives what the old
one gave is shown once, by hand, with a digest from before.

**D2. One list, not four.** A node holds its time, where it is entered, whence it came and the number of the search
that last touched it, 32 bytes at most. A node of an older search counts as untouched, so nothing is cleared. The
connector is not copied in: its index among the successors is enough, for the graph may not change during a search.

**D3. What is counted is every entry taken from the open list**, also those whose node is closed already, so that the
time is bounded whatever the graph is like. The order of the entries is as now: least time, then least node.

**D4. A search belongs to one state of the graph.** It keeps the revision, the number of slots and the lane settings
that it began with. With another revision or number of slots it ends with `NavError::LanesChanged`. It must never
panic, also with another graph.

**D5. The nearest lane by chunks.** Each loaded chunk keeps the middle of the box round its lanes' points and the
furthest point from there, as a lane does. First the chunk with the least possible distance is searched, then every
other one that can hold something as near, with the same `PASS_OVER_M`. Today the lower slot wins among equals, and
chunks are not in the order of slots: so at the same distance the lower slot replaces the higher.

**D6. A route that comes later (POP-30).** The trip's record is as if it had had the route from the beginning: same
`depart_tick`, arrival by the route's time. The record jumps, by about 25 m for each second it waited (estimate), 60 m
at the most in a full queue. It is on the route only if it is still the same trip: the same slot and generation, still
virtual, the same cursor, still travelling without a route. A trip that a game sent has none, as now.

**D7. The queue is short.** 32 trips. In your example of 5 trips a second a search of 2 km takes 5 ticks, so mostly
none or one waits. After a crowd wakes, those who ask while the queue is full stay direct: nearly all of them, as
today.

## Approved, and not

| | |
|---|---|
| `bench_nearest_lane` and `bench_lane_route` in `euc_nav.json`, `bench_virtual_routes` in `euc_population.json`, all by `budgets-sync --write` | Approved, with the numbers below |
| `NavError::LanesChanged`, `LanePlanner` | Approved |
| Goldens, settings, code pins, crate edges, crates, a changed assertion in a test that is there | None |

---

# Text for navigation's build spec

Replace the outline of NAV-27 with this.

### NAV-27 Lane routes and nearest lanes in a large town

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | NAV-06 | todo |

**Goal.** In a town of 14,784 lanes the nearest lane is found in about a hundredth of a millisecond, and a route costs
only what it searches. A search can stop after a number of nodes and go on later. Every answer is the one of today, to
the bit.

**Read first.** `reviews/nav27-ruling.md`. `euc_nav/src/lane.rs`: `refresh`, `insert_chunk`, `nearest_lane`, `route`;
`flatten_route` in `src/lane_follow.rs`. In `euc_population`: `src/trips.rs` (`plan`, `plan_beside`),
`src/lane_router.rs`, `plan_ways` in `src/traffic.rs`.

**Change.**

| File | What |
|---|---|
| `euc_nav/src/lane_route.rs` (new) | `LanePlanner`: the search, moved out of `lane.rs`. Unit tests |
| `euc_nav/src/lane.rs` | `route` calls it; bounds of a chunk; `nearest_lane` by chunks |
| `euc_nav/src/lib.rs` | `LanePlanner`, `NavError::LanesChanged` |
| `euc_population/src/trips.rs`, `src/traffic.rs` | `TrafficFlow` keeps a planner; `plan` takes it |
| `euc_nav_build/tests/lane_routes.rs`, `tests/lane_alloc.rs` (new) | Below. The town is `euc_population/tests/support/roads.rs`, taken in by `#[path]` |
| Both module specs, `AGENT.md`, `progress.md`, `docs/guide/traffic.md` | Below |
| `verify/baselines/reference/euc_nav.json` (protected) | Two entries, by `budgets-sync --write` |

**API.**

```rust
/// Finds routes in a [`LaneGraph`] and keeps its lists between them. The routes are those of [`LaneGraph::route`].
#[derive(Clone, Debug, Default)]
pub struct LanePlanner { /* nodes, the open list, the search under way */ }

impl LanePlanner {
    pub fn new() -> Self;

    /// [`LaneGraph::route`]. Drops a search under way.
    pub fn route(&mut self, graph: &LaneGraph, from: (LaneId, f32), to: (LaneId, f32), cost: &LaneCost)
        -> Result<LaneRoute, NavError>;

    /// Begins a search that [`Self::go_on`] works off. Drops one under way.
    pub fn begin(&mut self, graph: &LaneGraph, from: (LaneId, f32), to: (LaneId, f32), cost: &LaneCost)
        -> Result<(), NavError>;

    /// Searches on, at most `nodes` nodes, and takes from `nodes` what it used. None while it is not done. Fails with
    /// [`NavError::LanesChanged`] if a chunk came or went since it began, and with [`NavError::NoLaneRoute`]
    /// if no search is under way.
    pub fn go_on(&mut self, graph: &LaneGraph, nodes: &mut u32) -> Option<Result<LaneRoute, NavError>>;
}
```

`LaneGraph::route` and `LaneGraph::nearest_lane` keep their signatures.

**Steps.**

1. **Before anything else**, on the old code, print a digest of 3,000 routes (every step's lane, `from_m`, `to_m` and
   `via`, and `eta_s` and `cost_s`, by their bits) and of 5,000 nearest lanes. The pairs are those of the tests below.
   Keep the output for the review.
2. **The planner.** Move the search as it is; change only where its state lives (D2). Keep the order in which ways out
   and changes of lanes are looked at: at equal times the first one stays. The number of the search goes up by one
   each time; when it runs over, the list is cleared once. The list grows to twice the graph's slots and does not
   shrink.
3. **Parts.** `begin` checks the ends as `route` does. `go_on` checks the revision and the slots, and takes entries
   until `nodes` is 0, the goal is closed or nothing is open. `route` is `begin` and one `go_on` without a bound.
4. **Nearest lane** as in D5. A chunk without lanes is passed over. The distance to a lane is worked out with the same
   operations as now, from the lane's own origin.
5. **Cars.** `TrafficFlow` keeps a planner. It is not in the hash. `LaneRouter` stays as it is and gains by the
   nearest lane; POP-30 gives it a planner.

**Tests.** In `euc_nav_build/tests/lane_routes.rs` unless said.

| Test | Shows | Control |
|---|---|---|
| `a_kept_planner_gives_the_same_routes` | 3,000 random pairs, one planner for all: `grid(12)`, `wide_grid(8)` and a town with buses. 50 m to right across; the same lane ahead and behind; no way there; costs with width, radius, congestion and red lights. Each equals `LaneGraph::route`, steps, points, `eta_s` and `cost_s` | *By hand*: do not raise the number of the search. Routes differ or are missing. And the digest of step 1 is the same as before |
| `a_route_in_parts_is_the_same` | 300 of them with 1, 7 and 600 nodes at a time: equal, and the nodes used add up to the same number | |
| `no_route_is_quicker` | 200 pairs on `grid(6)`: a plain search in the test without a bound for the way left, over the public API, finds the same `cost_s` within 1 ms | |
| `chunks_come_and_go` | 200 times a random chunk goes or comes, a route after each: as from a new planner. During a search: `LanesChanged`, and the next `route` is right. With a smaller graph and with an empty one: an error and no panic | *By hand*: leave out the check. It panics or gives a way through lanes that went |
| `the_nearest_lane_is_the_same` | 5,000 places against a loop over all lanes in the test: in streets, just between two lanes, at chunk corners, 20 km off; with and without a heading, for cars, buses and sidewalks; after chunks went and came, so that slots are not in the order of chunks | *By hand*: let the first of two equals win; and leave the reach out of the bound. Each fails |
| `src/lane_route.rs`: `the_number_of_a_search_runs_over` | Set to `u32::MAX - 1`: the next four routes are right | *By hand*: do not clear |
| `tests/lane_alloc.rs` | Once warm, `begin` and `go_on` up to the last part allocate nothing, and `nearest_lane` nothing. The last part allocates only the route that it gives | *By hand*: a new planner each time |

In `euc_population` every test passes unchanged, and the hashes of `the_same_with_workers` and of the bench's town
with trips are those from before the change, tick for tick (by hand). That is the best proof for the cars.

**Bench.** In `lane_routes.rs`, on `grid(45)`: 14,784 lanes.

| Entry | What | Today | Target | Limit |
|---|---|---|---|---|
| `euc_nav::bench_nearest_lane` | One call, 300 places in the streets | 0.10 ms | 0.01 ms | 0.02 ms |
| `euc_nav::bench_lane_route` | One route of 800 m, 300 pairs, one planner | 0.25 ms | 0.20 ms | 0.30 ms |

Print beside them: median, p95 and worst for 200 m, 800 m and 2 km, and the time for each node. From `bench_trips`
print the median and worst plan again (0.7 and 1.1 ms before; 0.2 to 0.35 for the median is my estimate).
`bench_trips`, `bench_traffic_vehicles` and `bench_minimal_traffic` are not slower than before by more than 5 %. If
the target for the route is missed, send me the figures; do not change the search to reach it.

**Settings.** None. **Goldens.** None.

**The rest.** The module spec gets `LanePlanner` in the API sketch, two budget rows, and a decision row: "A search of
lanes can go on in a later tick, and gives the route that a whole one gives | One long route may not take a tick's
budget | Tables for a better bound; a search from both ends". POP-23's limits (build spec, module spec, guide) get the
new time of a plan, and no longer name NAV-27. The guide needs no new page.

**Limits to write down.**

- A planner keeps up to 64 bytes for each lane slot of the graph: about 1 MB for 15,000 lanes. Keep one for each user,
  not one for each route.
- A route of 2 km in a grid still searches about 2,800 nodes, about 1 ms in one go. Take it in parts.
- `begin` and `go_on` must be given the same graph. A chunk that comes or goes ends the search.
- Congestion and red lights that change during a search count from then on.

**Not in it.** The virtual simulation (POP-30). Fewer nodes: tables, levels of roads, search from both ends. Routes on
jobs. Congestion (POP-20). Navmesh paths.

**Done when.** The tests pass and every control by hand fails as told; both digests and the hashes are the same; the
benches are under their targets; the usual gate passes.

**Review.** The Decision Maker, with the digests from before and after and the bench figures. No pictures.

---

# Text for population's build spec

After POP-29. Check first that no other branch has taken the number.

### POP-30 Virtual trips get their routes in parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POP-03, NAV-27 | todo |

**Goal.** The virtual simulation keeps to its budget when a crowd sets out at once in a large town. A long trip gets
its route a few ticks later.

**Read first.** `reviews/nav27-ruling.md`. `src/virtual_sim.rs` (`step`, `route_trip`), `src/route.rs`,
`src/lane_router.rs`, `src/store.rs` (`apply`, `send`, `promote`, `demote`), `population_tick_on_lanes` in
`src/plugin.rs`.

**Change.**

| File | What |
|---|---|
| `src/route.rs` | `CoarseRouter::route_part` with its default, `RoutePart`; a finished route put into the cache |
| `src/lane_router.rs` | `LaneRoutes`, `LaneRouter::kept` |
| `src/virtual_sim.rs` | The queue, the nodes, `waiting` |
| `src/plugin.rs` | Keeps `LaneRoutes` in the world and hands it to the router |
| `src/agent_surface.rs` | `waiting` beside `routed` |
| `tests/virtual_sim.rs`, `tests/virtual_alloc.rs`, `tests/bench.rs` | Below |
| Both specs, `AGENT.md`, `progress.md` | Below |
| `verify/baselines/reference/euc_population.json` (protected) | One entry |

**API.**

```rust
/// How far a route is that is searched in parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutePart {
    There,
    NoWay,
    /// Ask again with the same trip in the next tick.
    GoesOn,
}

pub trait CoarseRouter {
    fn route(/* as before */) -> bool;

    /// As [`Self::route`], but may stop once `nodes` is used up; it takes from `nodes` what it used. The default does
    /// the whole route and leaves `nodes` alone.
    fn route_part(&mut self, kind: AgentKind, from: WorldPos, to: WorldPos, nodes: &mut u32, out: &mut Vec<CoarsePoint>)
        -> RoutePart { /* route() */ }
}

/// What a [`LaneRouter`] keeps from tick to tick: a planner, and the trip it searches for.
#[derive(Clone, Debug, Default)]
pub struct LaneRoutes { /* private */ }

impl<'a> LaneRouter<'a> {
    /// As [`Self::new`], and long routes are searched in parts, tick after tick.
    pub fn kept(graph: &'a LaneGraph, routes: &'a mut LaneRoutes) -> Self;
}

pub struct VirtualSimConfig {
    /* as before, and */
    /// Most nodes of the router's graph searched in one step. A route that needs more goes on in the next one, and its
    /// trip goes direct until it is there.
    pub route_nodes_per_tick: u32, // 600; at least 1
}

pub struct VirtualStats {
    /* as before, and */
    /// Trips that wait for a route, after the step.
    pub waiting: u32,
}
```

**Steps.**

1. **The router.** A router made with `kept` begins a search when it is asked for another trip than the one it
   searches for (kind and both ends, to the bit), and goes on otherwise. `LanesChanged` is `NoWay`. A router made with
   `new` or `with_costs` keeps nothing and does whole routes, as now.
2. **The queue.** At the beginning of a step, before the parallel part, the queue is worked off from its head until
   the nodes are used up or it is empty. For each: is it still the same trip (D6)? Is its route in the cache by now?
   Else `route_part`. With `There` the route goes into the cache and the trip on it; with `NoWay` the trip stays
   direct; with `GoesOn` it stays the head. Doing this first means that the parallel part sees the new records.
3. **New trips**, in id order, as now: from the cache; else, while `routes_per_tick` allows, `route_part` with what is
   left of the nodes, if nobody waits. With `GoesOn`, or if somebody waits or no nodes are left, it goes to the end of
   the queue, if fewer than 32 are there. It counts as `direct` in that step, and as `routed` in the one in which its
   route comes.
4. **The plugin** takes `LaneRoutes` out of the world for the tick and puts it back, and makes one if there is none.

**Tests.** In `tests/virtual_sim.rs` unless said; those with a `LaneRouter` on `grid(12)`.

| Test | Shows | Control |
|---|---|---|
| `a_long_route_comes_later` | One trip that needs over 600 nodes: direct for as many ticks as nodes / 600, then on its route, with `arrive_tick` and points as from `LaneRouter::new` at once. A short one has its route in its first tick | |
| `never_more_than_its_nodes` | 5,000 wake within a second, trips of 1 km: a router that counts sees at most 600 nodes in any tick, and never more than 32 wait | *By hand*: give each trip its own 600. Over |
| `a_trip_that_changed_gets_no_route` | While it waits a trip is sent elsewhere, comes alive, comes alive and goes back, is removed and its slot used again, or arrives: the route is not put on it, and no route is left in the cache without a user | *By hand*: check the slot only |
| `two_wait_for_one_route` | Two trips between the same tiles: one search | |
| `a_chunk_ends_the_search` | A chunk comes while one waits: it stays direct, and the next one in the queue gets its route | |
| `streaming_all_the_time` | A chunk comes or goes in each tick for 10 s: nobody waits longer than the queue is long, short routes are still found | *By hand*: begin the search again. The queue stands |
| `a_games_router_is_as_before` | A router with `route` only: the state hash of `run_city` is as before the change, for all worker counts | |
| `the_same_with_workers_in_parts` | 10,000 ticks with a `LaneRouter` that keeps: the same hashes with 0, 2 and 5 workers and shuffled | |
| `tests/virtual_alloc.rs` | A warm tick in which a search goes on and does not end allocates nothing | |

Every test that is there passes unchanged.

**Bench.** `bench_virtual_routes` in `tests/bench.rs`: your crowd. 5,000 vehicles near one source in the town of 45 by
45, trips of 2 km, all set out within 60 ticks; measured are the ticks in which somebody waits. Today 4.6 ms, 6.0 at
worst. Target 0.5 ms, limit 0.8 ms (estimate: 0.3), as the module's row for the virtual simulation. Print the same for
800 m, the worst tick, how many of the 5,000 got a route and how long the longest waited. If the worst tick is over
0.8 ms on a quiet machine, send me the figures: then 600 is too much, or the end of a route costs more than I think.

**Settings.** None. **Goldens.** None.

**Limits to write down.**

- A trip that waits is where a direct trip would be, and jumps to its route when that is there: some 25 m for each
  second it waited. Only records do so.
- 32 trips wait at most. When a crowd sets out at once in a large town most of it goes direct, as before.
- 600 nodes a tick are about 13 trips of 2 km a second. A town with more has the rest go direct, or shares routes.
- A chunk that comes or goes ends the search under way, and that trip stays direct.
- `VirtualStats::routed` counts a trip in the step in which its route came, so in a step it can be more than
  `errands`.
- A game that calls `population_tick` with `LaneRouter::new` has whole routes, as before. `LaneRouter::kept` is the
  better one.

**Not in it.** Routes for trips that a game sent and that no car drives. Saving the queue. Better routes for walkers.

**Done when.** The tests pass and the controls by hand fail as told; the bench is under its target; `bench_trips` and
the others are within 5 %; the usual gate passes.

**Review.** The Decision Maker, with the bench figures. No pictures.

---

# Changes elsewhere

- **Population's module spec**: a budget row "Virtual simulation while a crowd sets out, 5,000 vehicles, trips of 2
  km, 2,025 junctions | ≤ 0.5 ms | — | 0.8 ms | `bench_virtual_routes`" with POP-30. Until then, a limit: "In a large
  town, trips that set out together break the virtual simulation's limit: 4.6 ms with four of 2 km in a tick
  (POP-30)." Write that with NAV-27, with the figures that NAV-27 leaves.
- **POP-20's outline**: "A search in parts (NAV-27) reads congestion while it runs. Write it at a fixed rate, not in
  each tick, or say that this does not matter."
- **Order**: NAV-27, POP-30, POP-25.

## Not checked

- Nothing was built. 0.01 and 0.20 ms, 0.3 ms for the crowd, 25 m for each second and all that says "estimate" are not
  measured.
- Your figures for one call differ by what else runs: `nearest_lane` 0.10 ms alone and 0.26 in the bench of cars,
  `route` 0.25 and 0.35. The targets are for calls alone. In a running world expect more.
- Whether the support file of `euc_population` can be taken into a test of `euc_nav_build`: it uses only `euc_math`,
  `euc_nav` and `euc_nav_build` in the part that I read. If a check refuses it, put a small town of its own there.
- How often a game's streaming brings a chunk, and so how often a long search is lost while a player drives.
