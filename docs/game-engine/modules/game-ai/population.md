# Population (`euc_population`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Drafted by | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | game-ai |
| Layer | L3 World and systems |
| Crate(s) | `euc_population` |
| Depends on | [navigation](navigation.md), [behavior](behavior.md), [vehicles](../simulation/vehicles.md), [world-partition](../world/world-partition.md), [time-weather](../world/time-weather.md), core/* ([kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [ecs](../core/ecs.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md)) |
| Used by | [gameplay-framework](../gameplay/gameplay-framework.md) (wanted system, missions), [narrative-cinematics](../gameplay/narrative-cinematics.md) (scene overrides), [character-rendering](../rendering/character-rendering.md) (crowd batches via ECS data), world-editor (studio) (district painting), [telemetry-liveops](../build-ops/telemetry-liveops.md) |
| Phase first needed | P4 (v1 light traffic), v2 by P5 (dense city), v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `euc_population` (L3, shared) holds the data model every later package builds on
(POP-01, done): `PopulationProfile` (weighted archetypes by role, pedestrian and vehicle
densities as a base times a `Curve24h` multiplier, weekday and weather-kind modifiers; versioned
RON with range checks), `DistrictRules` with IDM/MOBIL `DriverParams`, police presence and a
response ETA floor (a `DistrictTable` in RON), `PopulationTables` resolving each district's
profile once, a `DistrictMap` over world partition's leaf cells (an 8 × 8 raster per leaf, 16 m
on the default grid, plus priority-ordered polygon overrides bucketed by grid level), spawn tiles
of a quarter leaf (32 m) with a `CapacityMap` of sidewalk area and lane length, and the
`DensityField`: target pedestrians and vehicles for every spawn tile within range of a set of
sources, averaged over four district samples a tile, in tile order, allocation-free once warm.

**Done (streamed districts and capacity, POP-10).** A leaf cell's cooked districts
and spawn capacity stream with world partition. `DistrictCellData` (`.mdist`, magic `MDST`,
version 1) is the cell's raster and every polygon override that reaches the cell, clipped to it;
`CapacityCellData` (`.mpopcap`, magic `MPCP`, version 1) is the sidewalk area and lane length of
its 16 spawn tiles, cooked from navigation's export (`LaneChunk::tile_capacity`: sidewalk length
× width, car and bus lanes each direction) with sidewalk capped at the tile's ground. The
`"district"` and `"spawn_capacity"` payload kinds (`DistrictCellKind`, `CapacityCellKind`)
decode and check a payload on load, put it into the world's `DistrictMap` (raster and cooked
polygons, which the map reads only inside their cell; a polygon added at run time wins ties) or
`CapacityMap` when the cell activates, and take it out when it goes; a data layer's payload
replaces the cell's by layer priority and gives it back when the layer goes off. Servers load
both. Tests: `tests/streaming.rs` on world partition's scripted IO (cells arriving and leaving,
the density field following them, layers in either order, bad payloads failing their cell) and
`cooked_polygons_read_as_the_whole_polygons_inside_their_cell`. Not built: the cook processors
(the asset pipeline has no processor trait yet), spawn point lists and visibility bits in
`.mpopcap`, and a plugin that registers the kinds.

**Built, in review (virtual store and coarse simulation, POP-03).** `VirtualAgentStore` holds
every population member without an entity as a `VirtualAgent` record: a caller-chosen
`AgentId`, kind, archetype, a seed from the world seed and the id, a `PopTier`, `VirtualFlags`
(notable, on duty, in incident, parked), its position, an opaque `ActivityRef`, an errand
cursor and its `VirtualMotion` (a dwell until a tick, or a trip with its depart and arrive ticks
and an optional shared route), as columns by slot with an id index and a list per leaf cell in
id order. `position_at` gives an agent's exact place at any tick. `VirtualSim` steps the
records on the fixed tick from a timing wheel: an agent within `near_radius_m` of a source is
due again one near period later (1 Hz), any other one far period later (0.1 Hz), so the work
per tick is even. A dwell that ended asks the game's `VirtualPlanner` for an `Errand` (an `Rng`
stream from the agent's seed and cursor, so order does not matter); a trip whose arrival passed
puts the agent at its destination, timed from the arrival, not the step. Near trips take a
route from a `CoarseRouter` (`LaneRouter`: nearest lanes and `LaneGraph::route`, thinned),
cached per (kind, origin tile, destination tile) and shared by reference count, at most
`routes_per_tick` built a tick; far trips and the rest go direct at a modelled speed. Per-agent
work runs as job chunks, writes run in id order, so the result is the same at any worker count.
Agents in a live tier are only rescheduled. Tests: `tests/virtual_sim.rs` (exact 1 Hz and
0.1 Hz step counts, bands following sources, far arrivals, routes, the route budget, live
tiers, the determinism gate: 2,000 agents, 10,000 ticks, inline, two and five workers and the
shuffle mode give the same state hash) and `tests/virtual_alloc.rs` (a warm step allocates
nothing). Not built: schedules and places
(POP-08), notable-agent memory, and the SoA layout at 64 B a record (POP-09).

**Built, in review (tiers, POP-04).** Virtual agents become entities and back. `tier_for`
gives an agent's tier from its ground distance to the nearest source (Active, Reduced, Minimal
within `pop.tier_distances_m`, else Virtual) with the spec's hysteresis: up at a threshold,
down only past it by 20 %, and 2 s between changes; an agent in some source's `ViewCone` (half
the field of view plus 10°) is held one tier higher, so never despawned. The `TierPlanner`
plans each tick: live agents' tier changes and demotions (farthest first, `pop.despawns_per_tick`)
and promotions of virtual agents in the cells around each source that no source sees and that
are past `pop.min_spawn_dist_m.on_foot` (nearest first, `pop.spawns_per_tick`).
`population_tick` steps the virtual simulation, reads each live member's `MemberPose`, and
applies the plan through one command buffer: a promotion spawns an entity with a
`PopulationMember` (id, kind, tier, archetype, notable, appearance seed, activity, last seen)
and calls the game's `MemberHooks`; a demotion writes the pose and activity back to the record,
where a trip under way carries on to its destination by its arrival tick. A killed member leaves
the store unless notable. `PopulationPlugin` installs the resources, reads eleven `pop.*`
settings (`PopulationConfig::from_settings`) and runs it in `FramePhase::Tick`. Tests:
`tests/tiers.rs` (the gate: promote then demote keeps id, position and activity exactly; trips
across tiers; zero flips inside the band; spawns out of view and past the minimum; agents in
view kept; caps; killed members; the plugin on an app). Not built: occlusion (POP-18),
spawn budget presets.

**Done (view cones through `det`, POP-12).** `ViewCone::sees` compares against
`det::cos(half_angle_rad)`, so in strict mode the same agents are in view on every platform;
outside it the bits are the old ones. `pop_spawn` places agents with `det::soft::cos64` and
`sin64` in every mode, and the spawn tile's area squares by multiplication, not `powi`. The
crate's sources call no platform transcendental, which `tests/view_cone_strict.rs` checks with
the strict-mode edge sweep (cross-checked against `det::soft::cos` and pinned by a hash).

**Done (agent surface, POP-05).** `PopSurface` (feature `tools`, registered by
`euc_engine_mcp`) puts population behind `pop_*` tools over a host's headless sessions.
`pop_setup` generates a city in a session: 128 m leaf cells around the origin painted with
districts in square rings (the engine's four test profiles, or a game's profiles and district
table as RON), spawn capacity per district, virtual agents spread over it that wander from
errand to errand, and a `population.tick` system that runs `population_tick` on the session's
ticks; a host that installed population itself takes the same tools. Reads (`world.read`):
`pop_stats` (agents by tier and kind, the last tick's numbers, rules, sources, the density
targets around them), `pop_density` (one spawn tile's district, capacity, target, actual and
error), `pop_heatmap` (one value per tile over up to 128 × 128 tiles for eleven layers:
targets, counts, live members, error, district, capacity; a grey PNG on request), `pop_agent`
and `pop_agents`. Writes (`world.write`): `pop_set_sources`, `pop_spawn`, and `pop_set_clock`,
the spec's test-only density clock. Density reads use the pinned clock, else the session's
`WorldClock` and the weather at the point. Not built: `pop.budget` (no `SpawnBudget` or CPU
timing yet), `pop.override` and `pop.clear_override` (POP-08), `pop.incident` (POP-07).

**Built, in review (cars and signals on the lane graph, POP-02).** `Traffic` is a model with no
entities: a `TrafficController` that writes navigation's signal slots, and a `TrafficFlow` of cars
that follow the lanes. The phases of a junction have green one after the other (its plan's order and greens, 12 s
each by default), then amber for as long as a car that cannot stop needs, then red until no part of a
car is in the junction. Each car draws its turns from its own
seed, keeps the Intelligent Driver Model's distance with its `DriverParams`, slows in time for a
connector's bend, stops at amber and red unless it would have to brake harder than 3 m/s², and
enters a junction only if it can leave it. Of two cars that join one lane the one further from the
join follows the nearer. One that waits 2 s at a green light for want of room draws another way, or
cars round a full block would wait for each other for ever. Every car moves from where all were when
the tick began, and nothing but the model keeps them apart. A car in front hides neither a line nor a bend. Cars at a dead end or at the edge of what
is loaded are listed (`at_end`), and so are those taken out because their street unloaded (`lost`).
Tests: `tests/traffic.rs` (150 cars for ten minutes on 16 junctions with no two touching; 100 cars of every length and kind of driver), `tests/traffic_alloc.rs`.
What it costs is with POP-16 below. Limits: a closed ring of streets with no
way out that is full to the last metre stands still.

**Built, in review (traffic is vehicles, POP-13).** With `TrafficVehicles` in the world, a table from
archetype to `TrafficModel` (a vehicle and a driver), `population_tick_on_lanes` brings those members alive
as cars on the lane graph: at most 4 a tick, on a lane within 12 m that goes on, out of view and with
room; one that finds none stays a record for the 2 s dwell (`PopulationStats::put_off`). The flow holds
each car's place. Its vehicle is Kinematic at every distance, and its `KinematicPath` gets the speed that
puts the front axle where the flow has it at the end of the tick, so the two cannot drift apart; the path
is made again when the car's front passes onto another piece of road. A turn is drawn among the lanes that go on,
if there are any. Cars at the end of the road, and those whose street unloaded, go back to their records
once no source sees them. A car that the game takes (gone, given a body, or its path removed) leaves the
flow. It adds no system to the world. Tests: `tests/traffic_vehicles.rs`; `euc_client`'s `traffic`
example shows a town. Measured in a 4-core container: 0.078 ms a tick for 150 cars, with
`vehicles.follow` beside it. Limits:
- A member whose trip goes straight across country gets a car only near a road.
- A car the game took is still a member: the game keeps its `MemberPose` current.

**Built, in review (traffic made to the density, POP-11).** With `TrafficDensity` in the world beside
`TrafficVehicles`, `PopulationTables`, `DistrictMap` and `CapacityMap`, `population_tick_on_lanes` makes cars until
each district round the sources has what its profile wants at the hour, weekday and weather. Twice a second it counts
the flow's cars against the density field by district; an area (a district's part of a leaf cell) only says where a car
comes or goes, for a tile holds about one car. Between counts it puts cars on hidden places of the lanes, at most 4 a
tick after the game's own members, first where a moving source is going. A district with more than 1.1 times its
target lets made cars go, out of view, the farthest first. A made member has `VirtualFlags::MADE` and an id from
`MADE_IDS`; its record goes with its car unless it is notable. The game's own members count and are never touched. No
area is filled past 40 cars a km, nor all together past `max_cars` (150). A game without streamed cells fills the
capacity with `CapacityMap::set_lanes`. `TierSource::velocity_mps` makes members come alive round the place 4 s
ahead too, at most Minimal, and from 15 m/s keeps them `pop.min_spawn_dist_m.vehicle` off in front. The error is
`TrafficDensityStats::density_error`. Tests: `tests/traffic_density.rs`; on a drive at 14 and 33 m/s the worst error is
2.5 % and 98 % of the wanted cars are ahead. Measured in a 4-core container: 0.134 ms a tick at 2,025 junctions,
worst tick 0.83 ms. Limits:
- The count can be right while the road in view is short: cars reach a view only from outside it.
  `short_in_view` says so. A view that reaches past `pop.tier_distances_m.minimal`, or past the streets that are loaded, keeps the road
  ahead empty (POP-18 helps in a city).
- Bus lanes count towards the target, and cars do not use them.
- A road through a district with no density loses its cars out of view.
- Districts are counted over all players together: two far apart in one district share its account.
- `pop_set_clock` pins what the tools read, not what is made.
- After a load the streets fill afresh, with other cars.

**Built, in review (busier junctions, POP-16).** Two arms that face each other have green together; every other arm
has its own phase. A plan's phase holds an `ArmSet` of any arms, even ones that cross. `SignalPlan::none()` puts the
lights out. Lights do not decide who meets whom: a car asks for its way through a junction about 4 s before its line,
always before it is too near to stop, and gets it only if no car has claimed a way from another arm that comes too
close to its own. It keeps the claim until its rear is past the place the ways share (POP-22). So no two cars touch in
a junction, whatever the lights show. Ways are compared by the distance of their curves, more for a long body on a
tight bend. First goes a car that has given way for 20 s, then, without lights, the one from the road with the higher
limit, then straight on before a turn, then the nearer. A car also waits for one that goes before it and would come
before it is out, which is a gap of 4 to 7 s. Cars behind one that waits wait too, or two that turn across each other
could wait for each other's followers. One that has given way through a green may still go at amber. A junction starts
at a phase and a part of its green that come from its id, so a town does not change in step. Tests:
`tests/traffic.rs`, `tests/traffic_vehicles.rs`: 150 cars for ten minutes with lights, with none and with every arm
green for ever; 250 cars for twenty minutes. Two arms at once let through twice as many cars that go straight on, and
1.5 times as many with turns drawn. Measured in a
4-core container: 0.034 ms a tick for 150 cars, 0.002 ms for the signals of 2,025 junctions; the tick after a chunk comes
or goes costs the signals up to 3.0 ms at that size. Limits:
- In a street of one lane a car that waits to turn across holds up the ones behind it.
- Claims know the traffic's own cars only. The player, a pushed parked car or one the game took holds none; cars stop for
  them (POP-27).
- With no lights a car does not slow down to look, and equal roads have no right before left (POP-21).
- A long lorry that turns the near way takes turns with oncoming traffic.
- Where a street loads or goes with a car at its line, the car may get another way and claims that.
- A car stands with its tail in the junction behind it in a block shorter than itself; two such blocks in a ring can lock.

**Built, in review (claims that end where the ways part, POP-22).** For two ways that come too close there is a first
and a last point on each where they do. Once a car's front has crossed its line, another may start in behind it. Until
the first one's rear is past the last point, the other never drives faster than it can stop from half a metre before
the first point on its own way, whatever the first one does. That alone keeps them apart. It is let in only when the
first one looks to be gone half a second before it could be there, so stops inside are rare: none in the towns below.
A car waits only for cars that crossed before it, so no ring of them can form. A car that waits inside is not followed
by one of another arm that joins the same lane. 150 cars pass 3,712 junctions in ten minutes with no lights, where it
was 2,813 with each way held to the end, and 2,141 with the default lights, where it was 1,838. 0.040 ms a tick for
150 cars. `TrafficStats::standing_inside` counts cars that stand in a junction. Limits:
- A car may stop inside a junction, before the place it shares, when the one that crossed before it slows down. While
  it stands there it holds its own way, so others wait for it too.
- A car that joins a lane waits until the one before it is out of the junction, but may roll up to it.
- The first car holds a place that it has not reached yet, however far off.
- A car beside another one that joins its lane waits at its line while a third is between them.

**Built, in review (lane changes, POP-15).** Where a street has two lanes or more one way, cars change between them:
out of a lane that leads nowhere, and round a slower car or one that waits to turn (MOBIL, with each driver's
`politeness` and `change_threshold_m_s2`). A change is a length of road, 12 m and the body or 3.5 s if that is more, and
the car is on both lanes until it is done: others follow it on both, and it holds the line of both. It begins only if no
car behind has to brake harder than 2 m/s² for one that pays or 3 m/s² for one that is needed, and if the cars on their
way through the junction behind keep the room they were promised. A car in a lane that ends stops before the last place
where it can turn out; after 2 s the next one beside it that can stop at 2 m/s² lets it in, for at most 10 s of an open
gap. Tests: `tests/traffic.rs`, `tests/traffic_vehicles.rs`, on a town with lanes that end at every side too. A full
street lets in one car for every three that pass. 150 cars pass 2,212 junctions in ten minutes with lights and 3,738 with
none, at 0.050 ms a tick in a 4-core container.
`TrafficStats::changing` and `waiting_to_change` count them. Limits:
- A car that has closed up to one that waits cannot go round it: it needs 15 m and more. It changes on the way there or
  waits.
- In a queue, a car may stand across two lanes until the queue moves.
- A dead lane too short to turn out of still ends in a stand, as before. Do not build one under 30 m.
- A car in the last metres of a lane that ends, seen only when the next cell loads, stands there until it is unseen.
- A lane that ends is known only within eight pieces of road.
- A car that lets one in slows the lane it is on.
- Two cars from both sides into a full middle lane are not fair: one side can wait for minutes.
- A body of 25 m has no room to spare beside another one in lanes of 3 m.

**Built, in review (parked cars, POP-17).** With `ParkedCars` in the world, cars stand in the lanes of kind `Parking`, as
many as the profile's `parked` says at the hour. What stands in a spot follows from the seed and the spot, so it is the
same when the player comes back. Within `pop.tier_distances_m.minimal` they are a list that a game draws; within 80 m, at
most 64 of them are vehicles that sleep. One that is moved or damaged is the game's, and its spot is empty for 20
minutes. Tests: `tests/parked_cars.rs`. The list and the vehicle are 7 mm apart at most, none came or went in view on
three drives, and none touched 150 cars in ten minutes. 0.033 ms a tick with 9,122 spots in a 4-core container. Limits:
- Past 80 m a parked car is a picture: a shot or a thrown thing passes through it.
- Online, a client sees only those that have an entity, and sees them come at 80 m. Until POP-26 give an online game no
  `ParkedCars`.
- The same car stands in a spot every day. After it was taken and 20 minutes have passed, it is there again.
- Each side of a street loses up to one spot at each cell edge.
- A car's list place comes from the road's line. Where the ground lies more than 5 cm off that, it steps by as much when
  it gets its body.
- A view that reaches past 7/8 of `minimal_m` leaves the street ahead empty, as with traffic.
- Nothing longer than 5.2 m parks.
- Something under 0.5 m high counts as ground: a parked car may be set on top of a very low vehicle left in its spot.

**Built, in review (traffic sees what is in the road, POP-27).** Cars stop for the player, people, any vehicle that is not
traffic, a car the game took and a parked one that was pushed into the road. They follow a slow one, go round one that
stands where there is a lane beside, take another street where one is blocked, and wait at the line rather than stop
inside a junction. Vehicles are found by themselves; the game writes everybody on foot to `RoadUsers`. Tests:
`tests/road_users.rs`: ten minutes with a player who wanders and 30 people who cross, and nobody hit whom a car could have
stopped for. 0.09 ms a tick for 150 cars and 64 road users in a 4-core container; a town without them runs as before. Limits:
- They give way to nobody who is not in their way yet: at a junction a player is not a car with a claim. They see one who
  crosses a second before.
- A street of one lane stays shut behind something that stands in it. Nobody turns round or drives over the kerb.
- A car that has closed up to 15 m cannot go round any more (POP-15), so the first ones behind the player wait.
- Behind a car that changes lanes, a road user in a bend is looked for along a straight line.
- A car looks along the way of its front. The back of a long lorry cuts the corner of a bend, and can pass over somebody
  who stands at the inside of it.
- Somebody who jumps out nearer than the car can stop at 8 m/s² is hit.
- A long vehicle across the road counts as a little longer than it is, up to half its width.

**Built, in review (cars near a source are solid, POP-28).** Within 80 m of a source a traffic car has a kinematic body,
at most `TrafficVehicles::max_bodies` (64) in all, the nearest first. The path moves it and the flow knows nothing of it:
over ten minutes the flow is the same on every tick, bit for bit. People and loose things are pushed, a player's car stops
at it, and shots meet it, on the server as on the clients. A body does not come where somebody stands, and nothing is
seen of it when it comes or goes. Tests: `tests/traffic_bodies.rs`; online, `euc_gameplay_net`'s `vehicle_world.rs` and
`vehicle_shots.rs`. 30 bodies add 0.035 ms to the whole tick in a 4-core container. Limits:
- A car on its path cannot be pushed, and pushes as hard as it takes. Only a crash frees it (POP-29).
- Nobody is hurt by it. `CharacterMovement::pushed_by_mover` says that something moved into a pawn; which car, and how
  fast, the game asks.
- At 20 m/s somebody in the way is pushed; at 25 m/s the car goes through them.
- Somebody between two cars that both have a body can be pressed some centimetres into one: 6 cm in the example.
- Somebody on the roof is not carried, nor is a car on a lorry's bed.
- Beyond 80 m cars have no body on the server. A shot from further off passes through there, though the shooter's own
  client shows a hit. Somebody who is no source, more than 80 m from everybody who is, passes through as well.
- A car whose place is taken when its body should come stays a ghost until the place is free.

**Built, in review (crashes, POP-29).** A blow that would change a traffic car's speed by 1 m/s or more takes it out of
the traffic just before it lands: `leave_path` gives it a dynamic body that goes on as it went, so both cars are thrown
as their weights say. It brakes and stands, the others stop behind it or go round, and a minute after the crash it goes, once nobody looks. So
does one with a burst tyre, a lost wheel or a dead engine. `MemberHooks::crashed` tells the game. Tests:
`tests/crashes.rs`: ten minutes of a player who brakes for nobody, 113 crashes, and no two cars of the traffic ever in
each other; online, `euc_gameplay_net`'s `vehicle_world.rs`. Watching 64 bodies with 16 vehicles close by takes 0.010 to
0.012 ms a tick in a 4-core container. Limits:
- Below 1 m/s a traffic car is a wall, and a player at its bumper cannot shove it, however long they push. Weight counts:
  a hatchback at 14 m/s into the lorry of 18 t still stops dead.
- A struck car does not drive on. In a street of one lane the others wait behind it until it goes, and it does not go
  while somebody looks or stands within 25 m.
- A car is let go up to two ticks before the blow. Once in a long while the two then miss each other by some centimetres,
  and it brakes and stands for nothing.
- Nobody gets out. The game puts a driver there in `crashed`.
- On the driver's client the struck car is a wall until the server's answer comes, as with another player's car. A driver
  who keeps the throttle down and pushes the wreck on is up to 7 cm off the server's place at 100 ms there and back.
- A blast or a shot that breaks nothing does not move a car. A game that wants it to calls `leave_path` before the
  world's schedule and pushes in the next tick, when the dynamic body is there. That car is the game's from then on: it is
  no wreck, nobody tells `crashed`, and the game takes it away.
- A struck car needs ground within 20 m below each wheel, or it stays on its path. On a bridge whose deck has no collider
  it finds the road below, and falls through the deck.
- A wreck that falls more than 10 m, off an edge or because the game took its ground away, goes as soon as nobody sees the
  last place it had, and its record stays up there. Who sees only where it fell to may see it go.
- Nothing caps the wrecks. New cars come for those that crashed, so a player who stays in one square and goes on ramming
  fills it.

**Built, in review (cars that drive to a place, POP-23).** A live car whose record is on a trip drives there, and a
game sends any member somewhere with `send_member`, to drive past or to stop there for up to 60 s.
`MemberHooks::arrived` tells when it is there, or gave up. The trip lives in the record, so it goes on when the car
comes or goes. A car keeps its way as a list of streets, planned with `LaneGraph::route` one car at a time and 800 m
ahead at most. It gets over for a turn where there is a gap and never waits for one: it drives round instead, so no
street can lock because of a route. Towns without trips run as before, bit for bit. Tests: `tests/trips.rs`: in a town of 150
cars all but 3 of 2,345 trips ended at their place, with 1.7 to 2.5 % of the turns missed. 150 cars on trips take 0.019 ms a
tick more than wandering ones at 2,025 junctions, in a 4-core container. Limits:
- A car does not ask to be let over for a turn. In dense traffic it misses one now and then and drives round.
- In full streets a car may give up near its place: 12 % did in the fullest test town. The hook says so; send it again if
  it matters.
- Cars on trips take the shortest way and do not avoid lights, nor full streets unless a game asks for it (POP-20), so the
  middle of a town fills.
- Where there is no place at the kerb (POP-25) it stops in the lane it is in, and those behind it wait or go round.
  There it stands for 60 s at the most. A car that has closed up to it cannot go round any more. One that is called at
  speed stops as soon as it can, 20 m further on at 58 km/h.
- A car takes a new order only while its line is far enough off: from a stand 12 m and its own length, more at speed. One
  that is nearer drives on and comes round, also to a place where it stands.
- A car that arrives as a record does not stop in the street. It dwells as a record, and drives on if it comes alive then.
- A car that must leave a lane that ends may stand for good, half way over, behind a road user who stands in the lane that
  goes on, on a trip or not (POP-14).
- A place further than 50 m from every lane is never reached. One that is not loaded is driven towards by the straight
  line, 800 m at a time: at a river that can be the wrong bank, and then the car gives up. It arrives on the side of the
  street that is nearest to the place.
- A long search for a car's way runs in parts, 2,000 nodes and 0.5 ms a tick (POP-33, in review), and no other car plans
  meanwhile: about 0.2 s among 15,000 lanes. A place that no way leads to takes six such searches before the car gives up,
  and nobody remembers it: many cars that are sent there hold up the others' plans. Congestion counts as it is when the
  search comes to a lane.
- A car made by `TrafficDensity` wanders unless a game sends it, and its record goes when its car does.
- After a live car has arrived, its record's next errand begins only when the car is a record again. A trip that goes on
  as a record keeps its time of arrival, so a car that was late is there at once.
- A virtual trip that waits for its route (POP-30) is where a direct trip would be, and jumps to its route when that is
  there, by some 25 m for each second it waited. Only records do so.
- 32 trips wait at most, and 600 nodes a tick are about 13 trips of 2 km a second in a grid. When a crowd sets out at
  once in a large town most of it goes direct: of 5,000 with trips of 2 km 43 got a route. A chunk that comes or goes
  ends the search under way, and that trip stays direct.
- In a town of 2,025 loaded junctions one plan of a car on a trip takes 0.2 ms, 0.5 at worst, in one tick; at most one
  is made every third tick. A car waits at most 3 ticks from when it may plan. One that stands near its line may not,
  and was 23 s without a plan at worst.

**Built, in review (cars that stop at the kerb, POP-25).** A car that is sent somewhere to stop pulls in to the kerb
within 30 m of the place, stands there as long as it was told to while the traffic drives by, and pulls out again when
there is a gap. A place is three free spots in a row: it swings in over the first, stands in the second and swings out
over the third, each over 9 m of road at 3 m/s and in about 5 s. It begins only if it would be over even if everybody
ahead stopped at once, and nobody else begins anything that would take that road, so no street locks for it. The flow
holds the spots, and the list of parked cars asks it. Towns without parking lanes, and trips that only pass, run as
before, bit for bit. Tests: `tests/kerb.rs`: 150 and 250 cars that drive from one stop to the next for 20 minutes, 12
towns, no touch and no lock; `one_that_begins_gets_over`: 2,000 random cases with emergency stops, 17,900 ways in and
out, each over within 8 s. That one, not the towns, shows that nobody may take the road of a car on its way over. Of
200 stops 184 found a place at the kerb where no spot was taken, 113 at a share of 0.2, 93 at 0.4 and 32 at 0.6. 22
cars at the kerb among 150 take 0.002 ms a tick more, in a 4-core container. Limits:
- It only drives forwards, so it needs three free spots in a row. In a full street it stops in its lane.
- It stands up to 30 m from where it was sent, in a one-way street on either side of it, whichever is nearer.
  `MemberPose` says where.
- One that waits for a gap in dense traffic may stand for long: 42 s behind a car every 3.7 s. Nobody lets it out.
- One that comes in holds up those behind it for some 5 s, and up to 8 s more where a queue stands.
- Somebody who stands in front of it half way over holds up the lane until they go, or until nobody looks after 20 s.
- Within about 15 m of a junction, and at the edge of a cell, there are no places.
- In a street of two lanes each way it gets over to the outer lane where there is a gap. One that is not there in time
  stops in its lane.
- It is a car of the traffic all the time: it counts among them, needs its record, and goes when it is far off. A record
  that dwells comes alive in the lane, driving, as before (POP-32).
- Lorries and buses stop in their lane. A car longer than 4.5 m keeps all three spots while it stands.
- Without `ParkedCars` there is no kerb, and that is not for online games yet (POP-26): there a car stops in its lane.
- A vehicle that somebody leaves within about 7 m before it keeps it at the kerb until that is gone.
- At the kerb `dwell_s` has no upper limit. One that stands for long still counts as a car of its district, so many of
  them empty the streets.
- While cells load, a car on its way may lose its place and take another, or stop in its lane.
- One on its way gives its place up for somebody who stands in its lane before it, and goes round them or stops there.

**Built, in review (parked cars that drive off, POP-31).** Now and then a parked car starts, pulls out when there is a
gap, and drives away in the traffic. `PopulationProfile::parked_leave_per_h` says how often one does; 0 is never, and
then everything runs as before, bit for bit. It is the same car: near a player the same entity, by
`euc_vehicles::take_path`, in one tick and within 0.001 mm; further off it gets an entity where the list has it. It waits
as a parked car until its whole way out is free, nobody is within 1.5 m of it, its street keeps three of four of the cars
that the hour wants, and its district has room for one more; if only that is missing, made cars that nobody sees go. The hook is `MemberHooks::drives_off`, which calls
`unparked` and `spawned` if a game does not say otherwise. Its spot stays empty for 2 minutes and then, unseen, takes
another car. Tests: `tests/leaving.rs`; `the_way_out_is_free`: 0.08 m at least to the car ahead, for every length, place
and bend; `one_that_begins_gets_over_from_the_list`: 2,000 random streets, 4,200 cars, each out within 6.2 s. Four cars
that wish to go and may not take 0.02 ms a tick, in a 4-core container. Limits:
- Nobody gets in: an empty car starts (POP-06). No lights or engine before it moves; a game can add them in
  `drives_off`, which runs in the tick before.
- It only drives forwards. One that is boxed in stays, so at a share of 0.6 far fewer leave than the rate says.
- In view a street loses up to a quarter of its cars and gets none back (POP-32). A piece of lane with one car may lose
  it, and one with two or three keeps all but one.
- Its tail goes up to 0.21 m over the outer edge of the parking lane as it leaves.
- Those that leave come on top of the traffic, up to 1.1 times the target.
- Where the traffic is full, one that wants to leave waits until a made car that nobody sees has gone. If somebody sees
  them all, it stays.
- At most four cars wish at a time, for 20 s each. That is 12 a minute at worst for all that are in reach, boxed-in ones
  too, so where many hundreds are parked fewer leave than the rate says.
- It starts without a sign, also for somebody 2 m beside it.
- After it has left, a car is as any made one: it wanders, and goes unseen.
- 256 spots are remembered. With more the first car may stand there again.
- Not for online games (POP-26). Nothing is saved.

**Built, in review (congestion, POP-20).** With `TrafficVehicles::measure_congestion` on, cars on trips keep out of full,
blocked and closed streets. Off, as it is at first, every town runs as before, to the bit. Each lane has its turn once a
second: the cars on it and their speeds go into two means over about 20 s, and the seconds that a lane costs more
than when it is free, 120 at most, are its `LaneGraph::congestion`, which routes already read. A game adds up to 600 s of
its own with `set_delay`, for a street that is closed. 150 cars in 16 junctions that all drive somewhere go 18 % faster
with it and 20 % more trips arrive (12 % and 10 % with lights); with one street blocked 28 % more arrive. They drive as
fast as a town that wanders. A tick of 150 cars takes no longer with it. Tests: `tests/congestion.rs`. Limits:
- Only cars that plan read it. A plan holds for up to 800 m, so a car that has one drives into a jam that came after. A
  car without a plan, as after a turn that it missed, goes where it likes, also into a closed street.
- Cars that wander do not read it.
- It knows what was, not what will be: it looks back about 20 s.
- Virtual cars are not counted, as they have no lane. Their routes read it.
- A red light counts as time that is lost, as it is.
- A game's delay goes with the cell and has to be set again when it comes back.

**Built, in review (green waves and forced phases, POP-19).** A `SignalPlan` may have an `offset_s`, which ties it to the
clock: its first phase gets green at that time in each cycle, and a phase that starts late, because the junction was not
empty, ends on time. `wave_offset_s` gives the offsets for a road with green after green. `force_phase` gives a phase
green out of its turn, through amber, red and an empty junction as always. Plans without an offset run as before, to the
bit. Greens that last while cars still come were measured and are not built: plain greens of 24 s do as well, and both
pass 6 to 14 % more than 12 s. Tests: `tests/lights.rs`: 150 cars, greens at most 6.2 s late in 20 minutes; eight cars
through five junctions without a stand, against 20. Limits:
- A green nobody uses runs its time.
- A wave fits one direction and plans with the same phases and speed limits. Each green starts late by the time the
  junction takes to empty, and a full road breaks the wave.
- An offset counts from when the game's lights began to run, so lights in two worlds agree only if they began together.
- `force_phase` is forgotten when the junction unloads and is not saved.

**Still to do.** Cars that steer by themselves (POP-14), traffic that parks for good (POP-32), parked cars online (POP-26), spawns hidden by buildings (POP-18), which
junctions have lights (POP-21), pedestrians, dispatch, schedules and
overrides (P5). Ambient events on `DistrictRules`, the `PopulationPlugin` and `SpawnBudget` come with the packages that
use them.

## Purpose and scope

Population makes the city live. It decides how many people and vehicles exist where and when,
spawns and despawns them around the player without visible popping, runs traffic rules and
signals, schedules daily routines (commuters, shop hours, nightlife), dispatches police, fire and
ambulance responses, drives the wanted-system hooks, simulates wildlife, and keeps 100k+ virtual
agents alive off-screen at low fidelity so the world stays consistent when the player returns.

It is the module that turns the README living-city target into budgets, tiers and code. The
2,000 active pedestrians and 800 active vehicles are the P7 (v3) figures. P5 (v2) is 1,000
pedestrians and 400 vehicles. It reaches those targets in steps that match the
[roadmap](../../archive/roadmap/README.md):

| Phase | Version | Active pedestrians | Active vehicles | Virtual agents | CPU budget (critical path) |
|---|---|---|---|---|---|
| P4 | v1 | 0 (no pedestrians) | 150 | Traffic only, ≈ 5k | ≤ 1 ms traffic simulation |
| P5 | v2 | 1,000 | 400 | ≈ 30k | ≤ 2 ms active agents, ≤ 0.5 ms virtual |
| P7 | v3 | 2,000 | 800 | 100k+ (500k per persistent online shard) | ≤ 2 ms active agents, ≤ 0.5 ms virtual (same budget at double the count) |

"Active" here means every spawned entity near the player across the Active, Reduced and Minimal
tiers below; P7 doubles P5's counts inside the same CPU budget, which is what v3's work buys.

**In scope**

- Population profiles: archetype mixes and densities by district, time of day, weather, day of week and events.
- Spawn/despawn management around streaming sources, with visibility-aware placement and despawn.
- Fidelity tiers: active (full brain), reduced, minimal, virtual (no entity), with promotion/demotion.
- Virtual agent simulation: schedules, coarse movement on lane/sidewalk graphs, persistence of notable agents.
- Traffic: signal control (`TrafficController`), right-of-way and junction rules, lane-change/merge policy, congestion model, parking.
- Schedules and routines: home/work/leisure activities, opening hours, district rhythms.
- Emergency services and police: incident creation, `ResponseDispatcher`, unit selection and routing, wanted-level hooks.
- Wildlife ecology: species habitats, herds/flocks, predator-prey behaviours at low cost.
- Spawn budgets per platform and per mode (`SpawnBudget`), memory and CPU accounting.
- Server-side population for online modes with relevancy-aware density.

**Out of scope (owned elsewhere)**

- Individual decisions and combat of spawned NPCs: [behavior](behavior.md).
- Path queries, lane geometry and local avoidance: [navigation](navigation.md) (population owns signal *states* and rules, navigation owns topology).
- Vehicle dynamics: [vehicles](../simulation/vehicles.md).
- Crime definitions and wanted-heat rules (gain, decay, `ReportIncident`): [gameplay-framework](../gameplay/gameplay-framework.md); population runs the response.
- Crowd rendering (GPU skinning, impostors): [character-rendering](../rendering/character-rendering.md).
- Character appearance content (outfits, faces): authored or harness-made files imported by [asset-pipeline](../assets/asset-pipeline.md); population picks variants from archetype tables.
- Mission-specific scripted crowds: [narrative-cinematics](../gameplay/narrative-cinematics.md), via population overrides.
- Persisting save games: [gameplay-framework](../gameplay/gameplay-framework.md) `SaveGame` stores population's serialised persistent agents.

## What to build

1. **`PopulationProfile` assets**: archetype tables (pedestrian, driver, vehicle model, wildlife species) with weights, density curves over 24 h, weather and event modifiers.
2. **`DistrictRules`**: painted district map (raster at 16 m plus polygon overrides) assigning profiles, traffic rules (speed culture, aggression, honk rate), police presence, and ambient events per district.
3. **Density field**: per-tick sampled target density (pedestrians/1,000 m² of sidewalk, vehicles/km of lane) for each region around streaming sources, combining district, clock, weather, player wanted level and scenario overrides.
4. **Spawn manager**: compares target vs actual density per 32 m spawn tile, picks spawn points (sidewalk graph nodes, lane positions, building entrances, parking) that are out of view, beyond a minimum distance and reachable; enqueues spawns as batched ECS commands.
5. **Despawn manager**: removes or virtualises agents that are far, occluded, not recently seen and not "notable", with hysteresis and per-tick caps.
6. **Fidelity tiers and transitions**: Active (entity + full brain), Reduced (entity + reduced brain), Minimal (entity + scripted motion, crowd impostor), Virtual (`VirtualAgent` record only); promotion/demotion keeps identity, position, activity and intent.
7. **`VirtualAgent` store**: SoA records for 100k+ agents (id, archetype, home/work, current activity, position on lane/sidewalk graph, schedule cursor, notability, flags) partitioned by cell.
8. **Virtual simulation**: low-rate (1 Hz) advancement of virtual agents along coarse routes and schedules, using precomputed travel times; aggregate traffic flow per lane segment for congestion.
9. **Schedules and activities**: activity templates (commute, work, shop, eat, party, sleep), location tags on buildings/POIs, opening hours, per-archetype daily schedule generator seeded per agent.
10. **`TrafficController`**: signal plans per junction (fixed-time with phases, coordinated "green waves"), pedestrian crossing phases, writes signal states into navigation's `LaneGraph` each tick.
11. **Traffic rules and driver model**: intelligent driver model (IDM) for car-following speed, MOBIL for lane changes, gap acceptance at junctions, yielding to emergency vehicles, reaction to player driving (horn, swerve, road rage via behaviour). Minimal-tier traffic follows a `KinematicPath` built here; Active and Reduced vehicles are driven by behaviour's driver task.
12. **Parking and vehicle lifecycle**: parked cars in the parking lanes of each street, by district and hour (POP-17); cars that stop at the kerb (POP-25); parked cars that drive off (POP-31); traffic that parks for good, and owners linked to virtual agents (POP-32).
13. **Incident and `ResponseDispatcher`**: incidents (crime, fire, crash, medical) created by gameplay's `ReportIncident`, behaviour's `CallPolice` events, or ambient generation; dispatcher selects units from virtual/active pools by ETA, spawns them out of view, routes them, assigns brain goals.
14. **Wanted-system hooks**: `set_wanted`, called by gameplay's wanted-heat rules with a level and last-seen position; population converts the level to a response (units, roadblocks, helicopters) using data tables, and reports line-of-sight loss back to gameplay, whose rules decay heat.
15. **Wildlife ecology**: species habitats (biome tags from terrain), herd/flock simulation (boids at low LOD), predator-prey events, time-of-day activity, spawn budgets separate from humans.
16. **Ambient events**: scheduled or random street events (street performer, accident, protest, police stop) as data-driven scenarios with participant roles.
17. **Notable-agent persistence**: agents the player interacted with (robbed, befriended, killed witness) get persistent records with memory and survive despawn and save/load.
18. **`SpawnBudget` and accounting**: per-platform caps on active entities by tier, spawns/despawns per tick, CPU and memory per tier, scaled dynamically from diagnostics frame-time pressure.
19. **Online mode population**: server-side density computed per player cluster with relevancy (no agent exists solely for one distant client), reduced density at high player counts, replication-friendly identities.
20. **Scenario overrides**: missions and cinematics can clear, freeze, fill or restyle an area's population via an override stack with priorities and timeouts.
21. **Debug and diagnostics**: density heatmaps (target vs actual), spawn/despawn markers, virtual agent overlay, signal phase viewer, dispatcher timeline, budget metrics.
22. **Agent surface**: query densities, spawn scenarios, set time/weather overrides for population, inspect virtual agents, run dispatcher drills (see Agent surface).
23. **City soak scenarios and benchmarks**: standard test city (4 km², P5) and flagship extract (16 km² dense core) with scripted player routes (walk, drive at 120 km/h, fly).

## How it works

### Fidelity tiers

Everything rests on one idea: an agent's cost tracks how much the player can perceive it. The
same identity moves between tiers; only its representation changes.

```text
          distance from nearest streaming source / visibility
 0 m ─────── 50 m ─────── 150 m ─────── 400 m ─────── 1.5 km ────────── whole world
 | Active          | Reduced        | Minimal         | Virtual (near)  | Virtual (far)
 | entity, Full    | entity, Reduced| entity, Minimal | record, 1 Hz    | record, 0.1 Hz
 | brain, ORCA LOD0| brain, LOD1    | lane/sidewalk   | coarse graph    | schedule-only
 | full anim       | reduced anim   | snap, impostor  | movement        | (teleport by ETA)
 P7 counts (ped / veh), totals 2,000 / 800 spawned:
 | ~300 / 150      | ~700 / 300     | ~1,000 / 350    | ~20k            | ~100k+
 P5 counts (ped / veh), totals 1,000 / 400 spawned:
 | ~200 / 100      | ~350 / 150     | ~450 / 150      | ~10k            | ~20k
```

- Thresholds are cvars and scale with `SpawnBudget`; distances are tested against all streaming
  sources ([world-partition](../world/world-partition.md) `StreamingSource`), and on-screen agents
  are held one tier higher than distance alone would give.
- **Promotion** (virtual → minimal → active) creates the entity at the virtual agent's current
  graph position, assigns appearance from its seed, hands the brain its activity as a goal, and
  places it on the nearest navmesh poly. **Demotion** writes position, activity and intent back to
  the record and despawns the entity. Hysteresis (20% distance band, 2 s minimum dwell) prevents
  thrashing at boundaries.

### Data flow per tick

```mermaid
flowchart TB
    CLK[time-weather: WorldClock, WeatherState] --> DF
    DR[DistrictRules + PopulationProfile] --> DF[Density field<br/>target per spawn tile]
    OV[Scenario overrides<br/>missions, events] --> DF
    WS[Wanted / incidents] --> RD[ResponseDispatcher]
    SRC[StreamingSources] --> SM
    DF --> SM[Spawn manager<br/>deficits, spawn points]
    ACT[Actual counts per tile] --> SM
    SM -->|batched spawn commands| ENT[Active/Reduced/Minimal entities<br/>Brain, Crowd, Vehicle]
    SM -->|promote / demote| VA[VirtualAgent store]
    VA -->|1 Hz / 0.1 Hz| VS[Virtual simulation<br/>schedules, coarse routes]
    RD -->|units| SM
    RD -->|goals| ENT
    TC[TrafficController] -->|signal states| LG[navigation LaneGraph]
    ENT -->|lane flow samples| CG[Congestion model] --> TC
    VS --> CG
```

Schedule placement (`PopulationSet`), all in the fixed `Tick` schedule:

| Set | Rate | Work |
|---|---|---|
| `Density` | 2 Hz (staggered by region) | Recompute target densities around sources |
| `Spawn` | every tick, capped | Fill deficits, process promotions (cap 40 spawns/tick client, cvar) |
| `Despawn` | every tick, capped | Remove surpluses, demotions (cap 60/tick) |
| `Traffic` | every tick | Signal phase updates, junction arbitration, IDM/MOBIL for minimal-tier vehicles |
| `Dispatch` | 4 Hz | Incidents, unit assignment, wanted response level |
| `Virtual` | 1 Hz near, 0.1 Hz far, sliced across ticks | Advance virtual agents |
| `Wildlife` | 4 Hz | Habitat spawning, herd/flock updates beyond Active tier |

Traffic runs inside `population_tick_on_lanes`, before the world's schedule: cars the game took leave,
what else is in the road is found, a car that is about to be struck leaves its path and joins that (POP-29),
signals and cars step, each vehicle's path and `MemberPose` are written, bodies come and go, the game hears of the
crashes, then tiers as for everybody. `vehicles.follow` moves the vehicles later in the same tick (POP-13), and
physics makes the blow of a crash.

### Density and spawning

- The **density field** is evaluated on a 32 m spawn-tile grid within 400 m of each streaming
  source. For each tile: `target = base_density(district, archetype) × time_curve(clock) ×
  weather_mod × event_mod × wanted_mod × budget_scale`, and capacity is the tile's sidewalk area
  or lane length (precomputed at cook time from navigation data).
- The **spawn manager** counts by district and places by area (a district's part of a leaf cell), for a
  tile holds about one car (POP-11). It takes areas a moving source heads for first, then the shortest of
  agents, and picks spawn points that are (a) outside every player's view frustum expanded by
  10°, or occluded by a cheap visibility test (precomputed cell PVS where available, else one
  raycast); (b) ≥ 25 m from players on foot, ≥ 80 m ahead of fast vehicles; (c) on a reachable
  poly/lane; (d) not inside another agent. Spawns are emitted as batched ECS commands (`spawn_batch`).
- **Pop-in avoidance for fast movement**: for sources moving ≥ 15 m/s, spawning biases toward the
  predicted position 3–5 s ahead along velocity and toward lanes the player is likely to take,
  using the same look-ahead as world-partition's predictive streaming.
- **Despawn** prefers agents that are behind the player, not seen for ≥ 5 s, not notable, and not
  part of an active incident. Agents in view are never despawned; at budget overflow they are
  demoted to Minimal instead.

### Virtual simulation

- Each virtual agent holds a schedule cursor (activity + start/end time) and a location on the
  coarse graph (sidewalk node or lane segment + offset). At 1 Hz (near) it advances along a
  precomputed route using the segment's travel time (including congestion factor); at 0.1 Hz (far)
  it only checks if its activity ended and, if so, teleports to the next activity location when the
  modelled ETA elapses.
- **Routes** for virtual agents use navigation's lane/sidewalk graph routing with cached results
  per (origin district, destination district) to avoid per-agent searches.
- **Long routes take several ticks** (POP-30, review). A step searches at most `route_nodes_per_tick` nodes (600). A trip
  whose route needs more goes direct, waits in a queue of 32, and is put on its route once that is found, as if it had
  had it from the beginning. `LaneRouter::kept` searches in parts, with the `LaneRoutes` that
  `population_tick_on_lanes` keeps in the world; `LaneRouter::new` and a game's own `CoarseRouter::route` give whole
  routes, as before.
- **Consistency rule**: whatever the player could have observed stays true. A car the player
  parked stays parked; a witness that fled keeps fleeing toward its destination in virtual form.
  Notable agents are never discarded, only virtualised.
- **Determinism**: virtual simulation is seeded per agent (`Rng` stream from agent id + world
  seed) and processed in id order, so replays and save/load produce the same city.

### Traffic

- **Signals**: each junction has a signal plan (phases, durations, pedestrian phases). The
  `TrafficController` runs fixed-time plans, with coordination offsets along arterials. Actuation (longer
  greens for a queue) was measured and does no better than a longer fixed green (POP-19). It writes `SignalState` into
  navigation's `LaneGraph` signal slots each tick.
- **Driver model** (Active and Reduced vehicles are driven by behaviour's driver task, which turns
  navigation's `lane_follow_target` into a `Drive` request that gameplay converts into
  `VehicleInput`; until POP-14 there are none, and every traffic car, whatever its tier, follows a
  `KinematicPath` that population builds from the `LaneGraph`, VEH-D7; population never writes
  `VehicleInput`):
  - Longitudinal: **Intelligent Driver Model** (Treiber, Hennecke, Helbing 2000) with per-district
    parameters (desired speed factor, time headway 1.0–1.8 s, max accel, comfortable decel).
  - Lane change: **MOBIL** (Kesting, Treiber, Helbing 2007) with politeness factor per driver archetype.
    Symmetric: no lane is kept to. A change is a length of road, and the car is on both lanes until it is done.
  - Junctions: gap acceptance with a critical gap of the time the car needs to be out (4–7 s for a car),
    reservation of its way through (claims) to keep cars apart, yield to emergency vehicles within 60 m (pull to lane edge).
- **Road users**: whatever is not a car of the flow is a road user: a box that moves, which each car looks for along its
  own way (POP-27).
- **Bodies**: within 80 m of a source its vehicle has a kinematic body, which the path moves; the flow does not know
  (POP-28).
- **Crashes**: a vehicle with a dynamic body that reaches such a car by the end of the next tick, and would change its
  speed by 1 m/s, takes it out of the flow. From then on it is a road user (POP-29).
- **Trips**: a car whose record travels drives there by a list of streets; one that misses a turn plans again (POP-23).
- **The kerb**: a car that stops takes three free spots in a row beside its lane. Pulling in and out is a change of
  lanes to and from the parking lane, begun only if it is over whatever the others do (POP-25).
- **Congestion**: per lane, a mean of the cars on it and their speeds, which gives navigation a route cost (POP-20).
  Virtual cars are not in it, as they have no lane, and the density field does not read it: a
  district has a number of cars to reach, so one that is not made in the jam is made round the corner, where it joins
  the queue. A jam keeps new cars out by itself, as each needs a gap.
- **Player interaction**: crashes create incidents; aggressive player driving triggers behaviour
  reactions (honk, swerve, road rage). Crash and horn sounds reach brains as audio's
  `GameplayLoudness` (from gameplay); near misses are `Stimulus` events from the population adapter.

### Emergency services, police and wanted hooks

```text
Gameplay crime/event ──► Incident { kind, pos, severity, witnesses }
                              │
             ResponseDispatcher (4 Hz)
                              │  response table: kind × severity × district → units
                              ▼
  candidate units: active on-duty units ▸ virtual units by ETA ▸ spawn at out-of-view station/road
                              │
       assign: unit brain goal (respond, search, pursue), route via navigation lanes, sirens
                              │
  wanted level (from gameplay heat) ──► escalation: patrols → pursuit → roadblocks → helicopter
```

- Gameplay-framework owns crime rules and wanted heat; population converts the wanted level to a response and handles
  logistics: which units, from where, how fast. Response tables are data (designers tune), e.g.
  "Wanted 3 in Downtown: 4 cars, 1 helicopter, roadblocks on arterials within 600 m of last seen".
- **Search**: when line of sight is lost, the dispatcher seeds a search area from the last seen
  position and velocity; units get EQS-driven search goals from [behavior](behavior.md).
- **Calls from civilians**: behaviour's `CallPolice` event (a civilian phones it in) becomes a
  `ReportIncident` here, with the caller as a witness.
- **Fairness**: units spawn out of view and arrive by plausible ETAs; no unit spawns within 80 m in
  front of the player. ETA floor per district stops instant responses.

### Wildlife

Habitats are cooked from terrain biome tags into a per-cell habitat map (cook-time data, no runtime
dependency on terrain). Species have density, group size, activity hours and flee distances. Near
the player, animals are Active entities with simple brains (graze, flee, hunt); beyond 150 m flocks
and herds run as cheap **boids** on the population tier; birds use navigation flight volumes only
when Active.

### Online modes

On the server, density is computed per **player cluster** (players within 300 m share a field) and
scaled down with cluster count so total server agents stay within the server `SpawnBudget`
(default ≤ 1,500 active agents for a 150-participant session, and full city density in persistent
online). Population entities replicate like
any others; [replication](../networking/replication.md) relevancy uses their tier as an importance
input. Clients never spawn authoritative population in online modes; they may spawn purely cosmetic
Minimal-tier crowds (`client`-only, non-interactive) where the game opts in.

### Memory

| Data | Size | Notes |
|---|---|---|
| `VirtualAgent` record | 64 B SoA | 100k → 6.4 MB; 500k flagship persistent online shard → 32 MB |
| Notable agent extension | 256 B | Memory of player interactions; ≤ 10k |
| Density/capacity grids | ≈ 4 KB per cell | Cook-time capacity + runtime target |
| Signal plans and congestion | ≈ 1 KB per junction | Flagship ~40k junctions → 40 MB, cell-streamed |
| Schedule templates and profiles | ≈ 2 MB | Resident |

Budget: ≤ 96 MB resident on the flagship client (`MemTag::Population`), excluding spawned entity components.

## Public API sketch

Signatures only. Canonical names owned here: `PopulationProfile`, `DistrictRules`,
`TrafficController`, `SpawnBudget`, `VirtualAgent`, `ResponseDispatcher`.

```rust
// ---------- Identity and tiers ----------
/// Stable identity of a population member across tiers, saves and network.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct AgentId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub enum PopTier { Active, Reduced, Minimal, Virtual }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum AgentKind { Pedestrian, Vehicle, Wildlife, ServiceUnit }

/// Component on every spawned population entity.
#[derive(Component, Clone, Debug, Reflect)]
pub struct PopulationMember {
    pub id: AgentId,
    pub kind: AgentKind,
    pub tier: PopTier,
    pub archetype: ArchetypeId,
    pub notable: bool,
    pub appearance_seed: u64,              // copied from VirtualAgent.seed; character-rendering's request
    pub activity: ActivityRef,
    pub last_seen_tick: u64,               // last tick any player could see it
}

// ---------- Profiles and districts ----------
#[derive(Clone, Debug, Reflect)]
pub struct PopulationProfile {
    pub name: Name,
    pub archetypes: Vec<WeightedArchetype>,     // pedestrians, drivers, vehicle models, species
    pub density_ped_per_1000m2: Curve24h,       // per hour of WorldClock
    pub density_veh_per_km: Curve24h,
    pub weather_mods: SmallVec<[(WeatherKind, f32); 6]>,
    pub weekday_mods: [f32; 7],
}

#[derive(Clone, Debug, Reflect)]
pub struct DistrictRules {
    pub id: DistrictId,
    pub profile: AssetRef<PopulationProfile>,
    pub driver: DriverParams,                  // IDM/MOBIL parameters, aggression, honk rate
    pub police_presence: f32,                  // patrol density multiplier
    pub response_eta_floor_s: f32,
    pub ambient_events: Vec<AssetRef<AmbientEventAsset>>,
}

/// Resource: district raster + polygon overrides.
pub struct DistrictMap { /* 16 m raster per cell, overrides */ }
impl DistrictMap {
    pub fn district_at(&self, pos: WorldPos) -> DistrictId;
    pub fn rules(&self, id: DistrictId) -> &DistrictRules;
}

// ---------- Budgets ----------
#[derive(Clone, Debug, Reflect)]
pub struct SpawnBudget {
    pub max_spawned: TierCounts,               // per tier, peds and vehicles separately
    pub max_virtual: u32,
    pub spawns_per_tick: u16,
    pub despawns_per_tick: u16,
    pub cpu_ms_active: f32,                    // P5/P7: 2.0
    pub cpu_ms_virtual: f32,                   // P5/P7: 0.5
    pub dynamic_scale: f32,                    // 0.5..=1.0, lowered under frame-time pressure
}

#[derive(Clone, Copy, Debug, Default, Reflect)]
pub struct TierCounts { pub active: u16, pub reduced: u16, pub minimal: u16 }

impl SpawnBudget {
    pub fn for_phase(preset: BudgetPreset) -> SpawnBudget;   // P4, P5, P7, Server
}

// ---------- Virtual agents ----------
/// Off-screen record. Stored SoA inside VirtualAgentStore; this is the logical view.
#[derive(Clone, Debug, Reflect)]
pub struct VirtualAgent {
    pub id: AgentId,
    pub kind: AgentKind,
    pub archetype: ArchetypeId,
    pub seed: u64,                             // appearance and schedule seed
    pub home: PlaceId,
    pub work: Option<PlaceId>,
    pub location: GraphLocation,               // sidewalk node or (LaneId, offset)
    pub activity: ActivityRef,
    pub schedule_cursor: u16,
    pub flags: VirtualFlags,                   // Notable, OnDuty, InIncident, Parked
}

pub struct VirtualAgentStore { /* per-cell SoA columns */ }
impl VirtualAgentStore {
    pub fn get(&self, id: AgentId) -> Option<VirtualAgent>;
    pub fn in_cell(&self, cell: CellId) -> impl Iterator<Item = AgentId> + '_;
    pub fn len(&self) -> usize;
    pub fn mark_notable(&mut self, id: AgentId, reason: NotableReason);
}

// ---------- Traffic ----------
/// Resource: owns signal plans and writes navigation LaneGraph signal states each tick.
/// Built in POP-02 except where a line names another package.
pub struct TrafficController { /* junction plans, phase timers */ }
impl TrafficController {
    pub fn plan(&self, junction: JunctionId) -> Option<&SignalPlan>;
    pub fn set_plan(&mut self, junction: JunctionId, plan: SignalPlan) -> Result<(), PopulationError>;
    pub fn force_phase(&mut self, junction: JunctionId, phase: usize, duration_s: f32) -> Result<(), PopulationError>; // missions, emergencies
    // On `TrafficFlow`, not here (POP-20): `measure_congestion`, `set_delay`, and `congestion`: 0 free .. 1 jammed.
    /// One fixed tick. Green waits until `flow` has no car in the junction.
    pub fn update(&mut self, lanes: &mut LaneGraph, flow: &TrafficFlow);
}

/// Arms of a junction, 0 to 63.
pub struct ArmSet(u64);
impl ArmSet {
    pub const fn none() -> Self;
    pub fn with(self, arm: u8) -> Option<Self>;
    pub fn of(arms: &[u8]) -> Option<Self>;
    pub fn has(self, arm: u8) -> bool;
    pub fn iter(self) -> impl Iterator<Item = u8>;
}
/// The arms that have green together. They may cross: cars give way to each other.
pub struct SignalPhase { pub arms: ArmSet, pub green_s: f32 }
/// No phases (`SignalPlan::none()`): no lights. With an offset it is tied to the clock.
pub struct SignalPlan { pub phases: Vec<SignalPhase>, pub offset_s: Option<f32> }
/// The offset of a junction so far along a road, for green after green at that speed.
pub fn wave_offset_s(along_m: f32, speed_mps: f32) -> f32;

/// The cars that follow the lanes, ascending by id.
pub struct TrafficFlow { /* cars and the step's scratch */ }
impl TrafficFlow {
    pub fn insert(&mut self, lanes: &LaneGraph, car: TrafficCar) -> Result<(), PopulationError>;
    pub fn remove(&mut self, id: AgentId) -> bool;
    pub fn pose(&self, lanes: &LaneGraph, id: AgentId) -> Option<TrafficPose>;
    pub fn occupies(&self, junction: JunctionId) -> bool;
    pub fn at_end(&self) -> &[AgentId];
    pub fn lost(&self) -> &[AgentId];
    pub fn step(&mut self, lanes: &LaneGraph);
}

/// Resource: both, in the order they must run.
pub struct Traffic { pub signals: TrafficController, pub flow: TrafficFlow }

/// What a traffic member drives, and how (POP-13).
pub struct TrafficModel { pub vehicle: AssetId, pub driver: DriverParams }
/// Resource: the signals, the cars and the vehicles they are.
pub struct TrafficVehicles { /* traffic, the table, a run for each live car */ }
impl TrafficVehicles {
    pub fn new(tick_hz: u32, models: BTreeMap<ArchetypeId, TrafficModel>) -> Result<Self, PopulationError>;
    pub fn flow(&self) -> &TrafficFlow;
    pub fn signals(&self) -> &TrafficController;
    pub fn signals_mut(&mut self) -> &mut TrafficController;
}
/// `population_tick` with routes and traffic on `lanes`.
pub fn population_tick_on_lanes(world: &mut World, tick: u64, lanes: &mut LaneGraph, jobs: Option<&JobSystem>);

// ---------- Incidents and response ----------
#[derive(Clone, Debug, Reflect)]
pub struct Incident {
    pub kind: IncidentKind,                    // Crime, Fire, Crash, Medical, Custom
    pub pos: WorldPos,
    pub severity: u8,
    pub instigator: Option<Entity>,
    pub witnesses: SmallVec<[AgentId; 8]>,
}

#[derive(Event, Clone, Debug, Reflect)]
pub struct ReportIncident(pub Incident);

/// Resource: assigns service units to incidents and wanted responses.
pub struct ResponseDispatcher { /* incidents, units, response tables */ }
impl ResponseDispatcher {
    pub fn report(&mut self, incident: Incident) -> IncidentId;
    pub fn resolve(&mut self, id: IncidentId);
    /// Called by gameplay-framework's wanted-heat rules; level and last-seen drive escalation.
    pub fn set_wanted(&mut self, target: Entity, level: u8, last_seen: Option<WorldPos>);
    pub fn units_for(&self, id: IncidentId) -> &[AgentId];
}

// ---------- Overrides ----------
#[derive(Clone, Debug, Reflect)]
pub struct PopulationOverride {
    pub area: OverrideArea,                    // sphere, polygon, DataLayer
    pub mode: OverrideMode,                    // Clear, Freeze, Scale(f32), Profile(AssetRef<PopulationProfile>)
    pub priority: i16,
    pub timeout_s: Option<f32>,
}

pub struct PopulationOverrides { /* stack */ }
impl PopulationOverrides {
    pub fn push(&mut self, o: PopulationOverride) -> OverrideId;
    pub fn pop(&mut self, id: OverrideId);
}

// ---------- Plugin and errors ----------
pub struct PopulationPlugin { pub budget: SpawnBudget, pub mode: PopulationMode } // SinglePlayer, ServerAuthoritative, CosmeticClient
impl EnginePlugin for PopulationPlugin { /* resources, systems in PopulationSet, agent surface */ }

#[derive(thiserror::Error, Debug)]
pub enum PopulationError {
    #[error("unknown district {0:?}")]
    UnknownDistrict(DistrictId),
    #[error("no valid spawn point near {0:?}")]
    NoSpawnPoint(WorldPos),
    #[error("population budget exceeded: {0}")]
    BudgetExceeded(&'static str),
    #[error("virtual agent {0:?} not found")]
    NoSuchAgent(AgentId),
}
```

## Data formats and schemas

- **Population profile asset** (RON): archetype weights, 24-hour density curves (24 control points),
  weather and weekday modifiers, and the share of parking spots that are taken, by the hour. Validated: weights sum > 0, curves within [0, 4] × base.
- **District map** (`.mdist`, per cell): 8 × 8 raster of `DistrictId` (16 m) plus polygon overrides;
  painted in world-editor (studio), cooked by a population `Processor`.
- **Spawn capacity data** (`.mpopcap`, per cell): per 32 m spawn tile, sidewalk area, lane length by
  type, spawn point list (sidewalk nodes, lane slots, entrances), PVS-lite visibility
  bits. Cooked from navigation artifacts and building data.
- **Habitat map** (`.mhab`, per cell): species habitat weights cooked from terrain biome tags.
- **Schedule templates** (RON): activity sequences per archetype with time windows and place tags;
  **place catalogue** (`PlaceId` → location, tags, opening hours) cooked from procgen city layout and
  authored POIs.
- **Signal plans** (RON source, cooked per cell): phases (lane connector sets, pedestrian crossings,
  durations), offsets; defaults generated by junction type and editable per junction.
- **Response tables** (RON): `(IncidentKind, severity or wanted level, district class) → units, ETA
  floor, escalation steps`.
- **Ambient event assets**: roles, participant archetypes, trigger conditions, BT references for roles.
- **Persistence**: `PopulationSave { world_seed, virtual_agents_notable: [VirtualAgent + memory],
  parked_player_vehicles, active_incidents, clock_tick }` serialised via `euc_reflect` into
  [gameplay-framework](../gameplay/gameplay-framework.md) `SaveGame`. Non-notable agents are
  regenerated from seeds, so saves stay small (≤ 3 MB at P7).
- **Network**: spawned population entities replicate through normal ECS replication
  ([replication](../networking/replication.md)); `PopulationMember.tier` is exposed as a relevancy
  importance hint. Virtual agents never replicate. Signal states replicate as a compact per-cell
  phase vector (≤ 64 bits per junction, only on change).
- **CVars owned**: `pop.tier_distances_m` ([50,150,400,1500]), `pop.spawns_per_tick` (40),
  `pop.despawns_per_tick` (60), `pop.min_spawn_dist_m` (25 on foot / 80 ahead in vehicle),
  `pop.density_scale` (1.0), `pop.virtual_hz_near` (1.0), `pop.virtual_hz_far` (0.1),
  `pop.signal_actuation` (true), `pop.budget_preset` (`P5` / `P7` / `Server`), `pop.debug_heatmap` (off).

## Integration points

| Module | Population consumes | Population provides |
|---|---|---|
| [navigation](navigation.md) | `LaneGraph` (routes, `lane_follow_target`, signal slots), sidewalk graph, `NavMesh::random_point` and reachability for spawn points, `Crowd` LOD | Signal states via `LaneGraph::set_signal_state`; congestion cost per lane |
| [behavior](behavior.md) | `Brain`, `AiLod`, brain assets per archetype, `Stimulus`, `CallPolice` events (each becomes an incident); the driver task for Active and Reduced vehicles | Goals from schedules and dispatch (blackboard keys), tier changes mapped to `AiLod`, incidents from `CallPolice` |
| [vehicles](../simulation/vehicles.md) | `make_vehicle`, `spawn_vehicle`, `spawn_standing_vehicle`, `vehicle_pose`, `vehicle_velocity`, `give_path_body`, `take_path_body`, `take_path`, `leave_path`, `can_follow_path`, fidelity LOD control, `VehicleCapabilities`, `VehicleTelemetry` (speed for IDM) | `KinematicPath` for Minimal-tier traffic (VEH-D7); fidelity requests; parked cars |
| [world-partition](../world/world-partition.md) | `StreamingSource`, `CellId`/`CellState`, `DataLayer` (mission overrides), `SpatialQuery` | Per-cell population data registered as cell content |
| [time-weather](../world/time-weather.md) | `WorldClock`, `WeatherState` | — |
| [gameplay-framework](../gameplay/gameplay-framework.md) (L4) | Its wanted-heat and crime rules call `ResponseDispatcher::set_wanted` and emit `ReportIncident`; `SaveGame` storage | `PopulationSave`; notable-agent records; dispatcher state |
| [narrative-cinematics](../gameplay/narrative-cinematics.md) (L4) | — | `PopulationOverrides` for missions and cinematics; `force_phase` for staged traffic |
| [character-rendering](../rendering/character-rendering.md) | — | ECS data only: `PopulationMember.tier` and `appearance_seed` let it build `CrowdRenderBatch`es (no crate dependency) |
| [replication](../networking/replication.md) | — | No crate edge: gameplay registers population components for replication and reads `PopulationMember.tier` in its `RelevancyPolicy` |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor` | District, capacity, habitat, place and signal cook processors |
| [diagnostics](../core/diagnostics.md) | `DebugDraw`, `Metrics`, `BudgetMonitor`, frame-time pressure | `euc.population.*` spans and metrics |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | — (`RemoteConfig` overrides `pop.*` cvars; no crate edge) | Density, spawn-failure and budget metrics for its heatmaps |
| world-editor (studio) | — | District painting, signal plan editing, density preview via agent surface |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `pop.*` commands |

**Interface requests**

- **navigation**: a cooked per-cell spawn capacity export (sidewalk area and lane length per 32 m
  tile) from the nav cook, so population's processor does not re-derive it.
- **vehicles**: a cheap "physics off, kinematic along lane" mode for Minimal-tier vehicles with a
  seamless switch to full dynamics on promotion (state: speed, lane offset, wheel spin phase).
- **gameplay-framework**: own the wanted-heat rules and call `ResponseDispatcher::set_wanted`;
  emit `ReportIncident` for crimes, crashes and fires.
- **world-partition**: expose a cheap per-source predicted position 3–5 s ahead (already computed
  for predictive streaming) on `StreamingSource`.
- **character-rendering**: read `PopulationMember` (tier, appearance seed) from ECS extract for crowd
  batching; no API needed from population.

## Performance budgets

Measured on the console-baseline machine (README §2.1). Phase targets follow the
[roadmap](../../archive/roadmap/README.md): P5 (v2) 1,000 pedestrians and 400 vehicles; P7 (v3) 2,000 and
800, both within ≤ 2 ms CPU for active-agent population work and ≤ 0.5 ms for virtual agents.
"Population work" here is this crate's systems (density, spawn/despawn, traffic, dispatch,
Minimal-tier movement, virtual sim); brain decide time is budgeted in [behavior](behavior.md) and
crowd/path time in [navigation](navigation.md).

Target is P5 (v2) unless the row says otherwise.

| Metric | Target | P7 target | Hard limit | How measured |
|---|---|---|---|---|
| Spawned pedestrians near player (all near tiers) | 1,000 | 2,000 | — | City soak, densest district |
| Spawned vehicles near player | 400 | 800 | — | City soak, rush hour |
| Virtual agents simulated | ≈ 30k | 100k+ | — | Soak |
| Population CPU, active agents (worker time across 14 workers; critical-path share in README §2.3) | ≤ 2.0 ms | ≤ 2.0 ms | 2.5 ms | `euc.population.*` spans excluding `Virtual` |
| Virtual simulation CPU | ≤ 0.5 ms | ≤ 0.5 ms | 0.8 ms | `euc.population.virtual` span |
| Minimal-tier vehicles: car following and movement, 150 vehicles (lane changes with POP-15) | ≤ 0.15 ms | ≤ 0.3 ms (350 vehicles) | 0.3 ms | `bench_minimal_traffic` |
| Cars that see 64 road users, 150 vehicles | ≤ 0.1 ms | — | 0.2 ms | `bench_road_users` |
| Parked cars: the list and the bodies, 2,000 spots within 400 m | ≤ 0.1 ms | — | 0.2 ms | `bench_parked_cars` |
| Bodies of traffic near two sources, about 30 of 150 cars: population and the world's tick | ≤ 0.06 ms | — | 0.12 ms | `bench_traffic_bodies` |
| Virtual simulation while a crowd sets out, 5,000 vehicles, trips of 2 km, 2,025 junctions | ≤ 0.5 ms | — | 0.8 ms | `bench_virtual_routes` |
| Trips: what 150 cars on trips take more than wandering ones, 2,025 junctions | ≤ 0.05 ms | — | 0.15 ms | `bench_trips` |
| Watching 64 bodies for a crash | ≤ 0.015 ms | — | 0.03 ms | `bench_crash_watch` |
| Signal controller update, 2k junctions in range | ≤ 0.05 ms | ≤ 0.05 ms | 0.1 ms | `bench_signals` |
| Spawn cost per pedestrian (commands + setup, amortised) | ≤ 20 µs | ≤ 15 µs | 40 µs | `bench_spawn_ped` |
| Spawns per tick (client) | ≤ 40 | ≤ 40 | 60 | cvar + metric |
| Visible pop-in events (spawn/despawn inside view, per hour of scripted drive at 120 km/h) | 0 | 0 | 0 | Verification bot with frustum checker |
| Density error, densest district (actual vs target, 30 s window) | ≤ 15% | ≤ 10% | 25% | `euc.population.density_error` (permille): over 60 counts in 30 s, abs(sum of live − sum of target) / sum of target, of the district with the most a km among those that want 10 or more |
| Police first unit arrival vs ETA floor | ≥ floor, ≤ floor + 20 s | same | — | Dispatcher drill test |
| Population memory (excl. entity components) | ≤ 48 MB | ≤ 96 MB | 128 MB | `MemTag::Population` |
| Server: persistent online shard virtual agents | — | 500k at ≤ 1.0 ms/tick (60 Hz) | 1.5 ms | Server soak |
| P4 (v1) traffic: 150 vehicles on the lanes, without bodies: signals, cars, paths and tiers (`euc_vehicles` has its own row) | ≤ 1 ms | — | 1.5 ms | `bench_traffic_vehicles` |
| Traffic made to the density on a drive at 120 km/h, 150 vehicles, 2k junctions | ≤ 0.5 ms | — | 1 ms | `bench_traffic_density` |
| Allocations on per-tick paths | 0 | 0 | 0 | allocation-counting harness |

## Open-source starting points

Verify current versions at implementation time. The traffic *algorithms* are published models;
the city simulator is in-house.

| Library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| SUMO | latest stable | Reference only | Check IDM/MOBIL numbers and signal plans against a known traffic simulator | Eclipse Public Licence 2.0, not MIT/Apache/BSD/zlib. Java, not a runtime we can link. Does not model 100k virtual agents inside a game tick | Do not depend on it. Reimplement IDM (Treiber, Hennecke, Helbing 2000) and MOBIL (Kesting, Treiber, Helbing 2007) in this crate |
| Recast/Detour | — | — | Not used here | Navigation owns the navmesh | Crowd steering stays in [navigation](navigation.md) |
| `euc_math` `Rng` | in-engine | 0 | Per-agent streams (`agent id` + world seed) | — | Keep |

No permissive crate runs a living city at the P5 (v2) counts of 1,000 pedestrians and 400
vehicles, or the P7 (v3) counts of 2,000 and 800, with a virtual tier beside them. v1 ships
in-house.

## Everything needed to be fully operational

- **P4 content**: road traffic (cars and trucks), capped at 150 active vehicles.
- **P5 content**: a 4 km² city with districts, sidewalks, place catalogue, pedestrian archetypes, response tables, one ambient event.
- **P7 content**: the same rules on a dense extract that can hit 2,000 / 800, plus a wildlife habitat map.
- **Editor**: district paint and signal-phase preview in world-editor (studio), via `pop.*`.
- **Soak routes**: walk, 120 km/h drive, flight. Verification owns the bots; this crate owns the density metrics they assert.
- Crate `AGENT.md` with the tier table and the "virtual agents do not replicate" rule.

### Definition of done

- [ ] P4 (v1): 150 vehicles, signals, ≤ 1 ms traffic CPU, no pedestrians.
- [ ] P5 (v2): 1,000 pedestrians and 400 vehicles, virtual tier ≤ 0.5 ms, zero in-view pops on the drive route.
- [ ] P7 (v3): 2,000 pedestrians and 800 vehicles inside the same 2.0 ms / 0.5 ms budgets; 100k+ virtual agents.
- [ ] Notable agents round-trip through `SaveGame`. Non-notable agents regenerate from seeds.
- [ ] `#![forbid(unsafe_code)]`.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | IDM does not produce negative gaps; MOBIL changes lanes only when the incentive exceeds the politeness threshold | Fixture set |
| Unit | Hysteresis: an agent inside the 20% band does not change tier for 2 s | Zero flips |
| Property | Density field is zero where an override `Clear` applies, regardless of clock | 1k random clocks |
| Determinism | 10k virtual ticks, two worker counts | Identical notable-agent hashes |
| Integration | Promote then demote keeps `AgentId`, position and activity | Exact |
| Soak | Scripted 120 km/h drive, P5 counts | 0 in-view pops; density error ≤ 15% |
| Soak | Same route at P7 (v3) counts | 0 pops; density error ≤ 10%; CPU hard limits hold |
| Perf | Budget table in Performance budgets | Hard limits block merge |
| Dispatcher | Drill: first unit arrives between the ETA floor and floor + 20 s | 20 scripted incidents |

## Implementing with AI

### Task slicing (in order)

1. **Profiles, districts, density field** (no spawning). Gate: density unit tests.
2. **P4 traffic**: 150 vehicles, IDM/MOBIL, signals. Gate: P4 CPU row.
3. **Virtual store and 1 Hz / 0.1 Hz sim**. Gate: determinism test.
4. **Spawn, despawn, tiers, hysteresis**. Gate: promote/demote integration.
5. **Pedestrians at P5 caps** wired to behaviour LOD. Gate: P5 soak.
6. **Dispatcher and wanted hooks**. Gate: drill.
7. **Schedules, persistence, overrides**. Gate: save round-trip.
8. **P7 caps** without raising the 2 ms budget (SoA virtual store, tighter Minimal movement). Gate: P7 soak.
9. **Agent surface and heatmaps**.

### Invariants

1. Virtual agents never replicate and never get a `Brain`.
2. Spawns happen out of view, past `pop.min_spawn_dist_m`.
3. Counts in the header table are phase-scoped: P5 (v2) is 1,000 / 400, P7 (v3) is 2,000 / 800.
4. No allocation on the per-tick density and signal paths.
5. `#![forbid(unsafe_code)]`.
6. This crate does not pathfind; it calls navigation.

### Known traps

- Simulating every virtual agent at 60 Hz. Near virtual is 1 Hz, far is 0.1 Hz.
- Using entity id as the appearance seed (ids change). Use `VirtualAgent.seed`.
- Raising P5 caps to the P7 numbers because a bench looks better.

### Human review required

Wanted-level tables, any change to the phase caps, and replication of a new population component.

## Agent surface

Registered under `pop.` with [engine-mcp](../ai-tooling/engine-mcp.md). Reads need `world.read`; mutations need `world.write`; `pop_heatmap` needs `world.read`: it returns the values per tile, and its optional PNG (one grey byte a tile, at most 128 × 128) is a view of the same values (POP-05; `reviews/done-sweep/batch40-ruling-a.md`). Invariants exposed via `surface.invariants {namespace: "pop"}`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `pop.density` | `{cell}` | `{target, actual, error}` | None |
| `pop.budget` | — | `{preset, spawned, virtual, cpu_ms}` | None |
| `pop.agent` | `{id}` | `{tier, activity, seed, pos}` | None |
| `pop.override` | `{override}` | `{id}` | Pushes a `PopulationOverride` |
| `pop.clear_override` | `{id}` | `{ok}` | Pops it |
| `pop.incident` | `{kind, pos, severity}` | `{incident}` | Runs the dispatcher |
| `pop.set_clock` | `{hour}` | `{ok}` | Test-only density clock override |
| `pop.heatmap` | `{kind}` | `{image_id}` | Values per tile, and a grey PNG on request |

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P4 | Traffic only: 150 vehicles, signals, parking, ≤ 1 ms | The city needs people |
| v2 | P5–P6 | Pedestrians, schedules, police, wildlife. 1,000 pedestrians and 400 vehicles. Counts stay flat through P6 | Flagship density doubles inside the same CPU budget |
| v3 | P7 | 2,000 pedestrians and 800 vehicles, 100k+ virtual agents, 500k per persistent shard, same 2.0 ms / 0.5 ms | — |

## Risks and open questions

- **Same CPU at double density (v3).** Mitigation: Minimal vehicles stay kinematic, virtual agents stay SoA and coarse, brains stay in behaviour's budget. If the P7 soak misses, drop LOD2 render work first (character rendering), not the sim rate.
- **Signal authority online.** Clients must not locally invent phases. Mitigation: replicate the per-cell phase vector already described in Data formats.
- **Wanted rules** owned by gameplay can demand more units than `SpawnBudget`. Mitigation: dispatcher clamps to the budget and reports the shortfall.
- **Interface requests** already recorded under Integration points (nav capacity export, kinematic vehicles, wanted API, predicted streaming position, appearance seed on the entity).
- **Proposed:** no new module.
- **Open question:** should wildlife share the pedestrian cap or a separate one? Current lean: separate, inside `SpawnBudget`, so a forest does not steal the 1,000 (P5) or 2,000 (P7) pedestrian slots.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| POP-D1 | Four tiers, one identity | Cost follows what the player can see; promotion keeps the person | Separate "crowd" and "NPC" systems |
| POP-D2 | P5 (v2) 1,000 pedestrians and 400 vehicles; P7 (v3) 2,000 and 800; same 2 ms / 0.5 ms | Matches the roadmap and README living-city row | One cap for every phase |
| POP-D3 | Virtual agents are data, not entities, and do not replicate | 100k+ entities would break the replication budget | Replicate everyone at low rate |
| POP-D4 | IDM + MOBIL in-house | Permissive, tiny, and enough for background traffic | Link SUMO (EPL, out of process) |
| POP-D5 | Non-notable agents regenerate from seeds | Saves stay ≤ 3 MB at P7 | Persist every virtual agent |
| POP-D6 | Spawns out of view only | The drive soak requires zero pop-in | Spawn at the density target even on camera |
| POP-D7 | Server density is per player cluster, not per client | Online cities must not spawn a private crowd for each player | Cosmetic client-side crowds in the persistent mode |
| POP-D8 | A far parked car is a list entry, a near one a vehicle, and both follow from the seed | Hundreds stand in view; only those in reach need a body; nothing to save | An entity each; a cap that leaves streets bare; records |
| POP-D9 | The flow sees road users as boxes, by itself | It holds each car's place and speed already; what crosses has no lane | Wait for behaviour's driver task; project everything onto lanes |
| POP-D10 | Near traffic cars are kinematic bodies on their paths | The flow stays the only one that says where a car is; people, shots and cars meet it | Simulated cars with a driver each; ghosts |
| POP-D11 | A car's route is a list of streets, and a turn is never waited for | Ids of lanes do not last, and no street can lock for a route | Lanes kept by id; cars that stop until they are let over |

