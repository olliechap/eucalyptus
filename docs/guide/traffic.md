# Traffic

How do I fill the streets with cars?

Population keeps a record for everybody in the city. You say which of them drive which car, and hand it your streets each
tick. Near the player, out of view, the records come alive as real vehicles (`euc_vehicles`): they keep their distance,
stop at signals and turn at junctions. Away from the player they are records again.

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

Put the records in the `VirtualAgentStore`: `VirtualAgent::new` with `AgentKind::Vehicle`, one of those archetypes and a
place on or beside a street. The engine does not make them for you yet.

## Each tick

Call `population_tick_on_lanes` instead of `population_tick`, once, before the world's schedule:

```rust
world.insert_resource(PopulationSources(vec![TierSource { pos: eye, view: Some(cone) }]));
population_tick_on_lanes(&mut world, tick, &mut lanes, None);
world.run_schedule();
```

- **With streamed streets** (`euc_nav_world`), take the resource out for the call:
  `let mut streets = world.remove_resource::<StreamedLaneGraph>()…`, pass `streets.graph_mut()`, and put it back.
- **Give the source a view.** Cars come and go only where no source sees them and past `min_spawn_m`. For a loading
  screen, leave the view out for a few seconds and the streets fill at once.
- **`PopulationPlugin` has no lanes.** Under it the cars stand still. Call the tick yourself.

## Paint them, and tell the game about them

`MemberHooks::spawned` runs when the car is on its entity, with `Vehicle`, `WorldTransform` and `KinematicPath`:
add its mesh and paint there. `PopulationMember::appearance_seed` stays the member's for life, so a car that comes back has the
same colour.

## Take a car

Give it a body (`Vehicle::fidelity`), remove its `KinematicPath`, or despawn it, and traffic lets go of it on the next tick; the
cars behind move up. A car you keep is still a member of the population: keep its `MemberPose` where it is, or
population takes it away as if it had stayed behind. Despawning a car removes its record for good, unless the record is
notable.

## Signals

They run by themselves: one arm of a junction at a time, 12 s each. Read them with `LaneGraph::signal_state` to draw your lamps,
and change a junction with `traffic.signals_mut().set_plan(junction, plan)`.

## Online

Only the server runs traffic. Call `make_networked_vehicle` in `spawned`; clients see the cars like any vehicle somebody else
drives, and install no `TrafficVehicles`. Give every player a source with a view: a source without one sees nobody, and cars
come and go in plain sight from `min_spawn_m`, 25 m.

## What is not built yet

- **Cars have no body.** Players walk and drive through them and shots pass through. Online it is worse: a client gives them
  bodies and the server does not, so a player who walks into one is stopped and then moved. Keep online players off
  streets with traffic for now (POP-14).
- They see neither the player nor people on the road (POP-14), do not change lanes or overtake (POP-15), and have no
  give-way junctions or two arms at green (POP-16). There are no parked cars (POP-17).
- A car on the street wanders. It does not drive to where its record was going.
- A car comes only where a lane that goes on is within 12 m and has room. `PopulationStats::put_off` counts those that found none;
  they try again after 2 s.
- Traffic and its records are not saved. After a load into a new world, put the records in the store again.
