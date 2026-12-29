# The next package: POP-28, cars near the player are solid, and POP-29, crashes (2026-12-29)

Decision Maker (delegated by the project owner). Read: `c12d8639` on `trees`, with POP-27 staged on it. Nothing was
built or run. "Estimate" marks what I worked out and did not measure.

**Ruling: it is too large for one M, so it is two. POP-28 comes first: a traffic car within 80 m of a source has a
kinematic body that its path moves. People, shots, loose things and the player's car stop at it, on the server as on
the clients. POP-29 follows at once: just before a strike that would change its speed by 1 m/s or more, the car
becomes a real one with its speed, leaves the traffic with its brakes on, and is cleared away a minute later when
nobody looks. Do not announce solid traffic to game builders between the two. After them: POP-23, as planned. Two
baseline entries are approved, one for each. No crate edge, setting, golden, file format or new crate.**

## Your questions, in short

| Question | Answer |
|---|---|
| Moved along the path, or simulated | Moved. The flow keeps every car's place, and a simulated car would need the driver task that POP-14 waits for. It is simulated only from the tick of a crash on (POP-29) |
| How many, how near, what cost | 80 m, given up at 96 m, 64 round all sources, two a tick, nearest first: as for parked cars. Target 0.2 ms for about 32, limit 0.4 (estimate: 0.1 to 0.25) |
| The player's car hits one | Gently: it is a wall. Harder: both are simulated from that tick, the struck one leaves the traffic for good and is a road user, so the others stop behind it (POP-29) |
| Who clears wrecks | Population. A minute after the crash the wreck goes as soon as no source sees either end and it is 25 m off |
| Who stands on one | The car drives away from under them. Nobody is carried |
| Who is pushed by one | They are moved out of its way at its speed and not hurt. Pushed against a wall, they stay on their side of it. What a hit does is the game's |
| Must the flow see a body knocked off its path | It cannot be: a kinematic body goes where it is told. From a crash on, the flow sees a road user, as it does now |
| Can a body pop in view | The car does not: its entity, mesh and place stay. But the drawing would jump by up to a tick's way, 0.23 m at 14 m/s: see D4. Tiers have nothing to do with bodies, and despawning stays unseen |
| Online | The server gets the bodies that clients already have. Within 80 m the two agree. Beyond, a shot still passes through on the server only |

## What is there

| There | Where |
|---|---|
| A vehicle with a kinematic chassis that goes where its `WorldTransform` does, for clients | `ExternalVehicle::Followed`, `VehicleModel::followed_body` |
| Everything the chassis system needs to change a body, with the vehicle's own velocity | `plugin.rs`: `Change::Body`, `NewBodies` |
| A path's vehicle is moved before `physics.pose_colliders` | `vehicles.follow` |
| Physics moves a kinematic body to its new place during the step, and pushes what is dynamic | `ecs.rs` `update_link`, `set_kinematic_target` |
| A person is put out of a kinematic body before they move, and stays out of walls | `depenetrate`: its second pass; `CharacterMovement::pushed_by_mover` |
| Shots at networked vehicles with a collider are rewound | `gameplay_net.hit_hulls` |
| Bodies near the sources, with a cap and a band | `parked_cars.rs`: `bodies_come`, `bodies_go` |

| Not there | What follows |
|---|---|
| A body on a Kinematic vehicle. `vehicles.chassis` takes it away on every tick, and `Followed` needs another fidelity, which `vehicles.follow` does not move | D1 |
| Drawing between ticks for a vehicle on a path. It is tracked only once it has a `RigidBody` | D4 |
| Any contact between a kinematic body and a person, a wall or another kinematic body, and any event for it | No cost, and no event to tell a game about a person who was hit |
| A crash with two weights. A kinematic body weighs without end: a player's car stops dead, and gets about twice the damage of a crash between equals | POP-29 |

## Decisions

**D1. The body is the vehicle crate's; who has one is population's.** VEH-D1 holds: one chassis body, made by
`vehicles.chassis`. A Kinematic vehicle may now carry a mark that asks for it. `vehicles.lod` stays out of it: it
would make the car Reduced, and then nobody drives it. Population gets two functions and needs no edge to physics.

**D2. A body comes only where nothing that moves stands.** The question is asked with the chassis' own shape. What is
static does not count: a kinematic body never touches it, and a bump under the bumper must not keep a car a ghost. One
that is refused asks again after half a second. A body goes without a question, for nobody is near.

**D3. The flow does not know about bodies.** The same town with and without them gives the same `state_hash`. That is
the test which keeps this package small.

**D4. Every vehicle on a path is drawn between ticks from its first tick.** Today a path's car is drawn where the last
tick left it, and a car with a body up to a tick behind that. A body that comes would make the car hesitate for a
frame. If all are tracked from the start nothing changes when the body does, and far cars run smoothly on a fast
display too.

**D5. A crash is seen one tick ahead, not mended afterwards (POP-29).** Population runs before the world's schedule
and has both boxes and both velocities. If they will meet within two ticks and the strike is hard enough, the car gets
its dynamic body in this tick, and physics solves an ordinary crash between two cars. Mending after the event would
have to give back an impulse, undo damage, and undo what a client saw.

**D6. How hard is hard enough: by the traffic car's own change of speed, 1 m/s.** That is closing speed times the
other's share of the two masses. Between equal cars it is 2 m/s of closing speed. A motorbike that bumps a lorry
leaves the lorry on its way, and there a kinematic body is nearly right.

---

### POP-28 Cars near the player are solid

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-27 | todo |

**Goal.** Nobody walks, drives or shoots through a traffic car near a player, on the server as on the clients. The
traffic itself runs as before, to the bit, and nothing is seen to change when a body comes or goes.

**Read first.** `reviews/next6-ruling.md`. In `euc_vehicles`: `src/plugin.rs` (`ChassisSystem`), `src/follow.rs`
(`FollowSystem::step`), `src/lod.rs` (`stand`), `src/external.rs`. In `euc_population`: `src/traffic_vehicles.rs`
(`step`, `let_go`), `src/parked_cars.rs` (`bodies_come`, `Round`). In `euc_physics`: the head of `src/tick_interp.rs`.

**Change.**

| File | What |
|---|---|
| `euc_vehicles` `src/path_body.rs` (new), `src/lib.rs` | The mark and three functions |
| `euc_vehicles` `src/plugin.rs` | Registers the mark; `ChassisSystem` gives such a vehicle its followed body |
| `euc_vehicles` `src/follow.rs` | Tracks a vehicle for drawing when it is first put on its path (D4) |
| `euc_population` `src/traffic_vehicles.rs` | Who has a body: step 4 |
| `euc_population` `src/parked_cars.rs` | `BODY_M`, `BODY_GOES_M`, `NEARER_M`, `ground_m` become `pub(crate)`, for one set of numbers |
| `euc_population` `src/plugin.rs`, `AGENT.md` | Hands the sources over; one paragraph |
| Tests: `euc_vehicles` `tests/path_body.rs` (new); `euc_population` `tests/traffic_bodies.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs`; `euc_gameplay_net` `tests/vehicle_world.rs`, `tests/vehicle_shots.rs` | Below |
| `euc_client` `examples/traffic.rs` | Key 5: a street corner with loose crates and a person who does not look; a car with a body has another tint |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write` |

`euc_gameplay_net` changes in its tests only. As I read them its sources need nothing; if you find that they do, stop
and tell me.

**API.**

```rust
// euc_vehicles
/// Gives a Kinematic vehicle a chassis body that goes where its path takes it, from this tick on. What is dynamic is
/// pushed by it, and it is pushed by nothing. Call it before [`VehicleSet::PREPARE`]. Refuses one that is not
/// Kinematic, that a network moves, or whose model is not loaded, and a place where something that moves stands.
/// Nothing happens to one that has it already.
pub fn give_path_body(world: &mut World, vehicle: Entity) -> Result<(), VehicleError>;
/// Takes it away again.
pub fn take_path_body(world: &mut World, vehicle: Entity);
pub fn has_path_body(world: &World, vehicle: Entity) -> bool;

// euc_population
impl TrafficVehicles {
    /// The most cars with a body, round all sources together: 64 unless you say otherwise. 0 for none.
    pub max_bodies: u32;   // a public field
    /// How many have one now.
    pub fn bodies(&self) -> u32;
}
```

**Steps.**

1. **The mark.** `PathBody`, a private component without fields, registered with `register_reflected` like the others,
   so that a saved or copied world keeps it. `give_path_body` asks for room as `stand` does, with the kept or the
   model's collider at the vehicle's `WorldTransform`, and drops the hits whose body is `BodyKind::Static`, sensors,
   and its own. Its refusal is `VehicleError::CannotPlace` with a reason.
2. **The chassis system.** Read the mark in the same query. A Kinematic vehicle with it and with a loaded model gets
   `followed_body()`, its collider and no `Wheels`; without it, `NoBody` as now. "Followed" is now asked in two
   places, for `new_rigid` and again in `Change::Body`: make it one function of both, or the second gives the wrong
   body. Such a body must not be in `started`. On a vehicle of another fidelity the mark says nothing.
3. **Drawing.** Where `FollowSystem::step` inserts `Follow`, after it wrote the new `WorldTransform`: if the world has
   a `TickAlpha`, `PreviousTransform::track`. Not before that write, or the first frame is drawn from where the car
   was spawned. A server has no `TickAlpha` and does nothing.
4. **Who has one.** `let_go` takes the mark off whatever it lets go of. At the end of `TrafficVehicles::step`, from
   the places of the sources as `ParkedCars` takes them, and each car's `MemberPose`, with the buffers reused:
   - one further than 96 m loses its body;
   - of those within 80 m without one, the two nearest ask for it. At the cap, the furthest gives way to one that is
     16 m nearer, and only once the new one was not refused;
   - one that is refused waits half a second, kept in its `Run`, so that it does not stand in the way of others;
   - without sources nobody comes. Without lanes the bodies stay as they are, and the cars stand.
5. **The bench**, the spec's row, `budgets-sync --write`, the example, the guide.

**Tests.** "Overlap" is how far a capsule or a box reaches into the car's box, from the transforms after the tick.

| Test | Shows | Control |
|---|---|---|
| **`euc_vehicles` `tests/path_body.rs`** | | |
| `a_body_goes_with_its_path` | Straight, round a bend of 8 m and up a slope at 14 m/s: after each tick the body is where the vehicle is, within 1 mm. The vehicle is where one without a body is, within 1 mm. `Velocity` is the same within 0.01 m/s. | *By hand*: a dynamic body in `Change::Body`. |
| `it_comes_and_goes` | Given and taken 20 times on the way: one body or none, never two, no `Wheels`, and the material and layer that a game set on the collider are still there. | |
| `not_into_somebody` | Refused with a person's capsule or a crate inside, granted once they are out, and granted on a kerb and on a ramp. | *By hand*: count static hits too, and the kerb refuses. |
| `a_crate_in_the_road` | A crate of 20 kg and 0.5 m before a car at 14 m/s: it is thrown ahead, always finite, never faster than 28 m/s. A crate that ends up under the car, and a player's car between a lorry at 3 m/s and a wall: finite, never faster than 10 m/s. The path's vehicle is, bit for bit, where it is without them. | |
| `it_can_become_a_real_one` | Made `Reduced`, path removed, at 14 m/s: the next tick it has a dynamic body at 14 m/s within 0.2 and its place within 5 cm. | |
| `drawn_as_before` | With a `TickRecorder` and three frames a tick at 14 m/s: from frame to frame the drawn car goes 7.8 cm, within 1 cm, while the body comes and goes. | *By hand*: leave out step 3. It must stand still for a tick. |
| **`euc_population` `tests/traffic_bodies.rs`** | | |
| `the_flow_does_not_notice` | 150 cars, ten minutes, one source that drives about, `max_bodies` 64 and 0: `state_hash` the same on every tick, every vehicle within 1 mm. The same at 0 and 3 workers, to the bit. | |
| `those_near_have_one` | On every tick: nobody beyond 96 m has one, nobody within 80 m has gone without for more than 2 s, not more than `max_bodies`. With `max_bodies` 8, once the source has stood for 10 s they are the nearest eight, up to 16 m. | |
| `a_person_is_pushed_not_passed` | Somebody who stands in the lane and is not in `RoadUsers`, at 8 and 14 m/s: after their own move they never overlap by more than 2 cm and go ahead at the car's speed. Print the same at 20 and 25 m/s. | `max_bodies` 0: the car goes through them. |
| `beside_a_wall` | A wall 0.4 m from the car's side, somebody of 0.7 m between, cars at 14 m/s: never behind the wall, never pushed into it by more than 2 cm at the end of a tick, and once the cars are gone they walk 1 m away. | |
| `on_the_roof` | Put on the roof of a car that stands at a light: they stand there; it drives off, they come down behind it, and the next car stops for them (they are in `RoadUsers`). | |
| `the_parked_cars_stay_parked` | Cars and lorries, parked cars on both sides, ten minutes: `ParkedStats::gone` is 0. | |
| `the_game_takes_one_with_a_body` | By each of the three ways in the guide: no mark, no kinematic body, one dynamic body or none, and the car behind stops. | |
| `tests/traffic_alloc.rs` | A warm tick in which nobody comes or goes allocates nothing. | |
| **`euc_gameplay_net`** | | |
| `vehicle_world.rs`: `a_driver_stops_at_a_car_of_the_traffic` | At 50 ms, a player drives at 5 m/s against a networked car that stands on its path with a body, and holds the throttle for 3 s: both sides have it stopped, no overlap over 5 cm, not more than 3 corrections over 5 cm after the first half second. | The same without the body: corrections go on for as long as they push. Print both counts. |
| `vehicle_shots.rs`: `a_shot_stops_at_a_car_of_the_traffic` | A networked car on its path passes at 14 m/s before a target: the server and the shooter agree that the car was hit, at 0 and 100 ms. | Without the body the server hits the target. |

If the harness has pawns on foot beside vehicles (`common/rides.rs`), do the first of the two with somebody who walks
as well.

**Bench.** `bench_traffic_bodies` in `tests/bench.rs`: the town of `bench_traffic_vehicles` twice, side by side, with
`max_bodies` 64 and with 0, the source where about 32 cars have a body. Time population's tick and the world's
schedule together, and record the difference. Target 0.2 ms, limit 0.4 ms (estimate: 0.1 to 0.25; 50 sleeping parked
bodies cost 0.17). Print the number of bodies, the cost of one, and the worst tick. `bench_traffic_vehicles` stays
within 5 % of **0.117 ms**, not of 0.110, and `bench_parked_cars` and `bench_road_users` within 5 % of the same
machine's numbers from before. `bench_car_kinematic` stays under its target.

**Settings.** None. **Goldens.** None.

**Limits to write down.**

- A car on its path cannot be pushed, and pushes as hard as it takes. Until POP-29 a player's car stops dead at it,
  and is thrown by one that drives into it.
- Nobody is hurt by it. `CharacterMovement::pushed_by_mover` says that something moved into a pawn; which car, and how
  fast, the game asks.
- Faster than about 23 m/s a car drives into somebody faster than they can be put out of it (0.39 m a tick), and may
  leave them behind or beside it.
- Somebody on the roof is not carried, nor is a car on a lorry's bed.
- Beyond 80 m cars have no body on the server. A shot from further off passes through there, though the shooter's own
  client shows a hit.
- Somebody who is no source, more than 80 m from everybody who is, passes through as before.
- A car whose place is taken when its body should come stays a ghost until the place is free.

**Not in it.** Crashes, wrecks and damaged cars (POP-29). Swerving, driving on after a crash, chasing (POP-14). Damage
to people: the game's. A body on parked cars further off. Being carried on a roof.

**Done when.** The tests pass and every control by hand fails as told; the bench is under its target and the others
hold; the usual gate passes with `check-server`, `check-code-pins`, `check-feature-tests` and `check-plan`.

**Review.** The Decision Maker, with eight pictures half a second apart of key 5's view. Look for: tinted cars near
the camera and plain ones far off; crates before a bumper and none inside a car; the person ahead of or beside the
car, never in it; no car out of its lane.

---

### POP-29 A crash takes a car out of the traffic

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-28 | todo |

**Goal.** A player who drives into a traffic car meets a car, not a wall: both are thrown as their weights say, the
struck one brakes and stands, the traffic treats it as something in the road, and it is gone when the player comes
back.

**Read first.** `reviews/next6-ruling.md`, D5 and D6, and POP-28 as it was built. In `euc_vehicles`: `src/lod.rs`
(`promote`, `stand`), `src/external.rs` (`rolling_wheels`), `DamageEffects::is_crippled`. In `euc_population`:
`src/road_users.rs`, `src/tiers.rs` (`plan_with_traffic`: `leaving`).

**Change.**

| File | What |
|---|---|
| `euc_vehicles` `src/path_body.rs`, `src/lib.rs` | `leave_path`, `can_follow_path` |
| `euc_population` `src/crashes.rs` (new, private) | Whether two boxes meet, how fast, and how hard. Pure functions with unit tests |
| `euc_population` `src/traffic_vehicles.rs` | Finds crashes, keeps the wrecks, says when they leave |
| `euc_population` `src/member.rs`, `src/plugin.rs` | The hook `crashed` |
| Tests: `tests/crashes.rs` (new), `tests/traffic_alloc.rs`, `tests/bench.rs`; `euc_vehicles` `tests/path_body.rs`; `euc_gameplay_net` `tests/vehicle_world.rs` | Below |
| `euc_client` `examples/traffic.rs` | Key 6: a car that is driven into a queue |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write` |

**API.**

```rust
// euc_vehicles
/// Lets a vehicle go from its path: Reduced, with a dynamic body that goes on as it went, its wheels rolling and
/// `input` in place of whatever it had. Call it before [`VehicleSet::PREPARE`]. Refuses one that is not Kinematic or
/// that a network moves, and one without ground under a wheel; then nothing has changed.
pub fn leave_path(world: &mut World, vehicle: Entity, input: VehicleInput) -> Result<(), VehicleError>;
/// Whether it is whole enough to follow a path: not with a burst tyre, a lost wheel or a dead engine, nor exploded.
pub fn can_follow_path(world: &World, vehicle: Entity) -> bool;

// euc_population
pub trait MemberHooks {
    /// A car of the traffic was struck, or is too damaged to drive on. It has its body, brakes, and is traffic no more.
    /// Population takes it away when it has stood for a while and nobody looks. Remove its [`PopulationMember`] to
    /// keep it.
    fn crashed(&self, world: &mut World, entity: Entity, member: &PopulationMember) { /* nothing */ }
}
```

**Steps.**

1. **`leave_path`.** As `promote` does without its easing: `stand` without the question for room (the other car is
   there), wheels from `Wheels::rolling`, `Reduced`, the path and the mark removed, `Velocity` kept, the input written
   whole. `vehicles.chassis` does the rest in the same tick.
2. **Who can strike.** In `find_road_users`, beside the box of each vehicle: whether it is a dynamic one (not
   Kinematic), and its mass. A parked car still in its spot is none, or a lorry that brushes one with its tail would
   count as struck.
3. **Whether.** Between `let_go` and the flow's step, for each car with a body and each striker whose middle is within
   20 m and 3 m of height, in id order (a striker may hit two cars):
   - both boxes on the ground, as POP-27 has them, at the end of this tick and of the next, by their velocities, each
     5 cm wider all round. No overlap at either: nothing;
   - the normal is the box axis, of the four, that has them furthest apart now, or overlaps least;
   - closing is the relative velocity along it. The car's own change of speed is `closing · m_other / (m_own +
     m_other)`. From 1 m/s (`CRASH_MPS`) on, it is a crash: `leave_path` with the brake full on and nothing else,
     `forget` the car, and count it among this tick's road users. If `leave_path` refuses, the car stays as it is.
4. **Too damaged.** On one tick in 30 for each car with a body: one that `can_follow_path` denies leaves in the same
   way. A game that breaks a car further off takes it, as now.
5. **Wrecks.** Keep each wreck's id and the tick of its crash. Each tick, while its entity has `PopulationMember` and
   no path: `MemberPose` follows `vehicle_pose`, and its tail is kept. After 60 s (`WRECK_S`) it is in `leaving()`, so
   it goes under the rule for a car at the end of its road: both ends unseen and `min_spawn_m` off. Its record goes on
   as if the car had been driven away; one that population made goes for good. If the game removes `PopulationMember`,
   or puts the vehicle on a path, population forgets it.
6. **The hook.** `step` has no hooks: it lists who crashed, and the plugin calls `crashed` after it, before the
   members are planned.

**Tests.** In `tests/crashes.rs` unless said.

| Test | Shows | Control |
|---|---|---|
| `two_equal_cars` | A player's hatchback at 14 m/s into the back of a standing one, head on into one at 8 m/s, and into a side: 0.1 s later the momentum of both is within 15 % of before, the struck car moves away from the blow, and the damage of the two is within a factor of 2. Boxes never overlap by more than 20 cm. | *By hand*: `CRASH_MPS` 1000. The player stands dead, the other has not moved. |
| `a_nudge_is_a_wall` | At 1.5 m/s into a hatchback, and a motorbike of 200 kg at 5 m/s into a lorry: nothing leaves the traffic. At 2.5 m/s it does. | |
| `a_near_miss_is_none` | A player passes 100 cars at 20 m/s, 0.3 m from their sides, in both directions: none leaves the traffic. | *By hand*: look 15 ticks ahead with a box 0.5 m wider. |
| `the_others_stop_behind_it` | A crash in a full street: those behind stop without touching, `blocked()` counts them, and where there is a second lane they go round. | |
| `one_after_another` | A player at 30 m/s into the last of a queue of five: each that is struck leaves in its turn, every number is finite, none is faster than 30 m/s. | |
| `a_wreck_goes_unseen` | It is there for as long as a source looks, however long; there for 60 s though nobody looks; then gone, both ends unseen and 25 m off, and the street flows. Its record is there again and gets a new car later. | *By hand*: leave out the tail. A lorry goes in view. |
| `a_wreck_that_is_taken` | The game removes `PopulationMember` and drives off: population never takes it away. | |
| `a_broken_car_stops` | A tyre burst or an engine killed by `damage_vehicle` on a car with a body: it brakes and stands within half a second plus its road to stop. | |
| `ten_minutes_of_a_bad_driver` | 150 cars, a player at 20 m/s who brakes for nobody, the source follows them: finite, no two boxes of the traffic overlap, never more than 64 bodies on paths, and two minutes after the player left the town every wreck is gone and every car has moved. The same at 0 and 3 workers. | |
| `the_same_town_without_a_crash` | A player who drives as in POP-27's test and strikes nobody: `state_hash` as with POP-28. | |
| `euc_vehicles`: `a_vehicle_leaves_its_path` | At 14 m/s, straight, in a bend and on a slope: the next tick it is within 5 cm of its path's place and within 0.3 m/s of its speed; with full brakes it stands within 15 % of the road that the same car takes when it was Reduced all along. | |
| `vehicle_world.rs`: `a_driver_who_strikes_traffic_agrees_again` | At 50 and 100 ms, 14 m/s into a standing car: a second after the blow the driver's car is within 5 cm of the server's, and stays there. | |
| `tests/traffic_alloc.rs` | A warm tick with 8 strikers among 64 bodies allocates nothing. | |

**Bench.** `bench_crash_watch`: 64 cars with a body, 16 strikers that pass close by; what steps 2 and 3 take in
population's tick. Target 0.01 ms, limit 0.03 ms (estimate: 0.002 to 0.008). Print what a tick with a crash costs.
`bench_traffic_bodies` and `bench_traffic_vehicles` within 5 % of POP-28's.

**Settings.** None. **Goldens.** None.

**Limits to write down.**

- Below the threshold a traffic car is a wall, and a player at its bumper cannot shove it, however long they push.
- A struck car does not drive on. In a street of one lane the others wait behind it until it goes, and it does not go
  while somebody looks or stands near.
- A car is let go up to two ticks before the blow. Once in a long while the two then miss each other by a few
  centimetres, and it brakes and stands for nothing.
- A struck car has no driver to get out. The game puts one there in `crashed`.
- On the driver's client the struck car is a wall until the server's answer comes, as with another player's car
  (VEH-17).
- A blast or a shot that breaks nothing does not move a car. A game that wants it to calls `leave_path` itself, or
  takes the car.

**Not in it.** Steering of any kind (POP-14). Anger, horns, police (POP-07). Damage to people. Broken parts to look at.

**Done when.** As for POP-28.

**Review.** The Decision Maker, with two rows of eight pictures: key 6 at a tenth of a second from the last tick
before the blow, and a second apart from there. Look for: both cars moved by the blow, on their wheels or thrown
believably, not one inside another; the queue behind stopped with gaps.

---

## What stays for POP-14

Cars that leave their line: swerving, going round something in a street of one lane, driving on after a crash or once
they are off their line, fleeing, chasing, and a car that a player gets out of. All of it needs a driver who steers a
simulated car, so the driver task still has to come out of BEH-12 first. POP-29 leaves it one thing ready: the way
from path to body, and it has to add the way back.

Its row becomes "POP-29, BEH-12"; "to drive on after a crash" stays in its scope.

## Changes elsewhere

With POP-28:

- **Build spec.** Both packages in place of the outline. Where a limit of POP-13 or POP-27 says "until POP-28", say
  what is so now. "Where the code stands": add POP-28.
- **Module spec, population.** "Implementation status": a paragraph with what was built and measured, and the limits.
  The POP-13 and POP-27 limits about bodies go. "Traffic": "Within 80 m of a source its vehicle has a kinematic body,
  which the path moves; the flow does not know." Budgets: "Bodies of traffic near the sources, about 32 of 150 cars:
  population and the world's tick" | ≤ 0.2 ms | — | 0.4 ms | `bench_traffic_bodies` |. Design decisions, the next free
  number: "Near traffic cars are kinematic bodies on their paths" | "The flow stays the only one that says where a car
  is; people, shots and cars meet it" | "Simulated cars with a driver each; ghosts". Integration points, vehicles:
  `give_path_body`, `take_path_body`.
- **Module spec, vehicles.** "Fidelity LOD": a Kinematic vehicle may have a kinematic body if somebody asks for it,
  and is drawn between ticks. The sentence that traffic "stay Kinematic until POP-14" gets "with a body near a source
  (POP-28)", and with POP-29 "until something strikes it". The LOD table's "Contact" for Kinematic: "None, or a body
  that only pushes". A design decision after VEH-D7 for the mark: "Asked for by who owns the vehicle" | against:
  "`vehicles.lod` decides, and makes it Reduced".
- **`docs/guide/traffic.md`.** In "What is not built yet" the first point goes. "Online": the server has the bodies
  near its players. The section on people in the street gets what a car does to one who does not get away, and how a
  game finds out: `pushed_by_mover`, then the vehicle next to the pawn and `vehicle_velocity`. `max_bodies` in one
  line. Say there that crashes are not built until POP-29 is.
- **`progress.md`**, row 31 and the count of packages; the vehicles row gets a word.
- **Navigation build spec**, NAV-17: unchanged.

With POP-29: the status, limits and budget row ("Watching 64 bodies for a crash" | ≤ 0.01 ms | — | 0.03 ms |
`bench_crash_watch` |); "Data flow per tick" gets the crash before the flow's step; the guide a section "Crashes" with
the hook, how to keep a wreck, and that a street of one lane stays shut while the player looks. "Take a car" in the
guide mentions that a wreck is taken by removing `PopulationMember`.

## Approvals

- **`verify/baselines/reference/euc_population.json`**: two new entries, written by `budgets-sync --write` from the
  specs' rows: `bench_traffic_bodies` with POP-28 (target 0.0002 s, limit 0.0004 s) and `bench_crash_watch` with
  POP-29 (target 0.00001 s, limit 0.00003 s). Nothing else in the file changes.
- **Tests in `euc_gameplay_net`**: the three named above. Its sources stay as they are, unless you ask.
- **Not approved**: an edge from population to physics or gameplay, `engine/layers.ron`, `goldens`, a setting, a new
  crate, a change in `euc_physics`. If one turns out to be needed, stop and ask.
- **Size.** If POP-28 grows past M, cut the example's crates first, then `max_bodies` as a public field. If POP-29
  does, cut step 4 (broken cars) into a package of its own. The network tests are not to be cut.
- If a test's limit does not hold, send me the number. Do not widen it.

## Where it can go wrong

- **Two bodies, or the wrong one.** `ChassisSystem` asks twice who is followed. `it_comes_and_goes` first.
- **Write-back.** After the step physics may hand a body's place back rounded to its own numbers, and the
  `WorldTransform` is written. The path does not read it, so nothing should drift. `the_flow_does_not_notice` says so;
  if it fails, look here.
- **`let_go`.** It calls a car the game's when its fidelity is not Kinematic. POP-28 must not change that fidelity,
  not even for a tick.
- **Lorries and parked cars.** A lorry's tail cuts the inside of a bend, and now it pushes what stands there. If
  `the_parked_cars_stay_parked` fails, send me the picture and the count before you change anything.
- **What is squeezed.** Something dynamic between a kinematic body and the ground or a wall is the one case that
  physics cannot solve. The limits of 10 and 28 m/s in `a_crate_in_the_road` are my judgement.
- **A crash one tick late.** If the player's car has touched before the car was let go, it has met a wall for a tick.
  `two_equal_cars` shows it in the momentum. Then the look ahead is too short; tell me the numbers.

## Not checked

I ran nothing and modelled nothing. All costs are estimates from the parked cars' 0.17 ms. I read that in-house
physics looks for no contacts between a kinematic body and a person or a wall, and that a person is put out by at most
0.39 m a tick; I did not try either. I did not read how ragdolls behave under a kinematic body, how a sleeping body
wakes when one comes against it, or how the client's own prediction meets a networked car that moves, beyond the tests
of VEH-17. POP-29's text is to be read again against POP-28 as it was built.
