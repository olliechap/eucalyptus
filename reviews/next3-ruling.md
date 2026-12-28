# The next package: POP-02, traffic in six parts (2026-12-28)

Decision Maker (delegated by the project owner). Read: `00865205` on `race-order`. Nothing was built or run.

**Ruling: build POP-02 next, cut down to size M: cars that follow the lanes, keep their distance and stop at signals,
as a model with no entities. The rest of the old POP-02 becomes POP-13 to POP-17. The first part needs no new crate,
no crate edge, no third-party crate and no setting. Its one protected file is a new baseline file, which I approve
below.** Before the first part a car drives nowhere on the lane graph. After it the model drives 150 of them. They
become vehicles a player sees in POP-13, which is the next step and needs one crate edge.

## The choice

| Candidate | Depends on | Why not first |
|---|---|---|
| **POP-02** (P4, L) | POP-01, NAV-06, VEH-09: all `done` | **Picked, split** |
| TERR-38 (P4, M) | TERR-06: `done` | Marks already show until their page is evicted. This makes them last. |
| WPART-17 (P6, M) | WPART-12: `done` | For 150 clients. No game here is near that. |
| WPART-44 (P6, M) | WPART-09, WPART-14: `done` | Its own trigger, a game's numbers, has not come. |
| WTHR-10 (P6, M) | WTHR-09: `done` | Lightning and a lock for competitive play. Small gain now. |
| GAME-64 (P5, M) | GAME-17: `review` | Helps agents that build games, not players. |
| NARR-10 (P5, M) | NARR-09: `review` | Only for games with missions and phones. |
| LGT-67, LGT-68 (P5, M) | WPART-46, LGT-66: `review` | Finer light indoors, and less work by hand in a bake. |
| CHAR-50 (P6, M), CHAR-52 (P6, S) | CHAR-44, CHAR-51: `review` | Finer looks. CHAR-52 first asks if it is worth it. |

**Why `--ready` did not show the last six:** it lists only a `todo` package whose dependencies are all `done`
(`engine/xtask/src/plan.rs`). Each of the six has one in `review`. `plan --ready --allow-review` is the flag for them.
Nothing is wrong with the plan.

**Why POP-02:** it is the largest gap for a player, POP-11, NAV-17 and BEH-29 wait for it, and what it stands on is
built.

## What is there, and what is not

**There:**

- **Lanes.** `LaneGraph` in `euc_nav/src/lane.rs`: lanes with width, limit and shape, `successors` through junctions,
  `nearest_lane`, and a signal slot for each arm of a junction. `euc_nav_world`'s `StreamedLaneGraph` streams it.
- **Roads that turn cleanly.** NAV-19: connectors of one arm that join one kind of lane never cross.
- **Drivers.** `DriverParams` in `euc_population/src/district.rs` has every number of the car-following and lane-change
  models, with checked ranges. Nothing reads them yet.
- **Records and tiers.** `VirtualAgentStore`, `TierPlanner`, `population_tick` and `MemberHooks`, for later parts.
- **Vehicles.** `KinematicPath`, `VehicleLod` and `spawn_vehicle` in `euc_vehicles`. Its benches already run 150 cars
  on straight lines (`tests/support/traffic.rs`).

**Not there:**

- **Nobody writes a signal** outside one navigation test. Every slot reads `Off`.
- **Writing one is slow.** `set_signal_state` looks through every junction of every chunk for each write.
- **Nobody outside the crate can list the signal slots, or read a connector's curve.** Both are private.
- **Nothing tells a caller that the graph changed,** though lane ids die when their cell goes.
- **Nothing drives a car with a body along a lane.** That is behaviour's driver task, in BEH-12 (P5, `todo`).
- **A Kinematic vehicle has no collider** (`spawn.rs`), so a player drives through one.
- **`euc_population` has no edge to `euc_vehicles`,** though both specs name it.
- **The budget table cannot be read.** The sync wants a column named `Target`, and "2× target" is not a number.

## The split

`POP-13` to `POP-17` are free on this branch.

| Id | Goal | Milestone, size | Depends on |
|---|---|---|---|
| **POP-02** | Cars and signals on the lane graph: the model and its two benches | P4, M | POP-01, NAV-06, NAV-19 |
| **POP-13** | They are vehicles: members on a `KinematicPath`, by tier, on the streamed graph | P4, M | POP-02, POP-04, VEH-09 |
| **POP-14** | Cars near the player have bodies and drive themselves | P5, M | POP-13, BEH-12 |
| **POP-15** | Lane changes: MOBIL, overtaking, and routes that need a change | P4, M | POP-13 |
| **POP-16** | Busier junctions: two arms at once, giving way, longer greens, green waves, congestion | P4, M | POP-13 |
| **POP-17** | Parking: parked cars by district, and cars that park and leave | P4, M | POP-13, POP-11 |

- **POP-13 needs one edge,** `("euc_population", "euc_vehicles")` in `engine/layers.ron`. I expect to approve it: both
  specs name it, and vehicles never depend on population. It is not approved yet; ask when POP-13 is expanded.
- **After POP-13** I would build POP-11, so a street fills by itself, then POP-15 or POP-16.
- **The P4 gate** (150 vehicles, 1 ms) stays with POP-13, where the vehicles are.

## Decisions for POP-02

**D1. The model has no entities.** It reads and writes a `LaneGraph` and its own cars. So it touches no schedule, needs
no edge, and cannot make a world refuse its systems. POP-13 puts it on the tick.

**D2. A car wanders.** At each junction it draws its next lane from its own seed and the number of turns it has made.
`LaneGraph::route` would put lane changes in a route, and cars cannot change lanes before POP-15.

**D3. One arm has green at a time.** Two arms at once would send left turns across oncoming cars, and giving way is
POP-16. With one arm at a time, cars on car lanes cannot cross (NAV-19). It is slower, and safe.

**D4. Green waits for an empty junction.** After amber and a pause, the next arm gets green only when no part of any car
is in the junction. No timing can then put two arms' cars in it together.

**D5. A car enters a junction only if it can leave it.** Otherwise a jam on one street would block the crossing one.

**D6. Amber and red have one rule, with no memory.** A car stops unless it would have to brake harder than 3 m/s². It
brakes at about 2, so it does not change its mind.

**D7. A car looks at most eight lanes ahead.** What it cannot see counts as a standing car. So a dead end, the edge of
the loaded world and very short lanes need no rule of their own.

**D8. Turns use car lanes only.** The promise of NAV-19 is for each kind of lane apart.

---

# Replacement text for the build spec

Replace the whole of `### POP-02 Traffic` in `docs/game-engine/build/game-ai/population.md` with this.

### POP-02 Cars and signals on the lane graph

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-01, NAV-06, NAV-19 | todo |

**Goal.** 150 cars drive the lane graph: each at its driver's speed, behind the car in front, round junctions, and
stopping at signals that change. No two cars overlap, no junction jams, and the same seed gives the same traffic. This
is the model only. POP-13 makes the cars vehicles.

**Read first.** `reviews/next3-ruling.md`. Population spec: "Traffic", the API sketch (Traffic), invariants 4 to 6,
POP-D4. `euc_nav`'s `src/lane.rs`; its `src/lane_follow.rs` for how a speed is kept for a bend. `DriverParams` in
`euc_population/src/district.rs`, `src/store.rs` for `state_hash`, `tests/virtual_alloc.rs`. `block()` in
`euc_nav_build/tests/lanes.rs`, for how roads are cooked in a test. NAV-19 in the navigation build spec.

**Change.**

| File | Change |
|---|---|
| `euc_nav` `src/lane.rs` | `revision`, `signal_slots`, `connector_at`; a signal write is one lookup. |
| `euc_nav_build` `tests/lanes.rs` | Tests of those four. |
| `euc_population` `src/signals.rs` (new) | `SignalPlan`, `TrafficController`. |
| `euc_population` `src/traffic.rs` (new) | `TrafficFlow`, `Traffic`: the cars and the step. |
| `euc_population` `src/lib.rs`, `AGENT.md` | Exports; two `PopulationError` variants; the crate's rules. |
| `euc_population` `tests/support/roads.rs` (new) | Streets for tests: a grid, a merge, a long road, a dead end. |
| `euc_population` `tests/traffic.rs`, `tests/traffic_alloc.rs`, `tests/bench.rs` (new), `Cargo.toml` | Below. |
| `verify/baselines/reference/euc_population.json` (new, protected) | Written by `budgets-sync --write`. |
| Population spec, navigation spec, this file, `progress.md` | Below, under Changes elsewhere. |

**API.**

```rust
// euc_nav, on LaneGraph

/// Goes up each time a chunk comes or goes. Lane ids and connectors kept from before may be stale.
pub fn revision(&self) -> u64;
/// The signal slots of the loaded junctions, ascending.
pub fn signal_slots(&self) -> impl Iterator<Item = SignalSlotId> + '_;
/// The place `offset_m` along a connector's curve and the way it goes there. None for a continuation or a stale one.
pub fn connector_at(&self, connector: &LaneConnector, offset_m: f32) -> Option<(WorldPos, Vec3)>;

// euc_population, signals.rs

/// One arm's turn. POP-16 lets a phase hold more than one arm.
pub struct SignalPhase { pub arm: u8, pub green_s: f32 }
/// The arms of a junction in the order they get green.
pub struct SignalPlan { pub phases: Vec<SignalPhase> }

/// The signals of every loaded junction.
pub struct TrafficController { /* a plan, a phase and the tick it ends, by junction */ }
impl TrafficController {
    pub fn new(tick_hz: u32) -> Result<Self, PopulationError>;
    /// The junction's plan: the game's, or the one it was given when it loaded.
    pub fn plan(&self, junction: JunctionId) -> Option<&SignalPlan>;
    /// Kept while the junction is not loaded. Starts when the arm that has green is done.
    pub fn set_plan(&mut self, junction: JunctionId, plan: SignalPlan) -> Result<(), PopulationError>;
    /// One tick. Writes the slots that changed.
    pub fn update(&mut self, lanes: &mut LaneGraph, flow: &TrafficFlow);
}

// euc_population, traffic.rs

/// A car to put on a lane. `s_m` is how far along the lane its front is.
pub struct TrafficCar {
    pub id: AgentId, pub seed: u64, pub lane: LaneId, pub s_m: f32,
    pub speed_mps: f32, pub length_m: f32, pub driver: DriverParams,
}
/// Where a car's front is.
pub struct TrafficPose { pub pos: WorldPos, pub forward: Vec3, pub speed_mps: f32 }
/// What the last step found.
pub struct TrafficStats { pub cars: u32, pub standing: u32, pub held_by_signal: u32, pub held_by_room: u32 }

/// The cars. Ascending by id, whatever order they came in.
pub struct TrafficFlow { /* cars, and the scratch the step reuses */ }
impl TrafficFlow {
    pub fn new(tick_hz: u32) -> Result<Self, PopulationError>;
    pub fn insert(&mut self, lanes: &LaneGraph, car: TrafficCar) -> Result<(), PopulationError>;
    pub fn remove(&mut self, id: AgentId) -> bool;
    pub fn pose(&self, lanes: &LaneGraph, id: AgentId) -> Option<TrafficPose>;
    pub fn ids(&self) -> impl Iterator<Item = AgentId> + '_;
    /// Whether any part of a car is in the junction.
    pub fn occupies(&self, junction: JunctionId) -> bool;
    /// Cars that stand at the end of the road: a dead end, or the edge of what is loaded. Theirs to remove.
    pub fn at_end(&self) -> &[AgentId];
    /// Cars taken out in the last step because the lane under them went.
    pub fn lost(&self) -> &[AgentId];
    pub fn stats(&self) -> TrafficStats;
    pub fn state_hash(&self) -> u64;
    pub fn step(&mut self, lanes: &LaneGraph);
}

/// Both, in the order they must run. A resource.
pub struct Traffic { pub signals: TrafficController, pub flow: TrafficFlow }
impl Traffic {
    pub fn new(tick_hz: u32) -> Result<Self, PopulationError>;
    /// One fixed tick: signals, then cars.
    pub fn step(&mut self, lanes: &mut LaneGraph);
}

// PopulationError gains
UnknownLane(LaneId), NoRoom(AgentId)
```

`DuplicateAgent` is the error for an id that is there already. `Invalid` is the error for a number out of range.

**Steps.**

1. **Navigation.** `insert_chunk` puts an `Off` entry in the graph's map of signals for every signal arm, and `unload`
   takes them out, as it does today. `set_signal_state` then changes an entry that is there and drops any other. The
   revision goes up in `refresh`. A write still changes nothing for a junction that is not loaded.
2. **Signals.**
   - When the revision changed, match the controller's junctions to `signal_slots()`. A junction that stayed keeps its
     phase and its time. A new one gets the game's plan or the default: each arm in turn, 12 s of green. It starts at
     the phase `junction id % phases`, so a town does not change all at once.
   - A phase is green for its time, then amber, then red for all for 1 s, then red until `flow.occupies` is false. Then
     the next arm gets green.
   - Amber lasts a quarter of a second for each m/s of the fastest lane on that arm, and 3 s at least. Red waits only
     for cars that could not stop (D6), so this is long enough for a driver at 1.5 times the limit.
   - A junction with one signal arm stays green.
   - `set_plan` refuses no phases, an arm twice, and a green that is not 1 to 120 s. When its junction loads, a plan
     that leaves out an arm or names one that is not there gives way to the default, and `plan` then shows the default.
3. **A car's way.** Its lane or connector, how far its front is along it, and the connectors it has drawn ahead, eight
   at most, in a fixed array. It also keeps those behind it that its body still covers. A draw takes one of the lane's
   `successors` that lead to a car lane, evenly, from `Rng::stream(seed, StreamId(turns made))`. When the revision
   changed, every connector ahead is looked up again by the lane it leads to. One that is gone is drawn again. A car
   whose own lane is gone, or a lane its body covers, is taken out and listed in `lost`.
4. **Who is where.** One sorted list of (piece of road, distance along it, id). A car is entered for every piece of
   road its body touches: on the one before, at that one's length plus what the front has gone past it. All connectors
   out of one lane count as one piece here, by distance from that lane's end, because they lie on each other where they
   begin. So a car waits behind one that turns off until all of that one has left the junction.
5. **Who may enter a junction.** First, by its signal: green or `Off` lets a car go; at amber and red it is held unless
   stopping needs more than 3 m/s² (`v² / 2d`). Then by room, for each lane led to, nearest car first, ties by id. The
   room is where the last car there will have stopped at 3 m/s², less its length; it is the whole lane when it is
   empty. Cars on a connector to it take their length and `min_gap_m` first. A car that does not fit is held, unless it
   cannot stop. The first car for an empty lane always fits, or a lane shorter than a car would block for ever.
6. **Who is in front.** The nearest of: the first car on the way ahead; where it is held; the end of the way drawn; and
   the next car for the same lane from beside it. The last is measured by distance to the join: of two cars let into
   one lane, the one further off follows the nearer one. Braking for that is no harder than `comfort_decel_m_s2` while
   the join is further off than the car needs to stop at 3 m/s².
7. **How fast.** The Intelligent Driver Model with the car's `DriverParams`. The desired speed is the limit times
   `desired_speed_factor`, and on a connector no more than `sqrt(lateral_accel_mps2 × min_radius_m)`. A slower piece
   ahead is slowed for in time, as `LaneFollower::target` does it. Braking is never harder than 8 m/s². Speed never
   goes below 0. Multiply for powers; `sqrt` is the only function used.
8. **All at once.** Every car's acceleration comes from where all of them were when the tick began. Then all move.
   There is no clamp that keeps cars apart. If two overlap the model is wrong, and a test must say so.
9. **Putting a car on.** `insert` refuses: a lane that is not loaded or not a car lane; `s_m` shorter than the car or
   past the lane's end; a length not 1 to 25 m; a speed at which it cannot stop at 3 m/s² by the lane's end; a driver
   out of range; and a place without room. There is room when the car ahead is `min_gap_m` off and neither has to brake
   harder than 3 m/s², looking back over the ways of the cars behind.
10. Benches, budget table, docs.

**Tests.** In `tests/traffic.rs` unless it says otherwise. The controls marked *by hand* are done once by breaking the
code, and noted in **Built**.

| Test | Shows | Control |
|---|---|---|
| `a_write_reaches_only_a_loaded_junctions_slots` (`euc_nav_build`) | Slots are listed when a chunk comes, gone when it goes; a write elsewhere is dropped | The same write with the chunk loaded is read back |
| `the_revision_moves_with_the_chunks` (`euc_nav_build`) | Up on insert, replace and remove | Same after a signal or congestion write, a refused chunk, a remove of none |
| `a_connector_is_read_along_its_curve` (`euc_nav_build`) | Starts at the end of one lane, ends at the start of the next | A continuation gives none |
| `a_car_keeps_the_models_distance` | Behind a car at a steady 10 m/s, limit 13.9: a gap of 19.9 m within 2% | With `time_headway_s` 1.0 it is 14.0 m |
| `a_car_stops_at_red_and_goes_at_green` | Stands within 5 m before the line, never past it; moves within 1 s of green | All slots `Off`: it does not stop |
| `one_arm_at_a_time_has_green` | Over ten cycles never two arms green or amber; each arm gets its green | A game's plan with two arms swapped changes the order |
| `green_waits_for_an_empty_junction` | A car that stands in the junction holds every arm at red | Without it green comes after the pause |
| `a_full_street_does_not_block_the_one_that_crosses_it` | Cars at a dead end fill a street; none stands in the junction; the other street flows | By hand: without the room rule cars stand in it |
| `two_lanes_join_without_touching` | 40 cars from two lanes into one: no overlap, all get through | By hand: without the distance to the join they overlap |
| `ten_minutes_without_a_touch` | 150 cars on a closed grid of 16 junctions, 36,000 ticks: no overlap at any tick; no car stands longer than 150 s; every car turns 5 times | Signals never updated (`Off`): the same check finds overlaps |
| `a_car_that_turns_off_is_not_clipped` | One car turns, the next goes straight on: no overlap | By hand: a key for each connector and they overlap |
| `a_slow_bend_is_slowed_for` | At a connector's start no car is faster than its bend allows, by 0.5 m/s | A straight connector is taken at the limit |
| `a_street_that_unloads_takes_its_cars` | They are in `lost` once; the rest go on; with the street back, new cars drive it | Unloading a street with no cars loses none |
| `the_same_seed_gives_the_same_traffic` | Equal `state_hash` at each 600th tick, cars put on in the opposite order too | Another seed differs |
| `insert_refuses_what_cannot_be` | One case for each rule of step 9 | Beside each, the nearest case that is taken |
| `tests/traffic_alloc.rs` (no harness) | After a warm minute, 600 ticks of `Traffic::step` allocate nothing | An `insert` of a car more than before is counted |

The overlap check draws each car as a rectangle 1.8 m wide from its front back along its way. It looks at every pair
within 30 m. Cars in lanes beside each other must not count: check that first, with two that stand abreast.

**Bench.** In `tests/bench.rs`, ignored, with `euc_verify_harness::bench`, as in `euc_weather/tests/bench.rs`.

| Bench | Measures | Target | Hard limit |
|---|---|---|---|
| `bench_minimal_traffic` | One `TrafficFlow::step`, 150 cars, warm, on the grid of 16 junctions | 0.15 ms | 0.3 ms |
| `bench_signals` | One `TrafficController::update`, 2,025 junctions of four arms, warm, with the changes that fall due | 0.05 ms | 0.1 ms |

Average each over at least 1,000 ticks in a row, or a tick when nothing changes would be all it measures. The tick
after a revision change costs more; print it, and put it in the spec if it is over 0.5 ms. No entities are involved,
so no registered types are needed. If a hard limit is missed, stop and say so. Do not raise it.

**Settings.** None. How long a green lasts is a junction's plan, which is data. `pop.signal_actuation` and
`pop.signal_actuation_queue` stay not live until POP-16.

**Goldens.** None.

**Done when.** The tests above pass; the suites of `euc_nav`, `euc_nav_build`, `euc_nav_world` and `euc_population` pass
with `lane_block.txt` unchanged; both benches are inside their hard limits; `xtask check-deps`, `check-server`,
`check-settings`, `check-det-math`, `check-code-pins`, `check-feature-tests` and `budgets-sync` pass; and
`cargo run -p xtask -- ci --affected --test-jobs 4` is green.

**Review.** That `ten_minutes_without_a_touch` fails with the signals off. That nothing keeps cars apart but the model.
That a held car stays held. That no `HashMap`, closure or trait object is kept.

**Not in it.** Entities, the plugin, `KinematicPath` and the streamed graph (POP-13). Cars with bodies, and cars that
see the player (POP-14). Lane changes, and routes to a place (POP-15). Two arms at once, giving way without signals,
longer greens, green waves, congestion and `force_phase` (POP-16). Parking (POP-17). Making cars to meet the density
field (POP-11). Buses, bikes and trams. Slowing for a bend inside a lane: only connectors carry a radius.

**Limits to write down.** With no controller running, slots are `Off` and cars from two arms can meet. On a closed ring
of streets that is full to the last metre nothing can move, as in life; POP-11 must not fill it that far.

**Spec.** Task slicing step 2; "Traffic".

---

# Changes elsewhere

**Build spec, new outlines after POP-12.** Each `todo`, "Outline, filed by `reviews/next3-ruling.md`; expand before
starting", with the milestone, size and dependencies of the table above.

- **POP-13 Traffic is vehicles.** A live member of kind Vehicle gets a car in the flow and a vehicle on a
  `KinematicPath` made from its way. Its virtual record takes over when it leaves. It runs on the tick over the
  streamed graph, which the game hands in. To settle: which of flow and path holds the place, so they do not drift
  apart; the peer edge to `euc_vehicles`; what clients of a networked game see. Gate: 150 vehicles within the P4 row.
- **POP-14 Cars near the player drive themselves.** Reduced and Full cars steer through behaviour's driver task, and
  the flow sees them, the player's car and people on the road as cars in front. To settle: who holds a car's place
  while it has a body. Until then a player drives through traffic.
- **POP-15 Lane changes.** MOBIL with `politeness` and `change_threshold_m_s2`, overtaking, and `LaneGraph::route`.
- **POP-16 Busier junctions.** Phases of more than one arm, giving way, junctions without signals,
  `pop.signal_actuation` and its queue, offsets along a road, `force_phase`, and `set_congestion`.
- **POP-17 Parking.** Parked cars by district, their owners, and cars that park and leave.

**Dependencies to change.**

| Package | Now | Becomes | Why |
|---|---|---|---|
| POP-11 | POP-04, POP-02 | POP-04, POP-13 | It fills streets with vehicles. |
| BEH-29 | BEH-11, POP-02 | BEH-11, POP-13 | People dodge vehicles, not a model. |
| NAV-17 | NAV-06, NAV-16, POP-02 | NAV-06, NAV-16, POP-13 | See below. |

NAV-17 measures how far a car strays from its lane. A car on a path cannot stray, so its gate means something only for
cars that steer (POP-14, P5). It is P4 and may not depend on a P5 package. Add a sentence to its scope that says so.
Whoever expands POP-14 settles its milestone.

**Population spec.**

- The budget table's header becomes `| Metric | Target | P7 target | Hard limit | How measured |`, with a line above it:
  "Target is P5 (v2) unless the row says otherwise." The sync finds columns by name and skips `P7 target`.
- The minimal-tier row: metric "Minimal-tier vehicles: car following and movement, 150 vehicles"; target `≤ 0.15 ms`;
  P7 `≤ 0.3 ms (350 vehicles)`; hard limit `0.3 ms`. Add "lane changes with POP-15".
- The API sketch's `TrafficController` and `SignalPlan`: as built, with what is left to POP-16 named.
- Implementation status: one paragraph; "Still to do" loses car following and signals.

**Navigation spec.** Implementation status: the three new calls and the cheaper write. In the sketch, `signal_slots`.
**`progress.md`.** Row 31 and section 31.

**Where POP-02 is named for something else now:** the comment on parked vehicles in `euc_population/src/agent.rs`
(POP-17), and "congestion aggregates per lane" in the population spec and in POP-03's text (POP-16).

# Approvals

- **`verify/baselines/reference/euc_population.json`:** approved as a new file with three entries and no samples, as
  the sync writes them: `bench_minimal_traffic`, `bench_signals` and `bench_spawn_ped`. The last has no bench until
  POP-06; other crates have such rows. If the sync writes any other entry or changes any other file, stop and ask.
- **`engine/layers.ron`, `engine/ci`, `engine/supply-chain`, `goldens`, `verify/gates`:** no change. `euc_population`
  already links `euc_nav`, and `euc_nav_build` and `euc_verify_harness` for tests.
- **Code pins:** no row expected. `TrafficController::update` takes the flow and not a closure for that reason. If the
  check asks for one, stop and ask.
- **Third-party crates:** none.

# What I did not check

- I ran nothing. The two bench targets are the spec's, not measured. The times and distances in the tests are worked
  out from the model; if one is wrong, correct it from the model and say so, not from what the code happens to do.
- I did not check that a grid of 2,025 junctions cooks quickly in a debug build. It is used only by the ignored bench.
