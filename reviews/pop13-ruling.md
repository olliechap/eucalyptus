# POP-13, Traffic is vehicles: the full text (2026-12-28)

Decision Maker (delegated by the project owner). Read: `aae3f232` on `traffic`. Nothing was built or run.

**Ruling: build POP-13 next, from the text below. No other package must come first. It is one package of size M. I
approve one new crate edge and one new baseline entry; the exact rows are under "Approvals".**

## What the code has today

| There | Not there |
|---|---|
| `Traffic`: signals and cars, no entities (POP-02) | Anything that calls it outside a test |
| `population_tick`: members come alive and go back, by tier (POP-04) | A way to hand it a lane graph, except as a router |
| `KinematicPath` and `vehicles.follow`: a car without a body goes along a line (VEH-09) | Anything outside a test that makes one |
| `spawn_vehicle`, which makes its own entity | A public way to make an existing entity a vehicle |
| `NetVehiclePlugin`: a server's vehicles, seen by clients (VEH-17) | A test of a car on a path over the network |

## Decisions for POP-13

**D1. The flow holds the place. The path is only how the car is drawn along it.** Each tick traffic works out where the
front axle must be at the end of the tick, and gives the path the speed that takes it there from where it is. A rounding
error is put right a tick later, so the two cannot drift apart. `vehicles.follow` does not change.

**D2. A path is made again when the car's road changes, and never cut or patched.** It holds the pieces of road under
the car, the piece its front is on, the next connector and the lane after that. It is made again when the front passes
onto another piece, and when the car draws another way at a line. A car draws again only while it stands, with its front
axle behind the line, and the road under it is the same in both paths. So nothing on the screen moves.

**D3. It runs before the world's schedule, and declares nothing.** Population already runs as a callback of the frame
loop at order -40, before netcode (-10) and the world's schedule (0). Traffic is a part of that call. It adds no system,
so no world can refuse its schedule because of it, and `euc_gameplay::order` does not change. `vehicles.follow` runs
later in the same tick. A game that calls population from a system of its own puts that system before
`VehicleSet::PREPARE`, as for anything that spawns a vehicle.

**D4. The game hands in the lanes with a new call.** `population_tick_on_lanes(world, tick, lanes, jobs)` does what
`population_tick` does, with traffic, and with routes on the same lanes. A game with streamed lanes takes
`StreamedLaneGraph` out of the world, calls it with `graph_mut()`, and puts the resource back. So population needs no
edge to `euc_nav_world`.

**D5. A table says which members are traffic.** The game installs a table from archetype to vehicle model. A member of
kind Vehicle whose archetype is not in it, and every member of a world with no table, works exactly as today.
`MemberHooks::spawned` still runs for a traffic car, after the car is on the entity, so the game can add paint or
networking.

**D6. No road, no car.** A traffic member comes alive only when the flow takes its car: a car lane within 12 m, room on
it, out of view and far enough off. Otherwise it stays a record and may try again after the usual 2 s. A member never
stands in a street as an entity without a car.

**D7. Population removes cars at the end of the road, but only out of view.** Cars in `at_end` and `lost` go back to
their records as soon as no source sees them and they are `min_spawn_m` or more away, whatever their distance. One that
is seen stands where it is until then. No car is put on a lane that leads nowhere, or it would come straight back.

**D8. A draw avoids a lane that leads nowhere** when there is another way. It looks one lane past the connector. This
also turns cars back before the edge of the loaded streets.

**D9. All traffic cars are Kinematic, at every distance, and have no `VehicleLod`.** With one, the vehicles module
would give near cars a body and nobody at the wheel. Bodies come with POP-14.

**D10. A car the game takes is the game's.** If the entity is gone, has lost its `KinematicPath`, or is no longer
Kinematic (a player got in, and `gameplay_net.hand_over_vehicles` made it Full), the car leaves the flow on the next
tick and its path is removed. Without that, the car would drive off by itself when the player gets out.

**D11. Online, only the server runs traffic.** Cars are networked if the game calls `make_networked_vehicle` in its
`spawned` hook. Clients install no traffic; they see the cars as they see any vehicle that somebody else drives.

**D12. Nothing of traffic is saved.** A traffic entity has no `Persistent`, and the virtual store's saves are POP-08's.
After a load the flow finds the entities gone and lets the cars go (D10).

**D13. Its bench times population's half.** The vehicles' half has its own row and bench (`bench_traffic_150`, 0.4 ms).
The world in the bench holds real vehicles and 40 registered types.

---

# Replacement text for the build spec

Replace the whole of `### POP-13 Traffic is vehicles` in `docs/game-engine/build/game-ai/population.md` with this.

### POP-13 Traffic is vehicles

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-02, POP-04, VEH-09 | todo |

**Goal.** A game hands population its lanes and a table of car models. Members of those kinds then drive the streets as
real vehicles: they come alive out of view, keep their distance, stop at signals, and go back to their records when they
leave. Vehicle and flow never drift apart, and 150 cars fit the P4 row.

**Read first.** `reviews/pop13-ruling.md`. In `euc_population`: `src/plugin.rs`, `src/tiers.rs`, `src/traffic.rs`,
`src/member.rs`. In `euc_vehicles`: `src/path.rs`, `src/follow.rs`, `src/spawn.rs`. `make_networked_vehicle` in
`euc_gameplay_net/src/vehicle.rs`. `euc_client/examples/third_person.rs`, for the shape of an example.

**Change.**

| File | Change |
|---|---|
| `engine/layers.ron` (protected) | One edge, as in the ruling. |
| `euc_vehicles` `src/spawn.rs`, `src/lib.rs` | `make_vehicle`: a vehicle on an entity that is there. |
| `euc_nav` `src/lane.rs` | `nearest_lane` passes over lanes that are too far off to win. Same answers. |
| `euc_population` `src/traffic.rs` | `Car::moved_m`; the road under a car; a draw avoids lanes that lead nowhere. |
| `euc_population` `src/traffic_vehicles.rs` (new) | `TrafficModel`, `TrafficVehicles`: places, paths, who leaves. |
| `euc_population` `src/plugin.rs` | `population_tick_on_lanes`; both calls share one body; `PopulationStats::put_off`. |
| `euc_population` `src/tiers.rs`, `src/store.rs` | The planner's two new inputs; `put_off`. Crate-private. |
| `euc_population` `src/lib.rs`, `Cargo.toml`, `AGENT.md` | Exports; `euc_vehicles`; `euc_physics` for tests only. |
| `euc_population` `tests/traffic_vehicles.rs` (new), `tests/traffic.rs`, `tests/bench.rs` | Below. |
| `euc_vehicles` `tests/lod.rs`, `euc_nav_build` `tests/lanes.rs` | A test each. |
| `euc_gameplay_net` `tests/vehicle_world.rs` | A car on a path, seen by a client. |
| `euc_client` `examples/traffic.rs` (new), `Cargo.toml` | A small town a person can look at. |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write`. |

**API.**

```rust
// euc_vehicles
/// Makes a live entity a vehicle, as `spawn_vehicle` makes a new one. Replaces its place and velocity.
/// Refuses what `spawn_vehicle` refuses, and an entity that is not alive; then nothing has changed.
pub fn make_vehicle(world: &mut World, entity: Entity, spawn: &VehicleSpawn) -> Result<(), VehicleError>;

// euc_population
/// What a traffic member drives, and how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficModel {
    /// In `VehicleModels`. Its length is twice `chassis.half_extents_m[2]`, 1 to 25 m.
    pub vehicle: AssetId,
    pub driver: DriverParams,
}

/// The signals, the cars and the vehicles they are. A resource.
#[derive(Clone, Debug)]
pub struct TrafficVehicles { /* traffic: Traffic, models: BTreeMap<..>, runs: BTreeMap<AgentId, Run> */ }

impl TrafficVehicles {
    /// `tick_hz` is the world's tick, the same as physics'. Members of kind Vehicle whose archetype is in
    /// `models` are traffic. Refuses a driver out of range.
    pub fn new(tick_hz: u32, models: BTreeMap<ArchetypeId, TrafficModel>) -> Result<Self, PopulationError>;
    pub fn flow(&self) -> &TrafficFlow;
    pub fn signals(&self) -> &TrafficController;
    pub fn signals_mut(&mut self) -> &mut TrafficController;
}

/// `population_tick`, with routes on `lanes` and, if the world has `TrafficVehicles`, the traffic on them.
/// Call it once a tick, before the world's schedule or before `VehicleSet::PREPARE` in it.
pub fn population_tick_on_lanes(world: &mut World, tick: u64, lanes: &mut LaneGraph, jobs: Option<&JobSystem>);

pub struct PopulationStats {
    /* as before */
    /// Traffic members that found no lane, no room or no hidden place, and stay virtual for now.
    pub put_off: u32,
}
```

**Steps.**

1. **`make_vehicle`.** `spawn_vehicle` checks, spawns and builds; this one checks, asks whether the entity is alive, and
   builds. Share the code.
2. **`nearest_lane`.** Keep each lane's middle and reach (the furthest point from the middle), worked out where the
   chunk is inserted. Pass a lane over when the distance to its middle, less its reach, is more than the best so far
   plus 1 cm. The first of two equal lanes still wins.
3. **The draw.** Of more than one way, leave out those whose lane has no car lane after it, unless that leaves none.
   Then draw as now.
4. **The flow's side.** Keep in each `Car` how far it moved in the last step. Add a crate-private function that writes
   a car's road into a buffer the caller owns, rear first: the pieces it covers, the piece its front is on, and what
   comes next. That is the first connector ahead and its lane, or only the lane if the front is on the connector.
   With it go how many points lie before the front's piece, how many in it, the piece's length, `s_m` and the key
   `(turns, crossing, the next lane)`. Take a lane's points from `points()`. Sample a connector with `connector_at`,
   1 m apart at most, both ends in. A continuation has no points of its own.
5. **The order of a tick** in `population_tick_on_lanes`:
   1. Cars whose entity the game took (D10) leave the flow. Remove the `KinematicPath` if there still is one.
   2. `Traffic::step(lanes)`.
   3. Each car: write its path and its `MemberPose` (step 6).
   4. The tick as it is now: virtual step (with `LaneRouter::new(lanes)`), live members, plan, changes.
6. **A car's path.** If the key has changed, make a new `KinematicPath`. Leave out a point closer than 5 cm along the
   ground to the one before. Build it in three parts and read `left_m()` after each: that gives where the front's piece
   begins on the path and how long it is there. The axle's place is `begins + s_m / piece_length * length_there -
   overhang`, not below 0; the overhang is `half_extents_m[2] + axles[0].position[2]` (the front is -Z), not below 0. A
   new path starts at that place less what the car moved this tick. In every case `speed_mps = (place -
   travelled_m()) / dt`, not below 0. Write `MemberPose` from `TrafficFlow::pose`. If a path is refused, treat the
   car as lost.
7. **Who comes.** The planner gets a test for "is traffic". At most 4 of a tick's promotions are traffic's, nearest
   first, and those that must wait take no other member's place in `spawns_per_tick`. For each one:
   - find the nearest car lane; refuse one more than 12 m off, shorter than the car plus 1.5 m, or with no way on;
   - hold the front to between the car's length plus 0.5 m and the lane's end less 1 m;
   - ask the planner's own questions of the new place, front and rear: no source sees it, and it is `min_spawn_m` off;
   - try at the driver's speed for the lane, held to 0.95 of what stops by its end at 3 m/s²; if there is no room,
     try once more at 0;
   - if all fails, `put_off`: the record stays virtual and its last tier change counts as now, so it waits the dwell.

   An unknown vehicle model is refused in the same way, with one warning for each model. A record with `PARKED` is
   never given a car (POP-17).
   When the flow has taken the car, promote. The command inserts the member, its pose, the vehicle (Kinematic, no
   `VehicleLod`) and its path, then calls `spawned`.
8. **Who goes.** The planner gets a sorted list of cars that are to leave: those in `at_end`, and those lost, until they
   are gone. One that no source sees and that is `min_spawn_m` off is demoted whatever its distance and dwell, within
   `despawns_per_tick`. A lost car that is seen stands: its path keeps speed 0. Every demoted car leaves the flow in
   the same tick.
9. **`population_tick` with traffic in the world** has no lanes: set every path's speed to 0 and bring no traffic
   member alive. The next tick with lanes goes on from there.
10. **The bench**, then the spec's row, then `budgets-sync --write`.
11. **The example.** The grid of `tests/support/roads.rs` (by `#[path]`), 3 junctions a side and 100 m a block, with 60
    cars of three models from `euc_vehicles::examples`. Draw each car as a box with a smaller box for its cabin towards
    the front, a flat road, and a post at each line in its signal's colour. Keys 1 and 2 choose a camera above the town
    or one at a street corner. For the first 2 s the source has no view, so that the town fills; after that it has the
    camera's cone. `--film` and `--shot` work as in `third_person`;
    with `EUC_TRAFFIC_CAMERA=street` they start at the corner. The engine ships no art: boxes only.

**Tests.** In `euc_population/tests/traffic_vehicles.rs` unless said, in a world with physics, `VehiclesPlugin` and the
Deterministic executor, ticked in full.

| Test | Shows | Control |
|---|---|---|
| `a_car_is_where_the_flow_says` | 40 cars, 5 minutes: on a straight, the car's nose is within 5 cm of the flow's front. No worse in the last minute than in the first. | *By hand*: set the path's speed to the car's own `speed_mps`, and it grows. |
| `a_new_path_moves_nothing` | At each tick where a path is made again, the car moves as far as in the ticks beside it, within 1 cm, and turns no more than 1 degree beyond its rate. | *By hand*: start the new path at its first point. |
| `another_way_is_taken` | A car held for room at a line draws again, and goes down the lane the flow says. | *By hand*: leave the next lane out of the key. |
| `vehicles_do_not_touch` | 100 cars on the grid, 5 minutes: the boxes of no two vehicles overlap, from `WorldTransform`. | The check finds two boxes put on each other. |
| `cars_come_and_go_out_of_view` | A source with a view drives down a long road for 5 minutes. No car appears or goes in view or within `min_spawn_m`. Id and seed are the record's, and some car comes alive twice. | *By hand*: leave out the second question about the moved place. |
| `the_end_of_the_road` | A car at a dead end stands while it is seen, and is a record soon after it is not. It is not put back on that lane. | *By hand*: allow lanes with no way on. |
| `a_street_unloads` | The cars on a chunk that goes leave in the same way. The others drive on. | The lost list is not empty. |
| `the_game_takes_a_car` | Made Full, despawned, or its path removed: the car leaves the flow, its path is gone, and the car behind moves up. | A car that nobody took stays. |
| `other_vehicles_are_as_before` | A Vehicle member whose archetype is not in the table gets no car. With no table, on an empty lane graph, the new call gives the same store hash and entities as `population_tick`. | One whose archetype is in the table gets one. |
| `no_road_no_car` | Members 20 m from any lane stay virtual, are tried once each dwell, and pedestrians still come at the full rate beside 500 of them. | *By hand*: let them count in `spawns_per_tick`. |
| `without_lanes_cars_stand` | `population_tick` for a second stops the cars; then they go on with no jump. | Speeds are above 0 before. |
| `nothing_is_added_to_the_schedule` | The world's system names are the same before and after traffic is installed and has run. | |
| `the_same_seed_the_same_town` | Two runs, 0 and 3 workers: the same flow hash, store hash and transforms, bit for bit. | Another seed differs. |
| `a_draw_avoids_a_lane_that_leads_nowhere` (`tests/traffic.rs`) | Of 200 seeds at such a corner none takes it; where it is the only way, all do. | *By hand*: the old draw. |
| `make_vehicle_is_spawn_vehicle` (`euc_vehicles`) | Same components as `spawn_vehicle` gives, at each fidelity. A dead entity and an unknown model are refused, and change nothing. | |
| `nearest_lane_is_the_nearest` (`euc_nav_build`) | 2,000 places over the grid, with and without a heading: the same lane and offset as a search of all lanes with `project`. | *By hand*: halve the reach. |
| `a_car_on_a_path_is_seen` (`euc_gameplay_net`) | A Kinematic vehicle on a `KinematicPath`, made networked: a client sees it move, within 0.5 m of where the server had it at the tick shown. It never predicts it. | A server that stops it. |

The POP-02 tests must pass as they are, except where a number was measured with the old draw. Say which.

**Bench.** `bench_traffic_vehicles` in `tests/bench.rs`, in ms a tick. The grid of 16 junctions; 150 live cars of three
models; `VehiclesPlugin` and physics in the world; 40 registered component types, 4 of them put on each car by the
hook. Fill it, run a minute, then time 1,000 calls of `population_tick_on_lanes` a sample. Tick the world after each
call, untimed. Print the worst tick, and the mean of `vehicles.follow` beside it. The fixture's plain test checks that
150 cars are live and moving. Target 1 ms, hard limit 1.5 ms. I expect well under 0.3 ms; if it is over 0.5 ms, find
out why before review.

**Settings.** None. The 12 m, the 4 a tick and the margins are constants beside the code. `pop.min_spawn_dist_m.vehicle`
stays not live (POP-11).

**Goldens.** None.

**Done when.** The tests pass and every control by hand fails as told; the bench is under its target; a person can run
the example; the affected pre-merge check, `check-server`, `check-code-pins` and `check-feature-tests` pass.

**Review.** The Decision Maker, with the film below. Person check:
`cargo run --release -p euc_client --example traffic`, or without a window `-- --film <dir>@600-1020/60`, which
writes eight pictures a second apart; once more with `EUC_TRAFFIC_CAMERA=street`. Look for: cars in their lane and on
the right side, gaps between them, queues at red, none inside another, none sliding sideways or jumping at a junction.
Put both sets of pictures in the pull request.

**Not in it.** Cars with bodies, and cars that see the player, people or anything but cars (POP-14). Lane changes and
driving to a place (POP-15). Busier junctions (POP-16). Parked cars (POP-17). Making members to fill the streets
(POP-11): the game puts the records in the store. Drivers by district. Service units (POP-07). Saves (POP-08).
A `pop_*` tool for traffic.

**Limits to write down.**

- Cars have no body: a player walks and drives through them, and shots pass through on the server. This ends with
  POP-14.
- Online it shows more: a client gives every networked vehicle a body, and the server gives these none. A player who
  walks into a car is stopped by their own client and then put right by the server. Until POP-14, keep online players
  off streets with traffic.
- A live car wanders; it does not drive to its record's destination. Back as a record, it goes there from where it is.
- A member whose trip goes straight across country gets a car only near a road. Give it routes on the lanes.
- A car the game took is still a member: the game keeps `MemberPose` current, or population takes the car away.
- The tick after lanes load or go costs the signals more (2.1 ms at 2,025 junctions, POP-02).

**Spec.** Population: "Traffic", "Data flow per tick", Performance budgets. Vehicles: "Fidelity LOD", VEH-D7.

---

# Changes elsewhere

| File | Change |
|---|---|
| Population spec, budgets | The row "P4 (v1) traffic: 150 active vehicles" becomes "P4 (v1) traffic: 150 vehicles on the lanes: signals, cars, paths and tiers (`euc_vehicles` has its own row)", target ≤ 1 ms, hard limit 1.5 ms, measured by `bench_traffic_vehicles`. |
| Population spec, status and API | What is built, the limits above, and "seen in a game" no longer "not yet". |
| Vehicles spec | Population now makes the paths; `make_vehicle` in the API. |
| POP-14's outline | Add: "A server gives these cars no body, and its clients do; make the two agree. A car that a player gets out of." |
| POP-15's outline | A draw now avoids a lane that leads nowhere if there is another way; what is left is a lane with no other. |
| POP-11's outline | A traffic member comes alive only on a lane with room; count a `put_off` as a street that is full. |
| `docs/guide/traffic.md` (new), its `README.md` | "How do I fill the streets with cars": the table, the tick with streamed lanes, the hook, online, the limits. |
| `progress.md`, the build spec's opening paragraphs | Population's row. The package goes to `review`, not `done`. |
| `verification.md` | The person check above. |

# Approvals

| Protected file | Answer |
|---|---|
| `engine/layers.ron` | **Approved**, this row and no other, after `("euc_population", "euc_nav")`. |
| `verify/baselines/reference/euc_population.json` | **Approved**: one new entry, `euc_population::bench_traffic_vehicles`, target 0.001 s, hard limit 0.0015 s. The three that are there do not change. |
| `verify/gates`, `goldens`, `engine/ci`, `engine/supply-chain`, `euc_net_*`, `agents/*` | **Not needed, not approved.** If a check asks for a change there, stop and ask. |

```ron
        // Traffic's cars are vehicles: population puts a Kinematic vehicle and its KinematicPath on a
        // traffic member (population spec, Depends on; vehicles spec, Used by and VEH-D7; POP-13).
        // Vehicles never depend on population.
        ("euc_population", "euc_vehicles"),
```

Why the edge is right: both specs already name it, vehicles know nothing of population, and the crates that link
population today (`euc_client` with `world`, `euc_engine_mcp`) link physics already. `euc_physics` and `euc_asset_db`
are lower layers and need no row. `Cargo.lock` changes only between our own crates; a new third-party crate there is a
fault. A server that links population now also links vehicles; `check-server` must pass.

`euc_gameplay_net` gets a test and no change to its code. If the test finds a fault there, file it and tell me.

# If it does not fit

Split off the example, with the guide page, as POP-18. Do not split the tests or the bench. The package is then reviewed
without pictures and stays in `review` until POP-18 has them.

# What I did not check

- I built and ran nothing. The bench figure is a guess from POP-02's 0.022 ms and the count of cars.
- That no two vehicles touch in a bend. The flow keeps its cars apart, but a vehicle's nose and tail swing out from the
  line its axles follow. If the test finds a touch, report where; do not widen the gap to hide it.
- How the network test's 0.5 m compares with interpolation at that speed. Measure it, and tell me if it must be more.
- What 150 networked cars cost a client. The position and motion of one are about 26 bytes before compression, each time
  they are sent. Measure it with POP-14, when online traffic is worth having.
