# The next package: POP-27, traffic sees what is in the road (2026-12-29)

Decision Maker (delegated by the project owner). Read: `c12d8639` on `trees`. Nothing was built or run. "Estimate" marks
what I worked out and did not measure.

**Ruling: build POP-27 next, from the text below, size M. It is not on your list: it is the half of POP-14 that needs
no driver task, so it does not wait for BEH-12. Cars stop for the player, for people, for any vehicle in their way and
for a parked car that was pushed into the road. After it: POP-28, cars near the player are solid (outline below). Then
POP-23. One baseline entry is approved. No crate edge, setting, golden, file format or new crate.**

## The choice

| Candidate | Depends on, in the code | Why not first |
|---|---|---|
| **POP-27** traffic sees what is in the road | POP-13, POP-15, POP-16, POP-17, POP-22: all there | **First.** A player who stands in a street meets it in the first minute |
| **POP-28** cars near the player are solid | POP-27; physics has kinematic bodies | **Second.** Before POP-27, solid cars would push the player along the street |
| POP-23 cars that drive to a place | POP-15 | **Third.** Opens POP-25. Few players can tell that a car wanders |
| POP-19 lights that answer | POP-16; wants `match_junctions` made incremental | Fixed greens look right already |
| POP-20 congestion | POP-15 | Nobody reads it before POP-23 plans routes |
| POP-24 what making cars costs | POP-15 | 0.23 ms against a target of 0.5; nothing waits |
| POP-18, POP-21 | open; POP-21 changes `.mlane` and a golden | P5. They polish what already works |
| BEH-12 GOAP, smart objects, driver task | BEH-11 | L, and see below |
| GAME-64, NARR-10 | GAME-17, NARR-09, both review | Helps builders; one kind of game |
| TERR-38, LGT-67, LGT-68, CHAR-50, CHAR-52 | open | Judged on a GPU, and there is none here |

**On BEH-12.** It is not what stands between the player and solid traffic. The flow already holds every car's place and
speed, so it can see and stop by itself. A driver task is needed only for cars that leave their line: to swerve, to be
rammed and drive on, to chase. That stays in POP-14. When POP-14 is expanded, split the driver task out of BEH-12 as a
package of its own, M. Do not split it now: nothing would use it.

## What is there

| There | Where |
|---|---|
| Every car's place, way ahead (8 hops), old lane while it changes | `traffic.rs`: `Car`, `Hop`, `Beside` |
| Following and stopping rules that need only a gap and a speed | `follow_mps2`, `clear`, `stopping_m` |
| Holding a car at a line, and drawing another way after 2 s | `decide_entries`, `Hold::Room`, `draw_again` |
| The boxes of vehicles that are not traffic, twice a second | `parked_cars.rs`: `Others`, `Footprint` |
| Where a vehicle is, without an edge to physics | `euc_vehicles::vehicle_pose` |

| Not there | What follows |
|---|---|
| A car's width in the flow | `TrafficCar::width_m` |
| A vehicle's velocity, without an edge to physics | `vehicle_velocity` |
| Any way for the flow to know what is not its own car | the rest of the package |

## Decisions

**D1. A road user is a box with a velocity, not a car on a lane.** A person who crosses, a car across two lanes and one
that lies in a junction have no lane. Each car looks along its own way and finds what reaches into the strip it will
drive over. The flow's own cars stay as they are, and never see each other this way.

**D2. Population finds the vehicles; the game names the rest.** Every `Vehicle` that is not a car of the flow and not a
body `ParkedCars` still has counts by itself, also one on a `KinematicPath` of the game's. People are the game's: it
writes them to `RoadUsers` each tick. Population has no edge to gameplay or physics and gets none.

**D3. Only movement across the way is looked ahead.** The box is stretched by one second of its movement across the
car's way. Movement along it only counts as the speed to follow. So a player close behind a car does not make it
brake, and an oncoming one in a bend does not either, but one who drives or walks across is seen a second before.

**D4. A car that would have to stop inside a junction waits at its line.** Otherwise one parked car shuts a crossing.

**D5. Cars do not go round what stands in a street of one lane.** They wait. With a second lane beside, POP-15's rules
take them round, for they get the same gap and speed from a road user as from a car.

---

### POP-27 Traffic sees what is in the road

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-15, POP-17 | todo |

**Goal.** A traffic car stops for whatever is in its way: the player on foot or in a car, a person who crosses, a car
the game took, a parked car that was pushed into the road. It follows a player who drives slowly, goes round one who
stands where there is a lane beside, takes another street where one is blocked, and drives on when the way is free.

**Read first.** `reviews/next5-ruling.md`. In `euc_population`: `src/traffic.rs` (`step`, `decide_entries`, `fits`,
`gain`, `gap_beside`, `may_begin`, `next_speed`, `insert`), `src/traffic_vehicles.rs` (`step`, `come_on`),
`src/parked_cars.rs` (`Others`), `src/lane_change.rs`. In `euc_vehicles`: `src/place.rs`.

**Change.**

| File | What |
|---|---|
| `euc_vehicles` `src/place.rs`, `src/lib.rs` | `vehicle_velocity`, beside `vehicle_pose` |
| `euc_population` `src/road_users.rs` (new) | `RoadUser`, `RoadUsers`; the box in the way of a piece of road; finding the vehicles |
| `euc_population` `src/parked_cars.rs` | `Others` uses the box from there; says which bodies it has. Same answers |
| `euc_population` `src/traffic.rs` | What each car has in its way, and the six places that use it (steps 4 to 8) |
| `euc_population` `src/traffic_vehicles.rs` | Hands the road users to the flow each tick; the width of a new car |
| `euc_population` `src/lib.rs`, `AGENT.md` | Exports; one paragraph |
| `euc_population` `tests/road_users.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs` | Below |
| other tests that build a `TrafficCar` | `width_m: 1.8` |
| `euc_client` `examples/traffic.rs` | Key 4: a person walks across a street and back; a car stands in another |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write` |

**API.**

```rust
// euc_vehicles
/// How fast a vehicle's chassis moves. None for what is not a vehicle.
pub fn vehicle_velocity(world: &World, vehicle: Entity) -> Option<Vec3>;

// euc_population
/// Something in the streets that traffic must not drive into: a box on the ground that moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadUser {
    /// Its middle, or its feet.
    pub pos: WorldPos,
    /// From its middle to its front, and to its side.
    pub ahead: Vec3,
    pub aside: Vec3,
    pub velocity_mps: Vec3,
}

impl RoadUser {
    /// Somebody on foot: 0.6 m wide and deep.
    pub fn person(pos: WorldPos, velocity_mps: Vec3) -> Self;
}

/// Those that are no vehicles: people, animals, a barrier. The game writes them before each tick; vehicles are found
/// without it. A resource, and the world need not have it.
#[derive(Clone, Debug, Default)]
pub struct RoadUsers(pub Vec<RoadUser>);

pub struct TrafficCar { /* as before */ pub width_m: f32 /* 0.5 to 3 m */ }

impl TrafficFlow {
    /// What is in the streets beside the cars, from now until the next call. Leaves out what is not a number.
    pub fn set_road_users(&mut self, users: &[RoadUser]);
    /// The cars that stand because a road user is in their way, and for how many seconds: for a horn. Ascending.
    pub fn blocked(&self) -> impl Iterator<Item = (AgentId, f32)> + '_;
}

pub struct TrafficStats { /* as before */ pub blocked: u32 }
```

**Steps.**

1. **The box.** Move `Footprint` to `src/road_users.rs`, and let `Others` use it. `SAME_ROAD_M` (3 m) goes with it.
2. **In the way of a piece of road.** For a straight piece from `a` to `b` with direction `d` along the ground, and a
   strip of half width `w`:
   - along and across are the box's middle from `a`, in the frame of `d`; its half sizes there are the sums of
     `|ahead · d| + |aside · d|`, and the same across, as `reaches_into` has them;
   - it is not in the way if it is 3 m or more above or below the road there;
   - stretch it across by the part of its velocity across `d` times 1 s, on the side it moves to;
   - it is in the way if the stretched box reaches into the strip, its far end is past `a` and its near end before `b`.
     The gap is its near end, not below 0. Its speed is `velocity · d`, not below 0.

   `w` is half the car's width and 0.3 m. Use `det` or plain arithmetic only. Unit tests here.
3. **In the way of a car.** Keep the users sorted by `x`. For each car, take those within its look of its front by
   plain distance, found by `x` first; with none there is nothing more to do. The look is twice `wants_m` to a
   standing car. Then walk the way from the front: the lane from `s_m` on, each connector ahead (points 2 m apart at
   most) and its lane, until the look is used up or a straight piece has a user in the way: the nearest on that piece
   is the one. For a car that changes lanes also walk its old lane, while `old_lane()` says that it still follows
   there. Keep the nearest as `{ gap_m, mps }`, once a tick, after `let_in` and before `decide_entries`.

   Write the walk along a lane as one function of a lane, a place on it, a half width and a length: steps 5, 6 and 7
   use it too.
4. **Following.** In `next_speed`: `a` is also at most `follow_mps2(gap_m, mps, CAR_COMFORT_MPS2)`. Nothing else there
   changes. A car never brakes harder than its 8 m/s², so somebody who jumps out is still hit.
5. **At a line.** In `decide_entries`, a car that is not in and has a user in its way with `gap_m + stopping_m(mps) <
   to_join_m + needs_m` is held there: `Hold::Blocked`, asked right after the signal. It makes no claim, and those
   behind it at the line are held as for any hold. If the user is past the line, 2 s of standing draw another way, as
   for `Hold::Room`; if it is before the line, do not draw again. In `fits`, the room also ends at a user on the lane
   or the pieces it runs on into: its near end and `stopping_m` of its speed.
6. **Changing lanes.** `ahead_on` is used for gap and speed only: let its callers take the nearer of the car and the
   user there, so that `gain`, `gap_beside` and `has_way_out` weigh both. `may_begin` also asks for the new lane:
   - ahead: as for a car ahead;
   - beside and behind: take the lane's direction where the car would be and look straight back, 60 m from its back. The
     nearest user with its front behind the car's front must leave `min_gap_m` and must not need more road to stop than
     the gap and the car's own `stopping_m`. One that reaches beside the car refuses the change.
7. **Coming.** `insert` refuses a place with `NoRoom` by the same two questions. `come_on` gives the width from
   `half_extents_m[0]`.
8. **Standing.** A car slower than 0.1 m/s with a user no further than `min_gap_m + CREEP_M` counts its seconds;
   another one is set to 0. `blocked()` and `TrafficStats::blocked` read that. Add the seconds to `state_hash` only
   where they are above 0, so that a town without road users keeps its hash.
9. **Finding them.** In `TrafficVehicles::step`, after `let_go` and before the flow's step: every `Vehicle` with a pose
   and a model, but not one whose entity is a live car of `runs`, nor a body `ParkedCars` has. Then those of
   `RoadUsers`. Reuse the buffer and the query.
10. **The bench**, the spec's row, `budgets-sync --write`, the example, the guide.

**Tests.** In `tests/road_users.rs` unless said. "Touch" is the overlap of the boxes, from the vehicles' transforms.

| Test | Shows | Control |
|---|---|---|
| `a_car_stops_for_a_person` | At 8, 14 and 25 m/s, a person stands in the lane 120 m on: the car stands 1 to 4 m before them, and never brakes harder than 4 m/s². They leave, and it drives on. | Without `RoadUsers` it drives over them. |
| `somebody_who_crosses` | One walks across at 1.4 m/s, 3 s before the car would be there: no touch, and the car goes on once they are off its strip. One who walks along the kerb 1 m outside the strip slows nobody. | *By hand*: stretch by 0 s, and the car begins to brake later. Print both ticks. |
| `it_follows_a_slow_player` | A `Vehicle` driven at 5 m/s ahead: the car follows at the model's distance for a minute, no touch. | |
| `one_close_behind_does_not_stop_it` | A vehicle 3 m behind a car at 14 m/s, and one that comes the other way through a bend: the car's speed is the same, bit for bit, as without. | *By hand*: stretch along the way too. |
| `a_player_across_the_road` | A vehicle stands across two lanes: cars both ways stop, no touch, `blocked` counts those in front only, and the seconds grow. | |
| `round_one_that_stands` | Two lanes one way, a vehicle stands in one: of 20 cars that come, 15 at least pass in five minutes, no touch. | One lane: none passes. |
| `no_change_into_a_player` | A player's car beside, just behind, and coming up fast on the other lane: no change begins that makes it brake harder than 3 m/s². | *By hand*: leave out the question behind. |
| `a_blocked_street_leaves_the_crossing_free` | A vehicle stands 3 m behind a junction in one street: nobody stands inside, the other streets pass as many cars as without within 20 %, and those bound there draw another way. | *By hand*: leave out step 5. |
| `one_in_the_middle_of_a_junction` | A vehicle stands in it for two minutes with 40 cars about, then goes: no touch, and a minute later every car has moved. With lights, without, and with every arm green. | |
| `a_pushed_parked_car` | One of `ParkedCars` pushed 2 m into the lane: cars stop. The ones still in their spots slow nobody: speeds are the same, bit for bit, as with an empty kerb. | |
| `a_car_the_game_took` | Taken in a street and left standing: those behind stop. Despawned: they go on. | |
| `nobody_comes_into_one` | Vehicles and people on hidden places of the lanes, `TrafficDensity` fills the town: no new car touches one, or makes a moving one brake harder than 3 m/s². | *By hand*: leave out step 7. |
| `over_and_under` | One on a bridge 5 m above the lane, and one with a place that is not a number, change nothing. | |
| `ten_minutes_with_a_wanderer` | 150 cars on 16 junctions; a player's car goes round at 10 m/s and stops now and then, 30 people cross at any place and wait at the kerb if a car is nearer than its road to stop and 5 m. No car drives into one that it could have stopped for at 6 m/s². No car stands more than three minutes with nobody in its way and no light against it. | The same without step 4 touches. |
| `the_same_town_without_them` | With no road users, `state_hash` after ten minutes is what it was before this package (write the number from `trees` into the test's comment, not into a golden). Two runs with them, at 0 and 3 workers, are the same. | |
| `tests/traffic_alloc.rs` | A warm tick with 64 road users allocates nothing. | |

In `ten_minutes_with_a_wanderer` the test itself says who could have stopped: at the tick a user came into a car's
strip, `v² / 12 + 0.5 m` was less than the gap. Count the others and print them.

**Bench.** `bench_road_users` in `tests/bench.rs`: the town of `bench_minimal_traffic` with 150 cars, and 64 road users
in its streets: 8 that drive in the lanes, 16 that cross, 40 on the pavement. Time `set_road_users` and the flow's step
together, less the step of a clone without them. Target 0.1 ms, limit 0.2 ms (estimate: 0.03 to 0.08). Print the
worst tick, and beside it what finding the vehicles costs with 50 parked bodies. `bench_minimal_traffic` and
`bench_traffic_vehicles` must stay within 5 % of the same machine's numbers from before.

**Settings.** None. The second, the 0.3 m and the 60 m are constants beside the code. **Goldens.** None.

**Limits to write down.**

- Cars have no body until POP-28. They stop for the player, but one who walks or drives into them passes through.
- They give way to nobody who is not in their way yet: at a junction a player is not a car with a claim. They see one
  who crosses a second before.
- A street of one lane stays shut behind something that stands in it. Nobody turns round or drives over the kerb.
- A car that has closed up to 15 m cannot go round any more (POP-15), so the first ones behind the player wait.
- Behind a car that changes lanes, a road user in a bend is looked for along a straight line.
- Somebody who jumps out nearer than the car can stop at 8 m/s² is hit.
- A long vehicle across the road counts as a little longer than it is, up to half its width.

**Not in it.** Bodies (POP-28). Swerving, fleeing, anger, a horn's sound: the game has `blocked()`. Giving way to the
player at junctions, and zebra crossings (with POP-06 and POP-21). Emergency vehicles (POP-07). Live pedestrians of
population as road users: POP-06 adds them. Online: the server sees its players' vehicles by itself, and the game writes
its pawns; nothing else changes there.

**Done when.** The tests pass and every control by hand fails as told; the bench is under its target; the other two are
within 5 %; the usual gate passes with `check-server`, `check-code-pins`, `check-feature-tests` and `check-plan`.

**Review.** The Decision Maker, with eight pictures a second apart of key 4's view, from a street corner. Look for: a
car that stands before the person with a gap, the next one behind it, and both gone on afterwards.

---

### POP-28 Cars near the player are solid

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-27 | todo |

**Scope.** Outline, filed by `reviews/next5-ruling.md`; expand before starting. A traffic car near a source gets a
kinematic body that goes where its path says, so a person, a shot and the player's car stop at it. The flow still moves
it. To settle:
- *Who makes the body*: vehicles, for population has no edge to physics. VEH-D1 says one chassis body; `vehicles.lod`
  owns who has one. How near, how many, and that one comes or goes only where nothing stands in it.
- *A crash.* A kinematic body pushes as hard as it likes. Above some strike it becomes a Reduced vehicle with its speed
  and brakes on, leaves the flow as one the game took, and POP-27 stops the others behind it. Who clears it away.
- *Somebody between a car and a wall*, on its roof, or lying before it. What the car does to a person it hits.
- *Online*: clients give these cars bodies already and the server does not. With this the two agree; measure it.
- The cost of 150 with 30 near.

## Changes elsewhere, with POP-27

- **Build spec, POP-14.** Depends on becomes "POP-27, POP-28, BEH-12". Its scope loses "and the flow sees them, the
  player's car and people on the road as cars in front" and "Until then a player drives through traffic", and gains:
  "What is left: cars that leave their line, to swerve, to drive on after a crash, to chase. Split the driver task out
  of BEH-12 first."
- **Build spec, limits.** Where a limit of POP-15, POP-16, POP-17 or POP-22 says that traffic does not see the player, a
  car the game took or a pushed parked car, point to POP-27. Limits about bodies point to POP-28. "Where the code
  stands": add POP-27.
- **Module spec, "Implementation status".** A paragraph after POP-17's with what was built and measured, and the limits
  above. In "Traffic", one sentence: "Whatever is not a car of the flow is a road user: a box that moves, which each car
  looks for along its own way." In "Still to do": POP-28 before POP-14.
- **Module spec, Performance budgets.** New row: "Cars that see 64 road users, 150 vehicles" | ≤ 0.1 ms | — |
  0.2 ms | `bench_road_users` |.
- **Module spec, Design decisions.** The next free number: "The flow sees road users as boxes, by itself" | "It holds
  each car's place and speed already; what crosses has no lane" | "Wait for behaviour's driver task; project
  everything onto lanes".
- **Module spec, Integration points, vehicles.** Add `vehicle_velocity`.
- **`docs/guide/traffic.md`.** New section "The player and other people in the street", after "Lanes": vehicles count
  by themselves; write everybody on foot to `RoadUsers` each tick, before population's; leave out who sits in a
  vehicle; the velocity is what makes a car brake for one who crosses; `blocked()` for a horn; clear a street of what
  stands in it, for cars wait for ever. In "What is not built yet", "They see neither the player nor people" goes, and
  so does the parked car in the road; bodies point to POP-28.
- **`progress.md`**, row 31, the "To do" line (POP-28 for POP-14's place in P4) and the count of packages.
- **Navigation build spec**, NAV-17's note: unchanged; it waits for cars that steer.

## Approvals

- **`verify/baselines/reference/euc_population.json`**: one new entry, `bench_road_users`, target 0.0001 s, limit
  0.0002 s, written by `budgets-sync --write` from the spec's row. Nothing else in the file changes.
- **A new field in `TrafficCar`**, `width_m`. It breaks callers that build one by hand; `TrafficVehicles` users see
nothing.
- **Size M.** If it grows past that, cut the example first, then the question behind in step 6 together with changes
  into a lane that has a road user within 60 m behind: refuse those outright, and say so in the limits.
- **Not approved**: an edge to physics or gameplay, `engine/layers.ron`, `goldens`, a setting, a new crate. If one turns
  out to be needed, stop and ask.
- If a test's limit does not hold, send me the number. Do not widen it.

## Where it can go wrong

- **A junction that locks.** The rule that keeps the flow from locking is that a car waits only for cars that crossed
  before it. A road user adds a wait for something outside the flow, so no ring can close through it. But a car held
  before its line must not hold a claim. `one_in_the_middle_of_a_junction` is there for that; look at it first.
- **Cars that shy.** If cars brake for people on the pavement, the stretch or the strip is too wide. Tell me before you
  change either.
- **Its own car.** A car the game has just taken is still in `runs` until `let_go`. Gather after it, or the car stops
  for itself.

## Not checked

I ran nothing and modelled nothing. The bench's estimate, the 15 of 20 cars, the 20 % and the three minutes are my
judgement. I read that physics has kinematic bodies, not how a vehicle would take one: that is POP-28's to find out.
