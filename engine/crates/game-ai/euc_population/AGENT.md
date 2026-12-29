# euc_population

Population for the living city: profiles, districts and the density field (POP-01), streamed
district and capacity payloads (POP-10), the virtual agent store and its coarse simulation
(POP-03), tiers and the plugin (POP-04), the `pop_*` agent surface (POP-05), cars and signals on the
lane graph (POP-02), those cars as vehicles (POP-13), made to the districts' density (POP-11), and later pedestrians and dispatch. Spec:
`docs/game-engine/modules/game-ai/population.md`. Build spec:
`docs/game-engine/build/game-ai/population.md`.

- L3, shared, ships: a dedicated server links it (`xtask check-server`). It depends on
  `euc_world` (leaf cells, the grid) and `euc_weather` (`WorldClock`, `WeatherKind`, `Curve24h`)
  and `euc_nav` (the lane graph virtual agents route on) and `euc_vehicles` (traffic's cars) through
  peer edges in `engine/layers.ron`, and never on rendering, audio or navigation's bake. It does not
  pathfind: routes come from navigation through a `CoarseRouter`,
  long ones in parts, at most `route_nodes_per_tick` nodes in a step (POP-30).
- Fidelity tiers, distances from the nearest streaming source (P7 counts, pedestrians / vehicles):

  | Tier | Distance | Representation | P7 counts |
  |---|---|---|---|
  | Active | 0–50 m | entity, full brain | ~300 / 150 |
  | Reduced | 50–150 m | entity, reduced brain | ~700 / 300 |
  | Minimal | 150–400 m | entity, scripted motion | ~1,000 / 350 |
  | Virtual (near) | 400 m–1.5 km | record, 1 Hz | ~20k |
  | Virtual (far) | beyond | record, 0.1 Hz | ~100k+ |

- Virtual agents never replicate and never get a `Brain`. The `VirtualSim` steps only
  `PopTier::Virtual` records; per-agent randomness is an `Rng` stream from the agent's seed and
  errand cursor, writes happen in id order, so the result does not depend on worker count
  (`tests/virtual_sim.rs`, the gate). Spawned members replicate like any
  entity; their tier is a relevancy hint.
- Deterministic from seed and clock: `BTreeMap` and sorted vectors only, no wall clock, no
  unseeded RNG. The per-tick density path does not allocate once warm
  (`tests/density_alloc.rs`), nor does a warm virtual step (`tests/virtual_alloc.rs`).
- Live members carry `PopulationMember` and `MemberPose`; a game gives them a body through
  `MemberHooks`. Promotion happens only out of every source's view and demotion never in view
  (`tests/tiers.rs`); a member keeps its `AgentId` and seed for life.
- Traffic (`src/traffic.rs`, `src/junctions.rs`, `src/signals.rs`) is a model with no entities. Keep it
  so that nothing but the model holds two cars apart: every acceleration comes from where all cars were
  when the tick began, and there is no clamp. If two overlap, find out why; do not push them apart. In a
  junction claims keep them apart, not the lights: a car claims its way before it is too near to stop
  and keeps it until its rear is past the place it shares with the other way. Once its front has crossed
  the line another car may start in behind it, but may never drive faster than it can stop before that
  place, whatever the first one does. A guess may decide when it starts, never whether it is safe. A car that is held must
  be able to stop at 3 m/s², or it counts as one that cannot and runs the light; so its line counts even
  with a car in front. After a change to the model run `tests/traffic.rs`; its overlap check is its own,
  not the flow's.
- `src/traffic_vehicles.rs` makes the cars vehicles. The flow holds the place, the `KinematicPath` only
  draws it: each tick's speed is the way left to the flow's place, so a path is never patched to put a
  vehicle right. Nobody comes or goes in view (`tiers::unseen`), at the place on the lane too. If two
  vehicles touch in a bend, report where; do not widen the gaps. Tests: `tests/traffic_vehicles.rs`.
- `src/traffic_density.rs` makes cars to the density field. It counts by district and only places by area. A
  record it makes is in the store only while its car is alive (`VirtualAgent::is_passing`); records without
  `VirtualFlags::MADE` are the game's and never touched. The count alone does not show an empty road: after a change
  run `the_density_holds_on_a_drive` and read the share ahead. Tests: `tests/traffic_density.rs`.
- `src/parked_cars.rs` parks cars, and `src/parking.rs` says where the spots are and what stands in one. What stands in
  a spot depends on the seed, the spot and the hour only, never on what is loaded or who looks: keep the order of the
  draws. The list and the vehicle must be in one place to 5 cm and 1 degree, or a car jumps when its body comes. Whatever
  goes from the list goes unseen, front and rear. Tests: `tests/parked_cars.rs`, `tests/parked_alloc.rs`.
- Who has a body is at the end of `TrafficVehicles::step` (POP-28). The flow must not learn of it, and a car's fidelity
  stays Kinematic, or `let_go` takes it for the game's. `give_path_body` may refuse. Tests: `tests/traffic_bodies.rs`;
  `the_flow_does_not_notice` comes first.
- `src/crashes.rs` says whether a car is about to be struck, one tick ahead, so that physics has two dynamic bodies when
  they touch. A car that crashed leaves the flow at once and is a wreck in `TrafficVehicles` until it goes unseen; it is
  a road user and may strike others. Finding who is struck reads the world only; `leave_path` comes after. Compare
  `bench_crash_watch` before and after a change. Tests: `tests/crashes.rs`.
- `src/road_users.rs` is what the cars see that is not theirs: boxes that move, found along each car's own way. A road
  user never moves a car: it is only a gap and a speed for the rules that are there. A car at a line must see through
  the junction, or it stops inside. The flow's own cars never see each other this way. Tests: `tests/road_users.rs`.
- `src/trips.rs` is where a car drives to. The trip lives in the record (`send_member` writes it); the flow has a list of
  streets, never lane ids. A turn is a wish: nothing may make a car wait, stop or ask because of its route, or two
  cars side by side lock the street. Only the place it stops at is a stop, and it is held at the line meanwhile. A town
  without trips must keep its hashes. Tests: `tests/trips.rs`; its full towns are the ones that find locks.
- `src/kerb.rs` is where a car that stops pulls in: a place is three free spots in a row, as a car only drives forwards.
  It begins to pull in or out only if it would be over even if everybody ahead stopped at once, and nobody else begins
  anything that takes that road (`keeps_its_way_m`, `goes_round`). Whatever new way there is for a car to come nearer
  ahead of another must ask the same. The flow holds the spots; the list of parked cars asks it (`TrafficFlow::holds`).
  Tests: `tests/kerb.rs`, and `one_that_begins_gets_over` in `src/traffic.rs`, which finds what the towns do not.
- `src/congestion.rs` is what a full lane costs a trip. It is off unless a game asks; off, the hashes stay. It is the one
  writer of `LaneGraph::set_congestion`, each lane once a second at its turn, and only plans read it. Tests:
  `tests/congestion.rs`; `it_does_not_swing` prints the shares of two ways.
- A parked car that drives off (POP-31) changes over in one tick or not at all: `may_drive_off` in `src/parked_cars.rs`
  asks everything and only reads, `drives_off` does it. A new reason to stay goes into the first. `src/leaving.rs` has
  who wishes to and which spots were left. At a rate of 0 the towns keep their hashes. Tests: `tests/leaving.rs`,
  `the_way_out_is_free`, and `one_that_begins_gets_over_from_the_list` in `src/traffic.rs`.
- Settings stay in `population.settings.ron`; the plugin reads eleven of them (POP-04, POP-11).
- The `pop_*` agent surface is `src/agent_surface.rs`, built only with the `tools` feature
  (`euc_engine_mcp` registers `PopSurface`). Its generated city and `Wander` planner are test
  data for sessions, not a game's; tools read whatever population resources a session's world
  holds, so a host's own population takes the same tools.
- Tests: `cargo test -p euc_population` (the density gate is `tests/density.rs`);
  `cargo test -p euc_population --features tools --test agent_surface` for the surface.
