# POP-17, Parked cars: the full text (2026-12-28)

Decision Maker (delegated by the project owner). Read: `c564e403` on `trees`. Nothing in the repository was built or
run. Numbers marked "estimate" are sums of mine, not measurements.

**Ruling: build POP-17 next, from the text below. It depends on nothing that is not built. It is split. Cars that
stand at the kerb are POP-17. Cars that park and leave, and their owners, become POP-25. Parked cars for online
players become POP-26. No new `.mlane` version, no crate edge, no golden, no setting, no new crate. One protected
file: an entry for the new bench.**

## What is there

| There | Where |
|---|---|
| A road may have lanes of kind `Parking`, each with an offset, a width and a way. A game can write them today, by hand or through the agent surface (`"parking"`) | `LaneDesc`, `euc_terrain_cook/src/agent_surface.rs` |
| The road cook cuts them at junctions as it cuts car lanes, and `.mlane` version 1 carries them: kind, width, way, line, road distance | `RoadCellData`, `lane_format.rs`, `LaneKind::Parking` |
| They get no neighbours and no curves in a junction, so no car drives on one or changes into one | `road_group()` is `None`; `link_neighbours`; the lane cook |
| A vehicle that stands sleeps, at Full and at Reduced, for one ray a wheel each tick. 100 of them: 210 to 240 µs for the whole world's tick | VEH-18 |
| A vehicle put on the ground at rest on its springs, or refused if there is no ground or no room | `place_vehicle` |
| The rule for who may come and go unseen, and districts with profiles by hour | `Onlookers::unseen`, `DistrictMap`, `PopulationProfile` |

| Not there | What follows |
|---|---|
| Parking spots as things of their own | Worked out from the lane when it loads (D1) |
| Parking lanes in generated cities: `road_of` makes car lanes and sidewalks only | PROC-32, filed below. Hand-made roads and the tests do not need it |
| A size for all a street's parked cars at once. With blocks of 100 m there are some 2,000 spots within 400 m of a player (estimate) | They cannot all be entities (D2) |
| A list of cars that a client can work out for itself | POP-26 |

## Your five questions

1. **Spots come from parking lanes, and only from them.** Not the kerb side of a car lane, and no second kind of data.
2. **Two things.** Every parked car within 400 m is an entry in a list that a game draws. Those within 80 m of a player
   are real vehicles with bodies, asleep.
3. **Neither a member nor a record.** What stands in a spot follows from the seed, the spot, the district and the hour.
   Only spots whose car went are remembered. A car that is moved or damaged is let go of.
4. **Split.** The first half stands alone, and a player gains most from it.
5. **Nothing parks where there is no parking lane**, and a spot whose car would reach into a driving lane is left out.

## Decisions

**D1. A spot is a piece of a parking lane.** The lane is there, cooked, streamed and saved in version 1 of the format.
Spots are 6 m, counted along the *road's* distance, so a spot has the same number whatever is loaded. Its key is the
lane's key and that number.
*Rejected:* the kerb side of a car lane (the flow does not see parked cars and would drive through them: your
question 5); a list of spots in `.mlane` (a new version and golden, for what follows from the lane); a list a game
gives (a car park is a path with a parking lane).

**D2. A list for the eye, entities near the player.** 1,000 entities within 400 m, with half the spots full, is more
than all the P5 traffic. A cap of 150 would leave one car every 80 m of kerb. A parked car that far off is only a
picture. So population keeps a list and the game draws it, in instances. Within 80 m a car gets an entity: about 40 of
them (estimate). Changing one for the other in plain sight is no pop, because the car stands in the same place: 5 cm
at 80 m is less than a pixel.

**D3. What stands in a spot is worked out, not kept.** From the world's seed and the spot's key come a number from 0
to 1, a model and an appearance seed. There is a car if the number is below the district's share at that hour. So the
same car is back when the player returns, a fuller hour only adds cars, and there is nothing to save.

**D4. The list keeps the rule that nothing pops.** A car is added or taken off only where no source sees it and it is
far enough off, by the rule traffic uses. One that is seen stays, whatever the hour says. A game already gives
`ViewCone` a range of 7/8 of `minimal_m`, so the streets fill in the ring beyond it.

**D5. The entity is at Reduced fidelity and has no `VehicleLod`.** With one, forty sleeping cars near the player would
take most of the 64 places at Full from cars that drive. Asleep, both cost the same. A game that lets somebody drive it
sets `Full` or adds `VehicleLod`, as for any vehicle it takes.

**D6. Moved, damaged or taken: population lets go.** The spot is then empty for 20 minutes, and until it is unseen. The
vehicle stays where it is. If it still has its `ParkedCar`, population removes it once it is unseen and further than
`minimal_m` and the band (480 m) from every source: a player who drives it has it with them. A game that wants to keep
it removes the component. Population learns of a theft from the car itself and needs nothing from gameplay.

**D7. A car the player parked** is the game's own vehicle. Population does not save it. That is POP-08, and the spec's
`parked_player_vehicles` stays there.

**D8. Not `PopulationMember`s.** They have no tiers, no errands and no record, and are not in POP-11's count. A record
with `VirtualFlags::PARKED` still gets no car. POP-25 gives the flag its use.

**D9. The share is a field of the profile**, `parked: DensityCurve`: `base` is the share of spots, `hourly` its hours.
Default 0, so no game changes until it asks. The file's version stays 1, because an old file reads as before. Weekday
and weather do not count: rain does not empty a street. `pop.density_scale` and the district's `density_scale` do.

## Text for `population.md`, replacing the outline of POP-17

### POP-17 Parked cars

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | POP-13, POP-11, VEH-18 | todo |

**Goal.** Streets with parking lanes have cars standing in them, as many as the district wants at the hour. They are
the same cars when the player comes back. Near the player they are real vehicles: they stop a person and a shot, and a
game can let the player drive one off. None stands in the way of traffic, and none appears or goes in view.

**Read first.** `reviews/pop17-ruling.md`. In `euc_population`: `src/plugin.rs`, `src/tiers.rs` (`unseen`),
`src/traffic_density.rs` (`count`, `find_slots`), `src/profile.rs`. In `euc_vehicles`: `src/place.rs`, `src/spawn.rs`,
`src/rest.rs`.

**Change.**

| File | What |
|---|---|
| `euc_vehicles` `src/place.rs`, `src/model.rs`, `src/lib.rs` | `spawn_standing_vehicle`, `vehicle_pose`, `VehicleModel::rest_height_m` |
| `euc_population` `src/parking.rs` (new, private) | Spots of a lane; what stands in one. Pure functions with unit tests |
| `euc_population` `src/parked_cars.rs` (new) | `ParkedCars`, `ParkedCar`: the list, the entities, what went |
| `euc_population` `src/profile.rs` | `parked` |
| `euc_population` `src/member.rs` | Two hooks |
| `euc_population` `src/plugin.rs`, `src/lib.rs`, `AGENT.md` | The step; exports |
| `euc_population` `tests/parked_cars.rs` (new), `tests/parked_alloc.rs` (new), `tests/bench.rs`, `tests/support/roads.rs` | Below |
| `euc_vehicles` `tests/place.rs` | One test |
| `euc_client` `examples/traffic.rs` | Parking lanes in the town, and cars in them |
| `verify/baselines/reference/euc_population.json` (protected) | One entry, by `budgets-sync --write` |
| `docs/guide/traffic.md`, the module spec, root `progress.md` | See "Changes elsewhere" |

**API.**

```rust
// euc_vehicles
/// A new vehicle that stands on its springs on the ground at `at`, or none: refuses what `spawn_vehicle` and
/// `place_vehicle` refuse, and then nothing is left behind. Call it where `place_vehicle` may be called.
pub fn spawn_standing_vehicle(
    world: &mut World, model: AssetId, at: WorldPos, yaw: f32, fidelity: Fidelity,
) -> Result<Entity, VehicleError>;
/// Where a vehicle's chassis is and how it is turned. For crates that do not know physics.
pub fn vehicle_pose(world: &World, vehicle: Entity) -> Option<(WorldPos, Quat)>;
impl VehicleModel {
    /// How far its origin is above level ground when it stands.
    pub fn rest_height_m(&self) -> f32;
}

// euc_population
/// A place to park: a lane of kind `Parking`, and which 6 m of its road.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpotKey { pub lane: LaneKey, pub index: u32 }

/// On the entity of a parked car. While it is there, population may take the car away unseen.
/// Remove it to keep the car.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParkedCar { pub spot: SpotKey, pub archetype: ArchetypeId, pub appearance_seed: u64 }

/// One parked car, near or far. A game draws those with no entity itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownCar {
    pub car: ParkedCar,
    pub vehicle: AssetId,
    /// Of the chassis' origin, as a vehicle's `WorldTransform`.
    pub pos: WorldPos,
    pub rotation: Quat,
    pub entity: Option<Entity>,
}

/// The parked cars round the sources, on the ticks of `population_tick_on_lanes`. A resource. Needs
/// `PopulationTables` and `DistrictMap`; does nothing without them. Traffic is not needed.
#[derive(Clone, Debug)]
pub struct ParkedCars {
    /// The most entities, round all sources together. 64.
    pub max_bodies: u32,
    /* private */
}

impl ParkedCars {
    /// Which vehicle each archetype is. The same seed parks the same cars.
    pub fn new(world_seed: u64, models: BTreeMap<ArchetypeId, AssetId>) -> Self;
    /// Ascending by spot.
    pub fn shown(&self) -> &[ShownCar];
    /// Goes up when `shown` changes.
    pub fn revision(&self) -> u64;
    pub fn stats(&self) -> ParkedStats;
}

/// `without_ground`: cars near enough for a body whose place refused one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParkedStats { pub spots: u32, pub shown: u32, pub bodies: u32, pub without_ground: u32, pub gone: u32 }

pub struct PopulationProfile {
    /* as before, and */
    /// The share of a street's parking spots that are taken, `base` 0 to 1, by the hour.
    #[serde(default = "none_parked")]
    pub parked: DensityCurve,
}

pub trait MemberHooks {
    /* as before, and, each doing nothing by default */
    /// A parked car has its entity, at rest: paint it, make it networked, make it one to get into.
    fn parked(&self, world: &mut World, entity: Entity, car: &ParkedCar) {}
    /// Before population despawns it.
    fn unparked(&self, world: &mut World, entity: Entity, car: &ParkedCar) {}
}
```

**Steps.**

1. **`euc_vehicles`.** `spawn_standing_vehicle` spawns, finds the standing place with `place.rs`'s own code, writes it,
   and gives the entity its `Wheels` as they stand. `Standing::place` only overwrites `Wheels` that are there, and a new
   entity has none yet. On a refusal it despawns. `rest_height_m` is the stance's height.
2. **The spots of a lane** (`parking.rs`). `SPOT_M` 6. Spot `k` is the road from `6k` to `6k + 6` metres, for both ways
   of travel. Map it onto the lane by the share of its road distance, as the lane is longer or shorter in a bend.
   Leave out a spot
   - that is not wholly in this lane (at the edge of a cell one spot is lost);
   - within 5 m of an end of the lane where no parking lane goes on, either end. Where the next cell is not
     loaded, the spot waits: it is made when the lane goes on. It is not taken back when that cell goes;
   - whose real length is under 5.4 m, or where the lane's line leaves the straight between the spot's ends by more
     than 0.2 m;
   - whose strip comes nearer than 0.1 m to the strip of a car, bus, bike, tram or rail lane of *any* road. The strip
     is the lane's line and half its width. For the spot take half the widest car that fits (step 3).

   A lane written as `Both` is two lanes in one place. Use only the one with `reverse: false`.
3. **What stands in a spot.** Seed: `mix64` over the world's seed, a constant of its own and the key (road, lane, way,
   index), then an `Rng` stream for the draws, always in this order: taken, model, place, appearance.
   - *Taken* if the draw is below `parked.at(hour) * district.density_scale * density_scale`, held to 0 to 1. The
     district is the one at the spot's middle.
   - *Model*: by the weights of the profile's `Vehicle` archetypes, of those only that have a model in the table that is
     loaded, up to 0.8 m shorter than the spot and 0.2 m narrower than the lane. None: the spot is empty. One warning
     for each archetype whose model is not loaded.
   - *Place*: up to 0.25 m along and as far across as the lane leaves free, less 0.05 m, so a row does not look ruled.
     Always 0.3 m or more from the spot's ends. It faces the way of the lane, and pitches with it.
4. **When lanes come and go.** Look when `LaneGraph::revision` changes. Make the spots of at most 2 lanes a tick, those
   nearest a source first. A lane that goes takes its spots with it, but a car on the list stays until it may go unseen.
5. **The list.** Each lane has its turn twice a second. For each of its spots:
   - *Comes*: it is taken, not gone (step 7), within `minimal_m` of where a source is or will be
     (`TierSource::places`), and `unseen` at its front and its rear.
   - *Goes*: it is further than `minimal_m * (1 + band)` from all of those, or no longer taken, or its lane went; and
     `unseen` at both ends. One with an entity gives that up first, and only if it is still ours (step 7).

   Two cars of two lanes that would overlap cannot both come: the first by key stays.
6. **The entities.** Every tick, before the list, look at each entity (step 7). Then at most 2 come a tick, nearest
   first: a car on the list within 80 m of where a source is or will be, seen or not. If there are `max_bodies`, it
   takes the place of the furthest that is 16 m further off and still ours. An entity further than 96 m from all of
   them is despawned if it is still ours, seen or not. A car whose place is refused stays on the list without an entity
   and is asked again after 2 s.
7. **Still ours**: alive, has its `ParkedCar`, `Reduced`, whole (`VehicleDamage::is_whole`), and within 0.25 m and 3
   degrees of where it was set down. If not, it is off the list at once and its spot is *gone* for 20 minutes. If it is
   alive and has its `ParkedCar`, keep it apart and despawn it when it is `unseen` at both ends and
   `minimal_m * (1 + band)` from every source. At most 256 are gone at a time; the one gone longest comes back first.
8. **The tick.** After everything else in `population_tick_on_lanes`, on the world itself, between ticks as
   `place_vehicle` asks. `population_tick` has no lanes: the list stands still, and step 7 goes on.
9. **The hour** is `DensityInputs::of_world`'s, as for traffic.
10. **The example.** `roads.rs` gets a way to add parking lanes to a street (2.3 m wide, beside its outer lanes) that
    changes nothing of the streets there are. The town of the example gets them on every street, at 0.6. Draw a car of
    the list as a box in its appearance's colour, and one with an entity from the entity. Nothing else tells them apart.
    Key 3 walks a camera down a street at 1.5 m/s.

**Tests.** In `tests/parked_cars.rs`, in a world with physics, `VehiclesPlugin` and flat ground, ticked in full, unless
said.

| Test | Shows | Control |
|---|---|---|
| `nothing_parks_without_a_parking_lane` | The grid of the traffic tests, share 1, five minutes: no car. | The same grid with parking lanes has cars. |
| `as_many_as_the_district_wants` | Shares 0, 0.3, 0.6 and 1 on a town of 400 spots or more: within 5 points. Two districts, each its own. | *By hand*: leave the district's scale out. |
| `no_car_touches_traffic` | 150 cars with lorries and changes of lane, share 1, ten minutes: no traffic vehicle's box touches a parked one's, at their real sizes, nor do two parked ones. | *By hand*: no 5 m at the ends. Say if it holds without them, and keep them all the same. |
| `a_spot_in_a_driving_lane_is_left_out` | A parking lane drawn 0.5 m into a car lane, one that crosses another road, and one over a bike lane: no spot there, the rest are. | *By hand*: only lanes of the same road. |
| `the_same_cars_come_back` | Go 1,500 m away and return: the same spots, models, seeds and places, bit for bit. | Another world seed differs. |
| `the_cells_come_in_any_order` | Chunks loaded forwards, backwards and one a second: the same list in the end. | *By hand*: count spots from the lane's own start. |
| `nobody_sees_one_come_or_go` | Walk, drive at 14 and 33 m/s and turn round, with a view of 7/8 of `minimal_m`, while the hour goes from full to empty: no entry comes or goes in view or within `min_spawn_m`. | *By hand*: leave out the rear. |
| `the_street_ahead_is_full` | On that drive, of the spots that should be taken within 300 m ahead 95 % are on the list. | Without the source's velocity at 33 m/s. If that holds too, use a shorter `minimal_m`. |
| `a_near_one_is_where_the_far_one_was` | When an entity comes or goes, its pose and the list's differ by at most 5 cm and 1 degree, on level ground and on a slope of 5 %. | *By hand*: leave `rest_height_m` out. |
| `they_stand_and_sleep` | 40 of them for a minute: none moves by 5 mm, and all sleep within 3 s. | One that is pushed wakes. |
| `a_person_and_a_shot_stop_at_one` | A sweep of a capsule and a ray meet the chassis within 80 m. | At 100 m they meet nothing. |
| `one_that_is_driven_off` | Give one throttle, or push it 0.3 m, or damage it: off the list that tick, the entity lives, its spot is empty for 20 minutes and until unseen, then full again. | One that nobody touched stays. |
| `one_that_is_left` | A moved car 500 m off and unseen goes. One without its `ParkedCar` stays for good. | At 400 m it stays. |
| `no_more_bodies_than_allowed` | `max_bodies` 10 in a full street: the ten nearest within 16 m, never 11, and no swapping back and forth at one place. | *By hand*: no 16 m. |
| `no_ground_no_body` | Without ground under a street, cars are on the list only. When it comes, they get bodies within 3 s. | `without_ground` is above 0 before. |
| `it_adds_nothing_by_default` | An old profile file reads as before and parks nobody. The traffic tests' flow and store hashes with `ParkedCars` at share 0 are those without it. | |
| `the_same_seed_the_same_street` | Two runs, 0 and 3 workers: the same list, entities and transforms, bit for bit. | |
| `a_new_vehicle_stands_at_once` (`euc_vehicles`) | After `spawn_standing_vehicle` it moves less than 1 mm in its first second, on 0 and 10 degrees. A refusal leaves no entity. | *By hand*: without the wheels. |
| `tests/parked_alloc.rs` | A tick in which nothing comes, goes or loads allocates nothing. | |

**Bench.** `bench_parked_cars` in `tests/bench.rs`, in ms a tick: `population_tick_on_lanes` with `ParkedCars`, less
the same without, both in one process. A town with 2,000 spots or more within 400 m, share 0.5, on a drive at 14 m/s,
no traffic. Print the worst tick and the numbers of `ParkedStats`. Its plain test checks that 500 are shown and 20 have
bodies. **Target 0.1 ms, limit 0.2 ms, worst tick 1 ms.** Print beside it what the sleeping bodies add to the world's
own tick; the vehicles' and physics' rows hold that.

**Settings.** None. The distances are constants beside the code. `pop.density_scale` scales this too.

**Goldens, code pins.** None.

**Done when.** The tests pass and every control fails as told; the bench is under its target; `bench_traffic_vehicles`
and `bench_traffic_density` are as before within 5 %; a person can walk the street in the example; the affected
pre-merge check, `check-server`, `check-code-pins` and `check-feature-tests` pass.

**Review.** The Decision Maker, with pictures: from above, from the corner, and eight a second apart from the walk
(key 3), chosen so that several cars change from the list to an entity. Look for: cars in line at the kerb and facing
their way, none on a corner or in a lane, and none that jumps, changes or flickers on the walk. Person check:
`cargo run --release -p euc_client --example traffic`, then 3.

**Not in it.** Cars that park and leave, and owners (POP-25). Parked cars for online players (POP-26). Parking lanes in
generated cities (PROC-32). Saves, and a car the player parked (POP-08). Angled parking. Alarms, locks and who may
take a car: the game's.

**Limits to write down.**

- Traffic does not see a parked car that was moved into the road, and drives through it (POP-14).
- Past 80 m a parked car is a picture: a shot or a thrown thing passes through it.
- Online, a client sees only those that have an entity, and sees them come at 80 m. Until POP-26 give an online game no
  `ParkedCars`.
- The same car stands in a spot every day. After it was taken and 20 minutes have passed, it is there again.
- Each side of a street loses up to one spot at each cell edge.
- A car's list place comes from the road's line. Where the ground lies more than 5 cm off that, it steps by as much when
  it gets its body.
- A view that reaches past 7/8 of `minimal_m` leaves the street ahead empty, as with traffic.
- Nothing longer than 5.2 m parks.

**Spec.** Population: What to build 12, "Density and spawning", Integration points, Performance budgets.

## New outlines

### POP-25 Cars that park and leave

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | POP-17, POP-23 | todo |

**Scope.** Outline, filed by `reviews/pop17-ruling.md`; expand before starting. A car of the flow parks and leaves the
flow; a parked one starts and joins it. To settle:
- *The path*: forward into two free spots, or backwards into one. POP-15's curve serves the first; the flow has no
  reverse. What those behind do while it stands across the lane.
- *The spot* it picks, and holds from then on. A gap a car can join from the kerb: POP-15's checks, from standing.
- *What it becomes*: a member that parks is a `PARKED` record in that spot, and D3's drawn car gives way to it.
- *Owners*: a record with a home has its car near it. Nobody walks to it before POP-06.

### POP-26 Parked cars online

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | POP-17 | todo |

**Scope.** Outline, filed by `reviews/pop17-ruling.md`; expand before starting. The server has the bodies near each
player. A client works out the list itself, from the seed, its lanes, the profiles and the hour, and draws it. To
settle: how a client learns which spots are gone, and that a vehicle it gets is the one on its list (a mirror of the
`SpotKey`, on gameplay's side: population has no edge to replication); what two that differ do.

### PROC-32 Parking lanes in generated streets (for `build/world/procedural-generation.md`)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PROC-20 | todo |

**Scope.** Outline, filed by `reviews/pop17-ruling.md`; expand before starting. `RoadStyle` gets `parking_width_m`, 0 by
default and left out of the file when 0, so no bake changes. `road_of` puts a `Parking` lane between the outer lane and
the sidewalk on each side. To settle: the road's width and its lots must leave the room.

## Changes elsewhere, with POP-17

- **Module spec, "Implementation status".** New paragraph after POP-15's: "**Built, in review (parked cars, POP-17).**
  With `ParkedCars` in the world, cars stand in the lanes of kind `Parking`, as many as the profile's `parked` says at
  the hour. What stands in a spot follows from the seed and the spot, so it is the same when the player comes back.
  Within `pop.tier_distances_m.minimal` they are a list that a game draws; within 80 m, at most 64 of them are
  vehicles that sleep. One that is moved or damaged is the game's, and its spot is empty for 20 minutes." Then what was
  measured, and the limits above.
- **Module spec, "Still to do".** "parking (POP-17)" becomes "cars that park and leave (POP-25), parked cars online
  (POP-26)".
- **Module spec, What to build 12.** "**Parking and vehicle lifecycle**: parked cars in the parking lanes of each
  street, by district and hour (POP-17); cars that park and leave, and owners linked to virtual agents (POP-25)."
- **Module spec, "Data formats", profile.** Add: "and the share of parking spots that are taken, by the hour".
- **Module spec, "Data formats", `.mpopcap`.** Take out "parking slots": they come from the lanes.
- **Module spec, Integration points, vehicles.** Add `spawn_standing_vehicle` to what population consumes.
- **Module spec, Performance budgets.** New row: "Parked cars: the list and the bodies, 2,000 spots within 400 m" |
  ≤ 0.1 ms | — | 0.2 ms | `bench_parked_cars` |.
- **Module spec, Design decisions.** The next free number: "A far parked car is a list entry, a near one a vehicle, and
  both follow from the seed" | "Hundreds stand in view; only those in reach need a body; nothing to save" | "An entity
  each; a cap that leaves streets bare; records".
- **Build spec.** In POP-13 "Not in it" the reference stays. In POP-23, "or parks (POP-17)" becomes "or parks
  (POP-25)". In POP-16's limits, "a parked one" becomes "a parked one that was moved". "Where the code stands": add
  POP-17.
- **Navigation build spec.** Where it says parking spots are not built: "Parking spots are worked out from `Parking`
  lanes by population (POP-17); the graph carries no list of them."
- **Vehicles spec.** `spawn_standing_vehicle`, `vehicle_pose` and `rest_height_m` where `place_vehicles` is described.
- **`docs/guide/traffic.md`.** New section "Parked cars", after "Lanes": give a road lanes of kind `parking`, 2.3 m or
  wider, beside the outer car lane and clear of it; set `parked` in the profile; insert `ParkedCars`; draw `shown()`
  where `entity` is `None`; paint by `appearance_seed` in both; to let the player take one, set its fidelity to `Full`
  and remove `ParkedCar` to keep it. In "What is not built yet", "There are no parked cars (POP-17)" becomes "Cars do
  not park or leave (POP-25), and parked cars are not for online games yet (POP-26)".
- **`progress.md`**, row 31, and the count of WPs.

## Approvals

- **`verify/baselines/reference/euc_population.json`**: one new entry, `bench_parked_cars`, target 0.0001 s, limit
  0.0002 s, written by `budgets-sync --write` from the spec's row. Nothing else in the file changes.
- **Size M, at its upper edge.** If it grows, cut the example's walk last and the swap at `max_bodies` first.
- **Not approved**: an edge to physics, a change to `.mlane`, `engine/layers.ron`, `goldens`, a setting, a new crate. If
  one turns out to be needed, stop and ask.
- If a bench or a test limit does not hold, send me the number. Do not widen it.

## What should go first

POP-17. Nothing it needs is missing, and it changes what every street looks like. None of the other five has to come
before it. Of those, POP-23 opens the most after it, because POP-25 waits for it. POP-18 is worth more once a city has
parked cars and narrow streets, where few places are unseen.

## Not checked

I ran nothing. The counts of spots are for blocks of 100 m with parking on both sides. That a vehicle set down by
`place.rs` in the tick it is made stays still is my reading, and `a_new_vehicle_stands_at_once` is there to show it. I
did not look at how fast the renderer draws 1,000 more instances.
