# Traffic

How do I fill the streets with cars?

You say how many cars a km each district has, what they are and who drives them, and hand population your streets each
tick. Round the player, out of view, it puts that many real vehicles (`euc_vehicles`) on the streets: they keep their
distance, stop at signals and turn at junctions, and go again when the player has left.

`cargo run --release -p euc_client --example traffic` from `engine/` shows a small town; copy from
[its source](../../engine/crates/core/euc_client/examples/traffic.rs).

## Set it up

You need `PhysicsPlugin`, `VehiclesPlugin` with your `VehicleModels`, population (`install_population` with your
`PopulationDriver`), and streets: a `LaneGraph` with car lanes.

```rust
use std::collections::BTreeMap;
use euc_population::{DriverParams, TrafficModel, TrafficVehicles};

// Which archetypes drive, what, and how. Everybody else works as before.
let calm = DriverParams::default();
let hurried = DriverParams { desired_speed_factor: 1.15, time_headway_s: 1.0, ..calm };
let table = BTreeMap::from([
    (TAXI, TrafficModel { vehicle: SALOON, driver: hurried }),
    (DELIVERY, TrafficModel { vehicle: VAN, driver: calm }),
]);
world.insert_resource(TrafficVehicles::new(60, table)?); // your tick rate
```

## Say how dense it is

```rust
use euc_population::{ArchetypeRole, CapacityMap, DensityCurve, DistrictId, DistrictMap, DistrictRules,
    PopulationProfile, PopulationTables, TileCapacity, TrafficDensity, WeightedArchetype};

let drives = |archetype, weight| WeightedArchetype { archetype, role: ArchetypeRole::Vehicle, weight };
let mut centre = PopulationProfile {
    name: "centre".into(),
    archetypes: vec![drives(TAXI, 1.0), drives(DELIVERY, 2.0)],
    vehicles: DensityCurve::flat(12.0), // cars a km of lane
    ..PopulationProfile::default()
};
centre.vehicles.hourly.samples[0..6].fill(0.2); // quiet nights, by the world's `WorldClock`

let old_town = DistrictId(1);
let rules = DistrictRules::new(old_town, "Old town", "centre");
world.insert_resource(PopulationTables::new(vec![centre], vec![rules])?);
world.insert_resource(DistrictMap::new(grid, old_town)); // that one district everywhere
let mut capacity = CapacityMap::new(grid, TileCapacity::default())?;
capacity.set_lanes(&lanes)?; // again when streets come; when streets go, make a new map first
world.insert_resource(capacity);
world.insert_resource(TrafficDensity::new(world_seed));
```

- **With streamed cells** that carry districts and spawn capacity, the cells fill the last two maps: insert them
  empty and leave out `set_lanes`.
- **How many.** 5 to 20 cars a km is a street with traffic. Past 40 nothing moves, so no street is filled further, and
  there are at most `TrafficDensity::max_cars` (150) in all. `PopulationTiers::density_scale` (`pop.density_scale`)
  scales it all while the game runs.
- **Your own drivers.** Put a record in the `VirtualAgentStore`: `VirtualAgent::new` with `AgentKind::Vehicle`, one of
  the archetypes, a place on or beside a street and an id below `MADE_IDS`. It counts towards the density, is never
  removed, and comes back as the same car.
- **Keep a car** the player has had to do with: `VirtualAgentStore::mark_notable`. The other made cars are gone for good
  once the player has left them, and new ones come.

## Each tick

Call `population_tick_on_lanes` instead of `population_tick`, once, before the world's schedule:

```rust
world.insert_resource(PopulationSources(vec![TierSource {
    pos: eye,
    view: Some(cone),
    velocity_mps, // of the player or their car
}]));
population_tick_on_lanes(&mut world, tick, &mut lanes, None);
world.run_schedule();
```

- **With streamed streets** (`euc_nav_world`), take the resource out for the call:
  `let mut streets = world.remove_resource::<StreamedLaneGraph>()…`, pass `streets.graph_mut()`, and put it back.
- **Give the source a view.** Cars come and go only where no source sees them and past `min_spawn_m`. For a loading
  screen, leave the view out for a few seconds and the streets fill at once.
- **Look no further than the cars come alive.** They come out of view within `pop.tier_distances_m.minimal`: 240 m at
  Low, 320 m at Medium and 400 m at High. **A view that reaches past that, or past the streets that are loaded, leaves
  the road ahead empty.** Give `ViewCone` a range of at most 7/8 of `PopulationTiers::rules.distances.minimal_m`
  (350 m at High), even if the camera sees further. `TrafficDensity::stats().short_in_view` counts the cars it had no
  hidden place for.
- **Give the source its velocity.** Then the streets ahead of a fast car fill before it gets there. Without it a
  driver sees an empty road.
- **`PopulationPlugin` has no lanes.** Under it the cars stand still. Call the tick yourself.

## Paint them, and tell the game about them

`MemberHooks::spawned` runs when the car is on its entity, with `Vehicle`, `WorldTransform` and `KinematicPath`:
add its mesh and paint there. `PopulationMember::appearance_seed` stays the member's for life, so a car that comes back has the
same colour.

## Take a car

Call `leave_path`, or give it a body (`Vehicle::fidelity`), remove its `KinematicPath`, or despawn it, and traffic lets
go of it on the next tick; the cars behind stop for it, and move up once it is gone. A car you keep is still a member of the population: keep
its `MemberPose` where it is, or population takes it away as if it had stayed behind. Despawning a car removes its record for good, unless the record is
notable.

To take a wreck, remove its `PopulationMember`: see "Crashes".

## Send a car somewhere

A car whose record is on a trip drives there, and `send_member` sends any member of the population, car or record. The
cars that `TrafficDensity` made wander until you send them. A taxi:

```rust
// The player calls: a car near them comes and waits 20 s in the street beside them.
let to = Errand { destination: player_pos, activity: FETCHES, dwell_s: 20.0 };
send_member(&mut world, taxi, to, true)?;

impl MemberHooks for Streets {
    fn arrived(&self, world: &mut World, car: Entity, member: &PopulationMember, end: TripEnd) {
        // `There`: it stands beside them. `GaveUp`: it found no way; send another.
        // Once they are in, send it on from here or later: it drives off at once.
    }
}
```

- **With `stops` true** it pulls in to the kerb, stands there for the whole `dwell_s`, and then pulls out when there is
  a gap, drives on and wanders. With `false` it only passes, and `arrived` runs as it does.
- **The kerb needs room**: a parking lane beside the street ("Parked cars"), and in it three free spots in a row within
  30 m of the place. So keep `parked` low where taxis stop: at 0.2 of the spots taken a bit more than half of the stops
  found a place, at 0.6 one in six. `ParkedCars` with at least one model must be in the world, though no spot need be
  taken. Online there is no kerb yet, as `ParkedCars` is not for online games (POP-26). Within 15 m of a junction there
  are no places, and lorries and buses are too long.
- **Else it stops in its lane**, for `dwell_s` but 60 s at most. Those behind it go round where there is a second lane,
  and wait where there is none. To keep it longer, take it ("Take a car"): one that must leave a lane that ends may
  stand half way behind a car at its stop, and holds up both lanes as long as that stands. Called as it drives by, it
  stops as soon as it can, 20 m further on at 58 km/h.
- **Which of the two** `CarTrip::at_kerb` says, from when it has its place until it pulls out: a game's indicators and
  doors can go by it. Where it stands is in its `MemberPose`, up to 30 m from the place. It comes to the side of the
  street that is nearest to the place.
- **In dense traffic it waits for its gap** at the kerb; nobody lets it out. With a car every 3.7 s it took 42 s.
- **Near a junction it is too late to turn or stop.** A car takes a new order only while its line is 12 m and its own length
  off, or more at speed. One that is nearer drives on and comes round, so do not ask for a stop just before a junction if
  you mean to send it on from there.
- **Choose a place within 50 m of a lane**, or it is never reached. One in a part of the map that is not loaded is driven
  towards in a straight line, 800 m at a time; across a river that may be the wrong bank.
- **A place that no way leads to** costs no hitch, but the car drives on for up to a few minutes until `GaveUp`, as it
  tries again from six streets. While it searches nobody else plans, so do not send a crowd to an island.
- **It may take a while.** A car changes lanes for a turn only where there is a gap; if there is none it drives round. In
  full streets it may give up near its place: 12 % did in our fullest test town. The hook says so; send it again if it
  matters.
- **Everybody takes the shortest way**, whatever the lights and the traffic, so the middle of a town fills when all cars
  have somewhere to go, unless you turn on what "Full and closed streets" says.
- **A made car's record goes when its car does.** Call `VirtualAgentStore::mark_notable` for one you need again.
- `arrived` runs only for a member with a car: one that arrives as a record does not stop in the street.
  `TrafficVehicles` is not in the world while it runs. At other times `TrafficVehicles::trip` says where a car is going,
  how many junctions are left, and whether it stands there; so does the `pop_agent` tool.
- **Not a hundred at once.** One plan takes 0.2 ms in a town of 2,025 loaded junctions, 0.5 at worst. At most 20 are made
  a second, so 100 cars sent at once have set off after 5 s.

Key 7 in the example calls a taxi, which pulls in to the kerb, and sends it to the other end of the town.

## Full and closed streets

If your game sends more than a few cars somewhere, let them keep out of full streets:

```rust
let traffic = world.resource_mut::<TrafficVehicles>().unwrap();
traffic.measure_congestion(true);
// The bridge is closed: nobody plans a way over it, unless they go to a place on it.
traffic.set_delay(bridge_lane, 600.0);
```

- It measures how many cars are on each lane and how fast they go, over about 20 s, and a trip takes the way that is
  quickest with that. In a test town of 150 cars that all go somewhere they drove 18 % faster. In a town where few cars
  have trips it changes little.
- `set_delay` takes seconds that a lane costs beside what is measured, 0 to 600; 0 opens it. Set it for each lane, both
  ways, and again when its cell has been unloaded and is back.
- **Cars that wander do not look at it.** To keep them out, put something in the road (`RoadUsers`).
- Only new plans count it. A car that has its way already, up to 800 m of it, still drives through, and so may one that
  missed its turn and has no plan yet.
- `TrafficFlow::congestion` says how full a lane is, 0 to 1, for a map or for a radio that warns the player.
- While it is on, do not call `LaneGraph::set_congestion` yourself.

## Signals

They run by themselves: two arms that face each other have green together, every other arm by itself, 12 s each. Read them
with `LaneGraph::signal_state` to draw your lamps. To change a junction, give it a plan:

```rust
let phase = |arms: &[u8], green_s| SignalPhase {
    arms: ArmSet::of(arms).expect("arms are 0 to 63"),
    green_s,
};
let phases = vec![phase(&[0, 2], 20.0), phase(&[1], 8.0), phase(&[3], 8.0)];
let signals = traffic.signals_mut();
signals.set_plan(junction, SignalPlan { phases, ..SignalPlan::none() })?; // each arm in exactly one phase
signals.set_plan(side_street, SignalPlan::none())?; // no lights
```

- **A busy junction wants a longer green.** In each change nobody goes for some seconds. In a full test town
  greens of 24 s let 14 % more cars through than the 12 s that a junction has by itself, but a player at a red light
  waits up to 12 s longer, often with nobody coming. For all of them: go through `lanes.junctions()` once their cells
  are there, clone `signals().plan(id)`, set `green_s` of its phases and give it to `set_plan`, which keeps it while the
  junction is unloaded.
- **Green after green along a road**: give its junctions plans with the same phases, the road's arms in the first, and
  `offset_s: Some(wave_offset_s(along_m, speed_mps))`, with how far each is from the first and the speed the cars go,
  a little under the limit. It works in one direction, and not when the road is full.
- **For a mission** `signals.force_phase(junction, phase, 20.0)?` gives one phase of the plan green for 1 to 600 s, as soon
  as the others have had amber and red and the junction is empty of traffic. The player's car may still be in it. Then
  the plan goes on with the phase after it or, in a plan with an offset, with the one that is due by the clock. Ask again when the junction has been unloaded.
- **A light says who may go; the cars keep apart by themselves.** One that turns across oncoming traffic waits for a gap. You
  may give green to arms that cross.
- **Without lights** the car from the road with the higher speed limit goes first, then the one that goes straight on, then
  the nearer. `signal_state` is `Off`: draw no lamp. Every junction has lights until you say otherwise.
- After 20 s of giving way a car goes first, and oncoming cars brake for it, so nobody gives way for ever.
- A car may start while another is still leaving, if that one will be out of its way in time. If it is not, the car
  stops inside the junction, short of the place where the ways meet.
- `traffic.flow().stats().held_by_way` counts the cars that give way now, and `standing_inside` those that stand in a
  junction.

## Lanes

Where a street has two lanes or more one way, cars change lanes by themselves: out of a lane that ends, and round a
slower car or one that waits to turn. `DriverParams::politeness` (0 to 1) is how much a driver minds holding up the
others, and `change_threshold_m_s2` how much quicker the other lane must be: 0.3 and 0.1 by default. For a town that
rarely changes lanes, 1 and 2.

- **Leave 30 m** where a lane ends or only one of two goes on. Cars stop before the end and are let in one by one.
- Lanes are equal. Nobody keeps to one side, and nobody overtakes against the traffic.
- `traffic.flow().stats().changing` counts the cars between two lanes, `waiting_to_change` those that stand until they
  are let out of a lane that ends.

## The player and other people in the street

Cars stop for whatever is in their way, follow what drives slowly, and go round what stands where there is a lane
beside. They find vehicles by themselves: the player's, one you took, a parked one that was pushed. Tell them about
everybody on foot, each tick before `population_tick_on_lanes`:

```rust
let on_foot = people.iter().map(|p| RoadUser::person(p.feet, p.velocity_mps));
world.insert_resource(RoadUsers(on_foot.collect()));
```

- **Leave out who sits in a car of the traffic**, a taxi for instance. That car would stop for the person inside it and
  never drive.
- **The velocity matters.** Cars see one who crosses a second before they are in the way. Without it they brake late.
- **Something else**, such as a barrier or a cow, is a `RoadUser` with its own `ahead` and `aside`: from its middle to its
  front and to its side.
- **A horn.** `traffic.flow().blocked()` gives each car that stands because of somebody, and for how many seconds.
  A car that waits at a red light behind the player is not among them.
- **Clear the street.** In a street of one lane cars wait for ever behind what stands in it.
- They brake at 8 m/s² at most, so one who jumps out in front of a car is still reached.

## Cars are solid

Within 80 m of a source a car has a body: a player's car stops at it, a shot hits it, and it pushes loose things and people
out of its way. Nothing is needed for it but the physics you have. `TrafficVehicles::max_bodies` (64) is the most at once,
the nearest first; 0 turns it off.

- **What it does to a person is the game's.** They are pushed along, and not hurt. `CharacterMovement::pushed_by_mover`
  says that something moved into a pawn. Look for the vehicle next to the pawn, and take the harm from its
  `vehicle_velocity`.
- **At 20 m/s somebody in the way is pushed; at 25 m/s the car goes through them.** Name them in `RoadUsers`, and the car
  brakes.
- Nobody rides on a roof: the car drives away from under them.
- **Past 80 m a shot passes through on the server.** Give a sniper's target a source of its own if that matters.

## Crashes

A player who drives into a car of the traffic throws it as their weights say. It is traffic no more: it brakes and stands,
the others stop behind it or go round, and it goes a minute after the crash, once nobody looks. A car with a burst
tyre, a lost wheel or a dead engine stops in the same way. Nothing is needed for it. To do more, write the hook:

```rust
impl MemberHooks for Streets {
    fn crashed(&self, world: &mut World, car: Entity, member: &PopulationMember) {
        // Put the driver beside it, sound the horn, call the police.
    }
}
```

- **Keep a wreck** by removing its `PopulationMember`. Then it is yours: write its `VehicleInput` and it drives.
- **A nudge is no crash.** Below a change of 1 m/s of its own speed the car is a wall and cannot be shoved. So is a lorry
  for a small car.
- **A street of one lane stays shut** while the player looks at the wreck or stands within 25 m of it. Move it yourself if
  your mission needs the street.
- **A blast does not move a car.** Call `leave_path` on it before the world's schedule runs, and push its body in the next
  tick: only then it has a dynamic one. Such a car is yours, as in "Take a car". `crashed` is not called for it and it
  does not go after a minute, so take it away yourself.
- **Give bridges a collider.** A struck car stands on what is below its wheels, within 20 m, and falls through a deck that
  has none.
- **Nothing limits how many wrecks lie about** while the player looks at them.
- Damage is what `VehicleEvent` says, as for any two vehicles.

## Parked cars

Give a street lanes of kind `Parking` (`LaneKind::Parking`), 2.3 m wide or more, beside the outer car lane and clear of
it. Then say how many of the 6 m spots are taken, and what parks there:

```rust
centre.parked = DensityCurve::flat(0.6); // the share of the spots, 0 to 1; by the hour as `vehicles`
let parks = BTreeMap::from([(TAXI, SALOON), (DELIVERY, VAN)]);
world.insert_resource(ParkedCars::new(world_seed, parks));
```

Nothing else is needed: `population_tick_on_lanes` does the rest, with traffic or without.

Leave 0.1 m between the car lane and the parking lane: edge to edge, a street that bends has no spots on its outer side.
A road from a bake gets both lanes by its style (`parking_width_m: 2.3` in the `.procbake.ron`). The road must be wide
enough in the graph: `width_m` is all of it, so 11.8 m for one lane of 3.5 m each way. If it is too narrow the bake
writes it without parking and says so (`SplineIssue::NoRoomToPark`).

- **Draw the far ones.** Within 80 m they are vehicles with an entity. The others, out to `pop.tier_distances_m.minimal`,
  are only in `ParkedCars::shown()`: draw each whose `entity` is `None` at its `pos` and `rotation`. `revision()` goes up
  when the list changes.
- **Paint both by `appearance_seed`**, or a car changes colour as the player walks up to it. `MemberHooks::parked` and
  `unparked` run when one gets its entity and before it loses it. Leave the fidelity alone there, or the car counts as
  taken at once.
- **Let the player take one.** Set its fidelity to `Full` and write the whole `VehicleInput`: it stands with the
  handbrake on, and a motorbike with its assists on. It is off the list at once, and its spot stays empty for 20 minutes.
  Population removes it once it is left far off and unseen; remove its `ParkedCar` to keep it for good.
- **What fits.** Up to 5.2 m long and 0.2 m narrower than the lane. With no model that fits, the spot is empty. Nothing
  parks within 5 m of a junction.
- **The road's line is the ground.** The far cars stand on the lane, so keep it within 5 cm of the ground, or a car steps
  up or down when it gets its body.
- **After a teleport** spots in view stay empty until nobody looks. Give the first tick there a source without a view, and
  do not run a tick without sources: that clears the street.
- A spot with somebody else's vehicle in it stays empty, also one the player parked there.
- `ParkedCars` belongs to one world and one lane graph.
- **Let some drive off.** `centre.parked_leave_per_h = 1.0` is how often a parked car that can get out does, a real hour:
  1 for a city, 4 to see it often, 12 at most, 0 for never. It needs `TrafficDensity`, and the same archetypes in
  `TrafficVehicles` with the same vehicles. In view a street loses at most a quarter of its cars that way.
  A car starts without a sign, and where hundreds are parked at most 12 a minute go.
- **Name the player in `RoadUsers`** ("Let the cars see the player and people"), or a car drives off from beside them, or
  from under them. While somebody is within 1.5 m of a car it stays. To keep one for good, remove its `ParkedCar`.
- `MemberHooks::drives_off` runs in the tick before it moves, for lights or the sound of an engine. If you write nothing
  it calls `unparked`, for a car that had an entity, and `spawned`. Paint a car by its `appearance_seed`, parked and in the
  traffic, and never by its id or its entity, or it changes colour as it leaves. The entity stays the same: do not remove
  it in `unparked`.
- The same car stands in a spot every day, unless it drove off while you were near. `ParkedCars::stats()` counts spots, cars, bodies and those that found no
  ground.

## Online

Only the server runs traffic. Call `make_networked_vehicle` in `spawned`; clients see the cars like any vehicle somebody else
drives, and install no `TrafficVehicles`. Give every player a source with a view: a source without one sees nobody, and cars
come and go in plain sight from `min_spawn_m`, 25 m. The server has the bodies of the cars near its players, so both sides
agree on who touches one and who hits one.

## What is not built yet

- Cars do not swerve, or drive on by themselves after a crash (POP-14).
- Traffic does not park for good (POP-32), and nobody gets into a car that drives off. Parked cars are not for online games yet:
  leave `ParkedCars` out (POP-26). In a street of one lane a car that waits to turn holds up the ones behind it.
- A car of your own comes only where a lane that goes on is within 12 m and has room. `PopulationStats::put_off`
  counts those that found none; they try again after 2 s.
- Traffic and its records are not saved. After a load into a new world, put your own records in the store again; the
  streets fill afresh, with other cars.
- What a building hides counts as seen (POP-18), so in a narrow street cars come from further off than they need to.
