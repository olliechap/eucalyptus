# Vehicles (`euc_vehicles`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | simulation |
| Layer | L3 World and systems |
| Crate(s) | `euc_vehicles` |
| Depends on | [physics](physics.md), [environment](../rendering/environment.md) (server-safe `euc_env_water`: `WaterQuery` only), [destruction](destruction.md) (`DamageEvent` out, part and deformation events in; from P5), core/* ([kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [ecs](../core/ecs.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md)) |
| Used by | [population](../game-ai/population.md) (traffic `KinematicPath`), [gameplay-framework](../gameplay/gameplay-framework.md) (player input and behaviour's `Drive` requests as `VehicleInput`). Via data, no crate edge: [behavior](../game-ai/behavior.md) (its driver task emits `Drive`; gameplay converts it), [navigation](../game-ai/navigation.md) (the caller's `LaneCost` carries the footprint), [prediction-lag-compensation](../networking/prediction-lag-compensation.md), [replication](../networking/replication.md), [audio-engine](../audio/audio-engine.md) and [vfx](../rendering/vfx.md) (telemetry through a gameplay bridge), [world-partition](../world/world-partition.md) (gameplay copies velocity into `StreamingSource`) |
| Phase first needed | P4 (v1), v2 by P6, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** The API skeleton (VEH-01, done): the crate `euc_vehicles` (shared, L3) with the `VehicleDesc` schema and its parts (chassis, axles and wheels, suspension, tyre parameters, engine, gearbox, differentials, aero, hull, rotor, wing surfaces, assists, damage components, seats, LOD overrides). A description loads from RON (`from_ron`) or its cooked `euc_reflect` binary (`from_binary`), and `validate` refuses one that could not be simulated with the name of the wrong field: any NaN or infinity, found by a walk of the reflected value, a missing part its class needs, an index out of range, drive shares that do not add up. `schema_json` exports every reflected type of the crate as one JSON document, checked in as `schema/vehicles.schema.json`; type paths are pinned to `euc_vehicles::<Name>`. Four neutral example descriptions (a car, a motorbike, a gravity cart, a boat) are in `descs/` and `examples`. Also declared: the `VehicleInput` component with `sanitised`, `GearRequest`, `AssistMask`, `Fidelity`, the `TyreModel` trait with `TyreContext` and `TyreForces`, and `VehicleError`. Differences from the sketch below (plain `Vec`, arrays and `CurvePoint` curves in place of `SmallVec`, `Vec3` and `Spline`; `collider` as `Option<AssetId>` with a box fallback; no `AssetRef` sub-assets) are listed in the build spec under VEH-01.

**Done (spawner and chassis bodies, VEH-02, done).** `Vehicle` names a model and a fidelity; `VehicleModels` holds each loaded `VehicleModel` (a validated description with its collider). `VehiclesPlugin` gives every vehicle its one chassis body with the description's mass, centre of mass and inertia and `Ccd::Swept`, follows a reloaded model and a fidelity change (Kinematic has no body) while keeping the vehicle's speed and what a game set on its collider, and orders `vehicles.chassis` before `physics.pose_colliders` and `vehicles.simulate` between `physics.sync_in` and `physics.step`. `spawn_vehicle` and `spawn_vehicle_with` make one, and `make_vehicle` makes one of an entity that is there (POP-13); `chassis_body` finds its body. The chassis frame is the engine's: +X right, +Y up, −Z forward.

**Done (tyre models, VEH-04, done).** `BrushTyre` (the default), `MagicFormulaTyre` and `LookupTyre`, a 13 kB table baked from any model and within 0.4 % of it. All three share one normalised slip, so load, surface grip and combined slip follow one friction circle. `TyreParams` gained the pneumatic trail and the Magic Formula's shape. The wheel step calls them (VEH-03).

**Done (wheel contacts and suspension, VEH-03, done).** `step_vehicle` is a pure function: it finds what each wheel stands on in the last query snapshot (a ball sweep at Full, one ray at Reduced, both exact on ground of any size: PHYS-55), works out spring, damper, bump stop and anti-roll forces, bends each tyre's patch and answers with one impulse per wheel, which `vehicles.simulate` applies in entity order after stepping vehicles in parallel. The bend is what holds a parked vehicle: under 1 mm of creep in a minute on 20 degrees, on a slope 20 m or 200 m across. A rolling wheel's side force is its tyre model's within 1 % of its load, free or braked, from 1 to 40 m/s. Wheels on dynamic bodies are VEH-16's. `SurfaceGripTable` gives each surface its grip, wet grip and rolling resistance; `VehicleSettings` holds the live `vehicles.tyre_model` and the wetness gameplay supplies.

**Done (drivetrain and gearbox, VEH-05, done).** Each wheel spins by its own inertia, solved implicitly in `vehicles.substeps` substeps with its tyre, its brake and the drivetrain. Engine (torque curve, engine braking, idle control, exact limiter) or electric motor, a clutch that takes up from idle, a manual or automatic gearbox with a shift time over whose first quarter the clutch opens, and open, limited slip and locked differentials on axles and between them. The engine's speed, the gear and the wheels' spin are in `Wheels`, so a step is still a pure function of its arguments. Balanced to 0.006 N m a substep; a car pulls within 0.5 % of a by-hand figure in each gear.

**Done (telemetry and events, VEH-07, done).** After the physics step `vehicles.telemetry` fills every vehicle's `VehicleTelemetry` (speed, rpm, load, gear, throttle, airborne, and for each wheel its slip, load, surface, contact point, how much of it slides and how fast) and turns physics impacts on a chassis into `VehicleEvent::Impact` with the point, normal, impulse and surface struck. It is no part of the simulation's state. The damage events and `DamageEvent` for destruction are not built.

**Done (assists and aero, VEH-06, done).** ABS and traction control are limits inside the implicit drivetrain solve: a brake does not take a wheel below its slip target's speed, and the clutch and the engine bring it no further above. Steering assist keeps the front tyres at the slip angle where they hold the most, the stability assist brakes the outer front wheel and closes the throttle when the rear slides or the vehicle turns faster than its steer asks for, and the counter-steer helper turns the wheels into a slide. A player's input, the description and the `vehicles.assists_default.*` settings choose among them. Drag and lift act at the centre of pressure. The example car and cart are tuned to design targets written first and judged on scripted 60 Hz traces (`tests/handling`), on slabs, level terrain, rolling ground and a road of tilted seams, with one miss the build spec records (the slalom over tilted seams, on the brush: 94.85 % of the speed asked, against 95 %); the traces are recorded again after PHYS-57's last fixes before anyone approves the handling. Slip targets, steering assist and the expected yaw rate go by the grip the wheels stood on after the last step. A light, stiff corner that lands hard takes the suspension force of the end of the tick, so it does not hop. Reduced on a mesh costs 3.5 to 3.7 µs against its hard 3.

**Done (net state and pure step, VEH-08, done).** `VehicleNetState` packs everything the next step reads beside the chassis body into 32 bytes for a car whose wheels all stand on surface 0, 34 on one other surface and 40 on mixed ones, 2 more in a shift. Restored from a full snapshot a drive repeats bit for bit; rounded on every tick for a second of hard driving it ends within 7 mm and 0.08 degrees, and a parked car creeps 3.9 mm in a minute. The layout is approved (`reviews/veh08-ruling.md`). 16 ticks run again take 214 to 223 µs on a shared cloud machine, over the 200 µs target. No networked session has run with vehicles yet: VEH-17.

**Done (fidelity LOD, VEH-09, done).** `vehicles.lod` makes a vehicle with a `VehicleLod` Full, Reduced or Kinematic by its distance to the nearest `VehicleFocus`, within the caps and at most `vehicles.max_lod_changes_per_tick` bodies a tick. Reduced steps every second tick while the vehicle rolls along, and every tick through a landing or a crash. Kinematic follows a `KinematicPath` with both axles on it. Over 500 changes a car is at most 1.8 mm and 0.10 m/s, a cart 3.5 mm and 0.16 m/s off the motion it had. 150 cars (32 Full, 60 Reduced, 58 Kinematic) take 0.33 ms a tick on a height field and 0.38 on a mesh with 4 workers on a shared cloud machine while the player drives along with them, and 0.45 and 0.50 ms, over the 0.4 ms target, while the player jumps about; one tick there took 1.1 ms, over the 1.0 ms hard limit, and the reference machine decides (VER-20). Reduced misses some of the handling suite's targets, which are set for Full (build spec, VEH-09).

**Done (damage states, VEH-12, done).** A vehicle whose description names damage components has a `VehicleDamage`: each part's health, a phase (whole, burning, exploded) and the side the steering was struck on. `DamageEffects`, a pure function of the description and the damage, is what the step feels: a worn engine pulls less and a dead one never turns by itself, bent steering turns less far and pulls to the side it was struck on, a burst tyre rolls on its rim with less grip, a lost wheel hangs in the air. An undamaged vehicle's step is bit for bit what it was. `vehicles.damage` runs after the telemetry, takes health for each impact by its impulse, the component's threshold and its distance from the point struck, and counts a burning vehicle down to its explosion. `damage_vehicle` and `repair_vehicle` are the game's calls; a repair stands the vehicle on its wheels again, or refuses. `VehicleDamageNetState` is 2 bytes for the example car while it is whole and one more for each damaged part. The looks, the blast and injury to riders are the game's. A crash wears wheels and tyres. So does a kerb or a hard landing of a Full vehicle, by how fast its suspension runs into the bump stop, where the description's `bump_stop` says so (VEH-19, done).

**Done (putting vehicles somewhere, GAME-74, review).** `place_vehicles` puts vehicles on a grid or back on a track, all or none: on their springs or afloat, at rest, upright, drawn as a cut, with their damage as it is. Refused where a wheel has no ground, a hull no water, or the chassis no room, and for one that follows a path, that a network steps, that exploded or lost a wheel. `spawn_standing_vehicle` makes a new vehicle that already stands: on its springs with its brakes on, a two-wheeler on its stand, or none at all if the place refuses it (POP-17, review). `vehicle_pose` and `vehicle_velocity` (POP-27, review) give where a vehicle is and how fast it goes to crates that do not know physics, and `VehicleModel::rest_height_m` and `rest_pitch_rad` how it stands on level ground.

**Done (wheels on dynamic bodies, VEH-16, done).** A wheel feels how a dynamic body moves where it touches and pushes on it as hard as the body pushes back, so a car rides on a truck's bed, stands on a raft at the depth its weight gives it, and tips a plank. A push is bounded by the mass of the pair, so a light body is not thrown; what holds a light body up, a road under a plank, is seen from what the last push failed to move. A car carried by a truck that drives, turns and brakes shifts 39 mm. Two misses are open. A plank of 10 kg between a car and a lift or a truck does not hold the car, which is thrown about by up to 0.24 m even while they stand still, because physics' own contacts are soft there; from 20 kg it settles (PHYS-11). And while ground gathers speed upwards the car sinks further on a light plank than without: 93 mm against 29 at 3 m/s² on 50 kg. On ground that stands still a step is bit for bit what it was. On a kinematic body, such as a scripted lift or turntable, the assists too go by the speed over it, and a parked vehicle at Full stays put while it turns (VEH-20, done); a Reduced one creeps by some 2 cm/s.

**Done (networked vehicles, VEH-17, done).** `NetVehiclePlugin` in `euc_gameplay_net`; this crate has no edge to netcode and offers it `ExternalVehicle` (somebody else steps or places the vehicle), `VehicleStepper` (the step for one tick, as `vehicles.simulate` takes it) and `agreement_hash`. The driver predicts at Full, the server corrects, the others see it move with its wheels, engine and lights. On a clean link of 100 ms round trip a driver is not corrected, but for one of up to 10 mm in about 2 % of drives, as the car brakes to a stop. A client gets 25 KB/s with 32 cars about and a budget of 24, and 35 KB/s without one, over the 32 KB/s hard limit. A window of 15 ticks with pawn and vehicle takes 0.64 ms. A crash between two players is put right by up to 1.5 m a round trip later. A chassis rounded on every tick for a second drifts 62 mm, over the 50 mm target; its owner gets it exact, and from one rounded state it drifts 13 mm.

**Done (AI interface and tools, VEH-11, done).** `predict_path` and `predict_vehicle` say where a vehicle goes with a list of inputs, by the Reduced step on a free body, without a write to the world. Over two seconds and 280 cases it is at most 0.53 m and 11.7 degrees off what the Full simulation does, and 6 mm in the median; a vehicle on something that moves is predicted relative to it, as long as that keeps its motion. `capabilities` works out top speed, acceleration, braking, cornering and the tightest circle from the description, the damage and the grip, within 10 % of driving it but for one named case. The `vehicles_*` tools spawn, drive, read, damage and tune vehicles in a headless session, and drive a description through six standard manoeuvres. Two seconds of path in steps of two ticks take 237 µs, over the 80 µs limit.

**Done (two-wheelers, VEH-10, done).** A motorbike's `steer` is the turn its rider wants. `lean.rs`, a pure part of the step, steers the front tyre to the force that brings the vehicle to the lean the turn needs, which starts with a short steer the other way, and shares the ground between turning, braking and pulling so that neither wheel is let off it. What the tyres do not give, a bounded couple about the nose does: the rider's weight, and the stand of a parked bike. `AssistMask::balance` switches the rider off. Past a lean or a slide of its description, or when a hit throws its rider, the vehicle has fallen: `fallen` latches in `Wheels`, on the network and in the telemetry, `VehicleEvent::RiderEjected` tells once with the speed from before the hit, and `stand_up_vehicle` or a repair puts it on its wheels again. The example motorbike does 0 to 100 km/h in 4.05 s, stops from 100 in 44.8 m and turns with 1.04 g at 44.7 degrees; full steer thrown from side to side at 5 to 35 m/s does not bring it down. A Full step takes 4.6 µs. Pedalling is not built: a bicycle rolls, leans and brakes. Nobody has ridden it yet: the feel test needs people.

**Done (parked vehicles sleep, VEH-18, done).** A vehicle that has not moved for a second, without throttle and on ground that stands still, sleeps: its body leaves physics' work and its wheels are held as they are, for one ray each a tick. An input, a touch, damage, another model or fidelity, and any change of the ground under a wheel wake it on the same tick, and it goes on as it stood, to within 0.3 mm. 100 parked cars take 210 µs a tick of the whole world against 450 awake, with 4 workers on a shared cloud machine. A vehicle on a dynamic or moving body stays awake. One that rolled over at speed sleeps once its wheels, which the bearings slow in the air, have run down (VEH-22, done).

**Done (boats, VEH-13, done).** A vehicle with a hull floats, planes and is driven on the world's water. `hull.rs`, a pure part of the step, asks `WaterQuery` once for all buoyancy points at the tick the step starts from, and solves the hull's motion at the end of the step together with buoyancy, drag, planing lift, propeller and rudder, so that nothing swings up and it rests at its waterline to under 0.1 mm. The plugin takes the `WaterWorld` resource, or a flat sea at `VehicleWater::sea_level_m`. A held brake drives a boat astern. A damaged hull keeps less of its buoyancy and sinks at the end. The example boat does 60.6 km/h and 0 to 40 in 6.0 s, and rides 1 m of swell to 2 mm. On such a swell a driver at 100 ms round trip with 10 % loss is corrected once in 13 s, by 1 cm, and without loss not at all. Thrust never takes more than the engine's power, and planing never adds energy. A step with 64 points takes 10.8 µs on a shared cloud machine and the example's 8 take 2.5; a boat on its path 0.27. Boats on water never sleep.

**Done (400 vehicles, VEH-23, done).** `bench_city_traffic_400` runs the dense city's 48 Full, 150 Reduced and 202 Kinematic cars. The systems round the step read each vehicle once a tick and no longer once a component, with the same results to the byte and no allocation in a steady tick. With 4 workers on a shared cloud machine a tick takes 0.75 to 0.90 ms while the player drives along, over the 0.5 ms target and under the 1.0 ms hard limit, and 1.12 to 1.32 ms, over the hard limit, while the player jumps about. Single ticks go over it in nearly every run. The reference machine measures it again (VER-20), and VEH-26 is to meet it.

**Done (the launch vehicle list on wheels, VEH-25, done).** Four more neutral descriptions to start a vehicle from: a front-driven hatchback, a rear-driven sports car, an all-wheel-driven SUV and a lorry of 18 t on three axles. Each is tuned to targets written before it was, on both tyre models, and passes the car's scripted traces but for a few narrow misses that the build spec lists: the hatchback's and the SUV's slalom over a road of tilted seams is up to 1.6 points under its speed bound. The network state no longer loses a gear asked for as a shift ends.

**Done (the rest of the launch vehicle list, VEH-27, done).** A bicycle, a speedboat and a jet ski, each tuned to targets written before it was. The bicycle's rider pedals with an electric engine over seven gears, so pedalling has no code of its own; the jet ski has no rudder and hardly steers without throttle. Nobody has driven them.

**Done (parking on a slope, VEH-28, done).** A two-wheeler with its brakes on stays where it stands on slopes up to 20 degrees, whichever way it faces. The rider brakes the wheel that is loaded, the rear one of a vehicle that rolls back. The bicycle's edge is 20 degrees, the motorbike's over 25; a bicycle that rolls back aslant swings round when it brakes.

**Done (pursuit: follow and get ahead, VEH-24, done).** `pursue` drives a chaser behind a vehicle or past it: from what the caller says it knows, on the way it is given, clear of what is near, for every wheeled description without a tuning of its own. It carries an unseen quarry on, shifts by hand, and backs out where it is stuck. `drive_towards` is its lower half. It lets crossing traffic pass, stands for what comes where there is no room for two, and gives up a pass where its way narrows (VEH-30, done). When the caller turns its way about it comes round on it, ahead and back by turns where that is narrow (VEH-31).

**Done (pursuit: box in and stop, VEH-29, done).** `PursuitGoal::Box` holds a vehicle between up to four chasers until it stands, `box_slots` shares out the places round it, and `PursuitGoal::Stop` spins it from beside its tail. `most_ram_mps` says how fast they come at it, 0 for no touch; a two-wheeler never rams. A quarry that swerves meets them faster, and chasers that come from behind may hit each other: four faster chasers that come from behind hold more than four in five, and all that begin beside it; on a way at most three boxes in a hundred leave it in a bend (VEH-32). Where the quarry turns round on a way and gets away, all four are round within 30 s in about 19 of 20 (VEH-34, in review). One that turns and is shut in by another beside it may go over the edge of its way by about half a metre, an SUV at times by up to 1.7 m: where a wall or a drop is there, give a narrower way. The numbers are in the build spec.

**Built, in review (a body on a path, POP-28).** `give_path_body` gives a Kinematic vehicle a kinematic chassis body that goes where its `KinematicPath` says: it pushes what is dynamic and nothing pushes it. It is refused where something that is not static stands. Whoever owns the vehicle asks for it, and `vehicles.lod` does not know of it. A vehicle on a path is drawn between ticks from its first tick on it, with a body or without. Such a body, and the one that a network client gives to somebody else's vehicle (`ExternalVehicle::Followed`), now has the vehicle's centre of mass: before, the velocity it was read back with was that of another point, up to 0.53 m/s off in a bend.

**Built, in review (a vehicle leaves its path, POP-29).** `leave_path` makes a Kinematic vehicle Reduced in the same tick, with a dynamic body that goes on as it went, its wheels rolling and the input it is given. It needs ground within 20 m below every wheel and does not ask for room: it is there for the moment before a crash. A car whose path runs below the ground is put up to where it stands, so that its springs do not throw it; one above it drops. The body is there once `vehicles.chassis` has run, so a push of the game's own, as from a blast, belongs in the next tick; traffic then lets go of the car, and it is the game's to keep and remove. On a bridge whose deck has no collider it falls through. The next tick it is within 2 mm and 0.02 m/s of where its path would have had it, and with full brakes it stands within 4 % of the road that a Reduced car takes. `can_follow_path` says whether a vehicle is whole enough for a path.

**Built, in review (a vehicle takes a path, POP-31).** `take_path` is the other way round: a vehicle that stands or rolls on its wheels is Kinematic from this tick on, with a body that its path moves. It goes on from where it is, and what it is off the path fades: from its springs onto a path 4 cm and 0.8 degrees off it moves by at most 0.25 mm a tick. It says no, and changes nothing, for one that a network moves, that is too broken, that is not upright on its wheels, that stands on something that moves, that is too far off its path, or that has something in its way that moves or may. Call it before `VehicleSet::PREPARE`. In the tick in which the body changes its kind physics tells the velocity 0.

**Still to do.** The rest of the build spec. Of the `vehicles.*` settings `vehicles.tyre_model`, `vehicles.substeps`, `vehicles.assists_default.*`, the five of fidelity and `vehicles.impact_damage_scale` are read.

## Purpose and scope

`euc_vehicles` simulates everything the player or an NPC brain can drive, ride, sail or fly:
cars, trucks, motorbikes, bicycles, boats, jet skis, helicopters and fixed-wing aircraft. It turns
a `VehicleInput` (throttle, brake, steer, gear, collective, pitch/roll/yaw) into forces on
[physics](physics.md) bodies every tick, models damage states that change handling, publishes
`VehicleTelemetry` for audio, VFX, UI and AI, and compresses vehicle state for the network.

Targets that drive the design:

- **Feel**: arcade-to-sim handling range from one model, tuned in the editor with live graphs;
  stable at 300 km/h on streamed terrain and city roads, no jitter on kerbs.
- **Scale**: active vehicles near the player grow by roadmap phase: 150 in P4 (v1), 400 in the P5
  dense city (v1 hardened) and 800 in the P7 flagship (v3, README §2.2). Most are AI traffic at
  reduced fidelity. A P7 server with 150 participants at 128 Hz also runs 60 player vehicles.
- **Netcode**: player-driven vehicles are predicted on the owning client and re-simulated during
  reconciliation, so the per-vehicle step must be deterministic, cheap (≤ 15 µs full fidelity)
  and free of hidden state outside `VehicleNetState`.

**In scope**

- Wheeled vehicles: tyre model (brush model with a Pacejka-lite fit), suspension, anti-roll bars, steering geometry, drivetrain (engine torque curve, clutch, gearbox, differentials, AWD split), brakes/ABS/TCS/ESC, aerodynamics (drag, downforce).
- Two-wheelers: motorbikes and bicycles with lean/countersteer model and rider balance assist.
- Mounts: a ridden animal, not wheeled. In P4 a mount is `euc_gameplay::riding`'s (ANIM-25), on the character controller; and it does not become a vehicle too (`reviews/input10-ruling.md`, B): `VehicleClass` has no mount since VEH-21, and riding under prediction is GAME-72.
- Boats and personal watercraft: hull buoyancy and drag via `WaterQuery`, propeller thrust, planing.
- Aircraft: helicopters (collective/cyclic/tail rotor, ground effect) and fixed-wing (lift/drag polars, control surfaces, stall), simplified "game-sim" fidelity.
- Damage states: component health (engine, wheels, tyres, steering, rotors), performance degradation, burst tyres, fire/explosion state; mesh deformation is delegated to [destruction](destruction.md).
- Fidelity LOD: full, reduced (raycast wheels, simplified drivetrain) and kinematic-on-rails (traffic far away / off-screen).
- AI driving interface: `VehicleInput` written by gameplay-framework from behaviour's `Drive` request, plus a `VehicleCapabilities` query (top speed, acceleration, braking, max lateral g, turn radius) that gameplay and population read for planners. For a chase `pursue` gives the `VehicleInput` from what the chaser knows (VEH-24, VEH-29): population says who chases and how, behaviour asks for it, gameplay calls it and writes the input.
- Network: `VehicleNetState` compression, deterministic re-simulation hook, remote smoothing hints.
- Telemetry outputs: RPM, load, gear, wheel slip, skid intensity, surface types, impact events, for audio/VFX/UI/haptics.
- Enter/exit seats, seat anchor points, camera rig hints (exposed as data; camera logic lives in gameplay).

**Out of scope (owned elsewhere)**

- Rigid-body solving, wheel probe queries, CCD: [physics](physics.md).
- Body panel deformation, glass shatter, detachable parts: [destruction](destruction.md) (we raise `DamageEvent`s and consume part-detached events).
- Traffic rules, lane following, route planning: [population](../game-ai/population.md), [navigation](../game-ai/navigation.md) (`LaneGraph`), [behavior](../game-ai/behavior.md).
- Engine/tyre sound synthesis: [audio-engine](../audio/audio-engine.md), fed from `VehicleTelemetry` by a gameplay bridge.
- Prediction, reconciliation loop and interpolation buffers: [prediction-lag-compensation](../networking/prediction-lag-compensation.md); we provide deterministic step and state.
- Water surface simulation and `WaterQuery` implementation: [environment](../rendering/environment.md).
- Input mapping from devices: [input](../gameplay/input.md); gameplay maps actions to `VehicleInput`.
- Vehicle cameras, HUD, weapons mounted on vehicles: [gameplay-framework](../gameplay/gameplay-framework.md).

## What to build

1. **`VehicleDesc` asset**: reflected description of chassis (mass, inertia, centre of mass), wheels/axles, suspension, tyres, engine, gearbox, differentials, aero, seats, damage components, LOD thresholds; editor-authored, hot-reloadable.
2. **Vehicle spawner**: builds physics bodies, colliders and (for v2 articulated mode) joints from a `VehicleDesc`; attaches `Vehicle`, `VehicleInput` and `VehicleTelemetry` components.
3. **Wheel contact module**: per wheel, a shape-cast (cylinder or sphere sweep) via `SceneQuery::sweep` or a batched ray fan for reduced fidelity; returns contact point, normal, surface `PhysicsMaterialId`, contact patch velocity.
4. **Suspension module**: spring-damper with bump stops, progressive rates, anti-roll bars; computes load per wheel; force applied at contact point.
5. **`TyreModel` trait and default brush tyre**: combined-slip brush model with friction ellipse, load sensitivity, relaxation length, per-surface grip multipliers; a Pacejka-lite "magic formula" fit for tuning parity; temperature and wear in v2.
6. **Drivetrain**: engine torque curve (RPM → Nm), idle/rev limiter, clutch model, gearbox (manual/automatic with shift logic), open/locked/limited-slip differentials, AWD centre split, EV single-speed mode; solved as an implicit rotating-inertia system per tick.
7. **Assists**: ABS, TCS, ESC, steering assist and counter-steer helper; each a tunable layer that game modes can disable.
8. **Aerodynamics**: drag, lift/downforce coefficients by speed, slipstream factor (optional, for racing modes).
9. **Two-wheeler model**: lean angle dynamics with countersteer, rider-balance controller, wheelie/stoppie limits, crash threshold that emits a `RiderEjected` event. No pedalling.
10. **Boat model**: hull sampled as a grid of buoyancy points querying `WaterQuery` (height, flow velocity), Archimedes force with drag per point, propeller thrust and rudder, planing lift.
11. **Helicopter model**: rotor thrust from collective, cyclic tilt torque, tail rotor anti-torque, ground effect, vortex-ring-state approximation, auto-hover assist for casual modes.
12. **Fixed-wing model**: lift/drag polars per surface, stall and spin approximation, control surface moments, throttle/thrust, landing gear as wheels.
13. **Damage model**: component health, effects on handling (engine power loss, misaligned steering, punctured tyres → rim contact), fire and explosion triggers; consumes physics `Impact` events and gameplay damage.
14. **Fidelity LOD**: Full (all modules), Reduced (ray wheels, the drivetrain in one substep, every second tick while it rolls along), Kinematic (follows a path from population's traffic lanes on its springs' static height); seamless promotion/demotion without visible pops.
15. **AI driving interface**: `VehicleInput` from gameplay (it converts behaviour's `Drive` request; behaviour has no vehicles edge), `VehicleCapabilities` computed from desc and current damage, `predict_path(input_sequence, ticks)` cheap forward simulation for planners.
16. **Network support**: `VehicleNetState` (compact, quantised), deterministic `step_vehicle` for re-simulation, extrapolation hints (velocity, angular velocity, steering) for remote interpolation.
17. **Telemetry**: `VehicleTelemetry` component updated each tick for audio (RPM, load, throttle, gear, turbo, skid per wheel, surface), VFX (tyre smoke, sparks, wake spray), UI (speed, gear) and haptics (rumble from slip and kerbs).
18. **Seats and occupants**: seat descriptors, enter/exit points. Who sits where is gameplay's `Riding` (GAME-15).
19. **Tuning tools**: editor panel with live telemetry graphs (slip curves, load, torque), skid-pad and lap test scenes, A/B comparison of desc versions, feel goldens.
20. **Agent surface**, benchmark scenes and feel goldens.

## How it works

### Body model

A wheeled vehicle is **one rigid chassis body** in physics plus per-wheel state owned by
`euc_vehicles` (raycast-vehicle style). Wheels are not physics bodies in v1: their spin, slip
and suspension compression live in vehicle SoA arrays, and their effect reaches physics as
forces and impulses applied to the chassis at contact points. This keeps one body per car (cheap
islands, cheap rollback) and avoids the stiff wheel-axle joints that destabilise at 300 km/h.
v2 adds an optional articulated mode (wheels as reduced-coordinate links) for off-road trucks
and tanks where wheel-terrain interaction matters more than cost.

```text
           chassis body (physics, Dynamic, Ccd::Swept above 30 m/s)
        +-------------------------------------------+
        |  CoM *         aero forces (drag, lift)   |
        +---|--------|-----------------|--------|---+
            |susp    |susp             |susp    |susp      spring-damper per wheel
           (W0)     (W1)              (W2)     (W3)        wheel state in euc_vehicles
            |        |                 |        |
   ---------o--------o-----------------o--------o-------- ground (sweep contact per wheel)
            tyre forces Fx, Fy at contact patch (brush model, combined slip)
```

### Tick pipeline

Vehicles run in the ECS `Tick` schedule in a `VehicleSet::Simulate` set ordered **after**
gameplay/AI write `VehicleInput` and **before** the physics step, with a short post-step pass:

```mermaid
flowchart LR
    I[VehicleInput<br/>player or NPC driver, via gameplay] --> L[LOD select<br/>Full / Reduced / Kinematic]
    L --> W[Wheel contacts<br/>batched sweeps on last query snapshot]
    W --> S[Suspension loads]
    S --> D[Drivetrain solve<br/>engine-clutch-gearbox-diffs-wheels]
    D --> T[Tyre forces<br/>brush model, friction ellipse]
    T --> A[Assists ABS/TCS/ESC + aero]
    A --> F[Apply forces/impulses<br/>to chassis body]
    F --> P[[Physics step]]
    P --> Post[Post-step: telemetry,<br/>damage from Impact events,<br/>net state pack]
```

- **Wheel contacts** use the published query snapshot from the previous physics step (see
  [physics](physics.md), "Scene queries"), which is what makes vehicle steps parallel and
  re-simulatable. All wheels of all Full-fidelity vehicles are issued as one `batch_raycast` or a
  batched sweep set per tick.
- **Parallelism**: vehicles are independent before the physics step; the pre-step pipeline runs
  as `par_iter_mut` over vehicles in chunks of 16. Forces are written to a per-vehicle buffer and
  applied in entity order (deterministic).
- **Ground that moves** (VEH-16): a step reads how the dynamic bodies under its wheels move through
  `MovingGround`, a narrow view of the physics world between two of its steps, when query poses and
  velocities belong to the same instant. All vehicles read before any pushes. `push_vehicles` then gives
  each chassis its impulses and each body under a wheel the opposite ones, and the wheels keep what that
  did for the next step. Vehicles on one body share what it can take, by the wheels that stood on it
  after the last tick. A vehicle on such a body, and one that carries another, steps every tick and keeps
  its body.
- **Substeps**: the drivetrain and tyre integration use 4 internal substeps per 60 Hz tick
  (2 at 128 Hz) with the contact geometry frozen, because tyre relaxation and wheel spin are
  stiffer than chassis motion. Cost is dominated by the contact queries, not the substeps.

### Tyre model

Default `BrushTyre` (Pacejka "Tyre and Vehicle Dynamics" brush model, combined slip):

1. Compute longitudinal slip ratio κ and slip angle α from contact patch velocity and wheel spin.
2. Apply relaxation length (first-order lag on slip) to stop low-speed oscillation; below 2 m/s
   switch to a damped "sticky" friction model so parked cars do not creep on slopes.
3. Brush force: parabolic pressure distribution, adhesion/sliding split, combined via the
   friction ellipse; peak μ = surface grip × tyre grip × load sensitivity (μ falls with load).
4. Output Fx, Fy and self-aligning torque Mz (for steering feedback/haptics).

The `TyreModel` trait allows a `MagicFormulaTyre` (Pacejka 2002-lite coefficients) for teams that
want to tune against real data, and a `LookupTyre` (2D tables baked from either model) for
Reduced fidelity. Measured (VEH-04): the table costs half the Magic Formula and twice the brush, so
it stands in for the Magic Formula and a brush game's Reduced vehicles ask the brush.

### Drivetrain

The engine, clutch, gearbox, differentials and wheels form a small chain of rotating inertias.
Each substep solves it implicitly, with the brakes, the clutch and the limited-slip differentials as
torque-limited couplings whose torques are found one against the others (VEH-05), which stays stable
when the wheel is airborne (tiny effective inertia) or locked. Automatic gearbox logic uses RPM and
throttle thresholds with hysteresis and a shift time during which torque is cut.

### Two-wheelers, boats and aircraft

- **Motorbikes**: chassis body plus two wheel states. Players steer by intent: `steer` is a turn,
  the turn calls for a lean, and the front tyre is steered to the force that leans the vehicle there
  (countersteer: a brief opposite steer starts the lean). A bounded roll torque, the rider's weight,
  does what the tyres do not. A crash detector triggers ragdoll ejection via an event that
  [animation](animation.md)/gameplay consume.
- **Boats**: the hull is sampled at a grid of 8–64 buoyancy points (authored). Each point asks
  `WaterQuery` for surface height and flow velocity; submerged depth gives buoyancy (ρ g V) and
  drag; planing lift above a speed threshold. Water samples are batched per vehicle per tick, and are
  those of the tick the step starts from. A propeller at `propeller_position` pushes along the rudder;
  a held brake runs it astern, unlike a car's. In a vehicle that also has wheels it turns with the
  engine that drives them. Boats on water do not sleep, because water moves without a word to physics.
- **Helicopters**: rotor disc thrust T = f(collective, air density, ground effect from a downward
  ray); cyclic tilts the thrust vector; tail rotor balances torque; casual-mode assist holds
  altitude and levels attitude with PID controllers.
- **Fixed-wing**: per-surface lift/drag from authored polar curves at the surface's local airflow
  (includes angular velocity contribution), so stall and spin emerge rather than being scripted;
  landing gear reuses the wheel modules.

### Fidelity LOD

| LOD | Used for | Contact | Drivetrain | Rate | Cost target |
|---|---|---|---|---|---|
| Full | Player-driven, nearby AI (≤ 150 m), all server-side player vehicles | Shape sweeps per wheel | Implicit chain, 4 substeps | Every tick | ≤ 15 µs |
| Reduced | AI traffic 150–400 m | Single ray per wheel | The same, 1 substep; the brush itself, or `LookupTyre` for the Magic Formula | Every 2nd tick (30 Hz) while it rolls along, every tick through a landing or a crash | ≤ 3 µs |
| Kinematic | Traffic 400 m+, and parked vehicles there | None, or a body that only pushes (on its path) | None | Every tick | ≤ 0.3 µs |

Measured (VEH-05, release, shared cloud machine): Full 8.5 µs with the brush and 9.8 µs with the Magic
Formula, Reduced 2.0 and 2.1 µs a step. With PHYS-55's exact queries, against the ones before on the same
busy machine: Full 7.2 against 11.9 µs on boxes and 13.8 against 65.8 µs on a height field; Reduced 2.3
against 2.2 µs on boxes and 2.6 against 2.4 µs on a height field, all with the brush. With the Magic
Formula, on that machine, Full takes 16.4 µs on a height field and 13.5 on a mesh and Reduced 3.6 and 3.3 µs,
and Reduced on a mesh takes 3.1 µs with the brush: over the hard limits, which the reference machine
decides (VER-20). The brush costs half of what its table would, so a brush game's
Reduced vehicles ask it directly.

`vehicles.lod` chooses for each vehicle that has a `VehicleLod`: by distance to the nearest
`VehicleFocus`, nearest first under the caps, and a vehicle that has a slot keeps it until another is
nearer by its description's `hysteresis_m`. Vehicles without one keep the fidelity the game gives them;
a vehicle that a client predicts is always Full, on the server too. What is on screen plays no part: the
server and a camera that turns would disagree.

Promotion from Kinematic waits for ground under every wheel and room for the chassis, eases the vehicle
onto its springs, and gives the body the velocity, wheel spin, gear and suspension at static load that
its motion calls for, so there is no visual pop. Kinematic vehicles follow a caller-supplied
`KinematicPath` that [population](../game-ai/population.md) builds from the `LaneGraph` (POP-13; its cars
have no `VehicleLod` and stay Kinematic until something strikes them, `leave_path`, POP-29, with a body near a source,
`give_path_body`, POP-28). One that gives
its body up must be near its path; it starts where it is and as it moves, and drifts onto the path.

### Networking

Player vehicles are **predicted** on the owning client exactly like characters:
[prediction-lag-compensation](../networking/prediction-lag-compensation.md) stores `VehicleInput`
history and, on correction, restores `VehicleNetState` plus the chassis `PhysicsSnapshot` subset
and calls `step_vehicle` for each re-simulated tick. Requirements this module guarantees:

- All state needed to continue simulation is in `VehicleNetState` + the chassis body state
  (no hidden caches; the tyre relaxation state and drivetrain speeds are included).
- `step_vehicle` is a pure function of its arguments (invariant 1 lists them). Both sides need the same
  description, settings, surface tables and tick length, and step at the same fidelity.
- The exception is a wheel on a dynamic body (VEH-16): what held that body in the last tick is not sent
  and starts again from nothing. A body that the coming step does not move is ground that stands still
  and is never pushed; under `StepMode::External` every dynamic body is.

> **Note (2026-11-01, PHYS-07 review).** A body-state `PhysicsSnapshot` does not keep the contact
> cache, so a chassis restored while its body touches something resimulates within about a
> millimetre of the first run, not bit for bit. Server corrections and prediction's tolerances
> cover it; a lockstep `RollbackSession` uses the full snapshot.
- Quantised state round-trips: simulating from a decoded state and from the original state
  diverge by < 5 cm after 1 s (fits the README misprediction target).

Remote vehicles are interpolated, with extrapolation up to netcode's vehicle cap
(`netcode.extrapolate_cap_ms.vehicle`, 250 ms) using velocity and angular velocity. Steer, engine speed,
gear, pedals, skid and slip are sent at 15 Hz; suspension, spin and what a wheel stands on are worked
out where the vehicle is drawn.

A client that drives a vehicle (VEH-17, `NetVehiclePlugin`):

- **Agrees first.** It predicts only with the server's model of the vehicle, by a hash of the description,
  the collider and the surfaces' grip. The server's tyre model, substeps, assists and wetness are sent.
- **Is always Full**, on both sides, from the hand-over to the release.
- **Keeps the exact wheels** of its last ticks, so a re-simulation without a correction is bit for bit; the
  rounded state is only for the corrected tick.
- **Meets other vehicles and moving ground as kinematic bodies** that are where they will be at the tick,
  and move as they will. It never pushes them: what they do in answer comes from the server.
- **Decides no damage**, and hears an impact or a burst once.

### Telemetry and events

After the physics step, a post-step system fills `VehicleTelemetry` (RPM, load, gear, throttle,
speed, per-wheel slip and surface, airborne) and converts physics `Impact` events on chassis bodies
into `VehicleEvent::Impact`. `vehicles.damage` runs after it: it takes the impacts off the health of
the components near them, writes the damage summary and raises what came of it.
[Destruction](destruction.md)'s `DamageEvent`s come with deformation (DEST-11).
A gameplay bridge reads telemetry in `Extract` and drives audio, VFX and haptics; this crate calls none of them.

### Memory

Per-vehicle runtime state ≤ 1.5 KB (Full), 256 B (Reduced), 96 B (Kinematic) in SoA columns
from `MemTag::Vehicles` pools. `VehicleDesc` assets are shared; per-vehicle overrides use a
small tuning patch (`euc_reflect` `Patch`).

## Public API sketch

```rust
// ---------- Description (asset) ----------
#[derive(Reflect, Clone)]
pub struct VehicleDesc {
    pub name: String,
    pub class: VehicleClass,              // Car, Truck, Motorbike, Bicycle, Boat, Helicopter, FixedWing
    pub chassis: ChassisDesc,             // mass_kg, inertia, com_offset, collider: AssetRef<CookedShape>
    pub axles: SmallVec<[AxleDesc; 4]>,   // wheels, steer angle, drive/brake share, anti-roll
    pub engine: Option<EngineDesc>,       // torque curve, idle/redline rpm, inertia
    pub gearbox: Option<GearboxDesc>,     // ratios, final drive, shift time, auto thresholds
    pub differentials: SmallVec<[DiffDesc; 3]>,
    pub aero: AeroDesc,                   // cd, frontal area, lift by speed curve
    pub hull: Option<HullDesc>,           // buoyancy points, drag coeffs, planing
    pub rotor: Option<RotorDesc>,
    pub wings: SmallVec<[WingSurfaceDesc; 8]>,
    pub assists: AssistDesc,
    pub lean: LeanDesc,                   // how a two-wheeler is ridden (VEH-10)
    pub damage: DamageDesc,               // components, thresholds, effects
    pub seats: SmallVec<[SeatDesc; 8]>,
    pub lod: LodDesc,                     // distances, promotion hysteresis
}

#[derive(Reflect, Clone)]
pub struct WheelDesc {
    pub radius_m: f32, pub width_m: f32, pub mass_kg: f32, pub inertia: f32,
    pub suspension: SuspensionDesc,       // rest length, spring N/m, bump/rebound damping, bump stop
    pub tyre: TyreParams,                 // brush stiffness, peak mu, load sensitivity, relaxation length
}

// ---------- Components ----------
/// Runtime vehicle. Spawned from a `VehicleDesc` by `spawn_vehicle`.
#[derive(Component, Reflect)]
pub struct Vehicle {
    pub desc: AssetRef<VehicleDesc>,
    pub fidelity: Fidelity,               // Full, Reduced, Kinematic
    pub tuning: Option<Patch>,            // per-instance overrides
    #[reflect(skip)] pub(crate) chassis: Option<BodyHandle>,
}

/// Control input for one tick. Written by gameplay, for players and for behaviour's `Drive` requests.
#[derive(Component, Reflect, Clone, Copy, Default, PartialEq)]
pub struct VehicleInput {
    pub throttle: f32,    // 0..1
    pub brake: f32,       // 0..1
    pub steer: f32,       // -1..1
    pub handbrake: bool,
    pub clutch: f32,      // 0..1, manual only
    pub gear_request: GearRequest, // None, Up, Down, Set(i8)
    pub collective: f32,  // aircraft: -1..1
    pub pitch: f32, pub roll: f32, pub yaw: f32,
    pub assists_override: Option<AssistMask>,
}

#[derive(Component, Reflect, Clone, Default)]
pub struct VehicleTelemetry {
    pub speed_mps: f32,
    pub engine_rpm: f32,
    pub engine_load: f32,                 // 0..1
    pub gear: i8,
    pub wheels: SmallVec<[WheelTelemetry; 4]>, // slip ratio, slip angle, load, surface, skid 0..1, grounded
    pub airborne: bool,
    pub damage: DamageSummary,
}

/// Compact, quantised state sufficient to resume simulation (with the chassis body state). Not a
/// component: gameplay's mirror carries its bytes. Layout: build spec, VEH-08.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct VehicleNetState { /* private */ }

// ---------- Tyre model ----------
pub struct TyreContext { pub load_n: f32, pub slip_ratio: f32, pub slip_angle: f32,
                         pub surface_grip: f32, pub camber: f32, pub speed_mps: f32 }
pub struct TyreForces { pub fx: f32, pub fy: f32, pub mz: f32 }

/// Pluggable tyre model. Must be pure and deterministic.
pub trait TyreModel: Send + Sync + 'static {
    fn forces(&self, params: &TyreParams, ctx: &TyreContext) -> TyreForces;
    fn name(&self) -> &'static str;
}
pub struct BrushTyre;
pub struct MagicFormulaTyre;
pub struct LookupTyre { /* baked 2D tables */ }

// ---------- Simulation entry points ----------
pub struct VehicleStepContext<'a> {
    pub query: &'a SceneQuery,
    pub filter: QueryFilter,
    pub materials: &'a MaterialTable,
    pub surfaces: &'a SurfaceGripTable,
    pub tyres: TyreModelKind,
    pub substeps: u32,
    pub assists: AssistMask,
    /// 0..1, sampled by the caller from `SurfaceWetness`; vehicles does not depend on time-weather.
    pub wetness: f32,
    /// How long the step is, and how long a physics tick is: a Reduced step can cover two.
    pub dt: f32,
    pub tick_dt: f32,
    /// The water a hull floats on: a `&dyn WaterQuery`, the tick to ask it at, and gravity.
    pub water: Option<StepWater<'a>>,
}

/// Pure step for one vehicle; used by the normal tick system and by netcode re-simulation.
/// `Wheels` is the whole of a vehicle's state beside its body.
pub fn step_vehicle(ctx: &VehicleStepContext<'_>, model: &VehicleModel, fidelity: Fidelity,
                    input: &VehicleInput, chassis: &ChassisKinematics, wheels: &mut Wheels) -> ChassisForces;

pub fn spawn_vehicle(commands: &mut Commands, desc: AssetRef<VehicleDesc>, at: WorldPos, rot: Quat,
                     fidelity: Fidelity) -> Entity;
/// The same on a live entity: traffic's members become vehicles (POP-13).
pub fn make_vehicle(world: &mut World, entity: Entity, spawn: &VehicleSpawn) -> Result<(), VehicleError>;

/// What a planner can expect from this vehicle right now (damage-aware).
#[derive(Clone, Copy, Debug)]
pub struct VehicleCapabilities {
    pub max_speed_mps: f32, pub max_accel_mps2: f32, pub max_decel_mps2: f32,
    pub max_lateral_g: f32, pub min_turn_radius_m: Option<f32>,
}
/// On ground of this grip, 1 for a dry road.
pub fn capabilities(model: &VehicleModel, damage: &DamageEffects, grip: f32) -> VehicleCapabilities;
/// Of a vehicle in a world, as damaged as it is and on what it stands on.
pub fn vehicle_capabilities(world: &World, vehicle: Entity) -> Option<VehicleCapabilities>;

/// Cheap open-loop forward simulation for AI planners (Reduced model, no world writes).
/// A pose for each input, each held for `ctx.dt`: one tick or two.
pub fn predict_path(ctx: &VehicleStepContext<'_>, model: &VehicleModel, physics: &PhysicsWorldDesc,
                    chassis: &ChassisKinematics, wheels: &Wheels,
                    inputs: &[VehicleInput], out: &mut Vec<WorldTransform>);
/// The same for a vehicle in a world. False for one that no step moves.
pub fn predict_vehicle(world: &World, vehicle: Entity, inputs: &[VehicleInput], ticks: u32,
                       out: &mut Vec<WorldTransform>) -> bool;

/// Path for Kinematic fidelity, supplied by population/traffic.
/// `extend` and `drop_passed` move the window of points without moving the vehicle.
#[derive(Component, Clone)]
pub struct KinematicPath { pub speed_mps: f32, /* points, and how far along */ }
/// Hands a vehicle's fidelity to `vehicles.lod`, which goes by the distance to `VehicleFocus`.
pub struct VehicleLod { /* private */ }
pub struct VehicleFocus(pub Vec<WorldPos>);

// ---------- Network helpers ----------
impl VehicleNetState {
    pub fn pack(model: &VehicleModel, chassis: &ChassisKinematics, dt: f32, wheels: &Wheels) -> Self;
    pub fn unpack(&self, model: &VehicleModel, chassis: &ChassisKinematics, dt: f32) -> Result<Wheels, VehicleError>;
    pub fn to_bytes(&self, out: &mut Vec<u8>);
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, VehicleError>;
}

// ---------- Events ----------
#[derive(Clone, Debug)]
pub enum VehicleEvent {
    Impact { vehicle: Entity, other: Option<Entity>, point: WorldPos, impulse: f32 },
    ComponentDamaged { vehicle: Entity, component: DamageComponentId, health: f32 },
    TyreBurst { vehicle: Entity, wheel: u8 },
    CaughtFire { vehicle: Entity },
    Destroyed { vehicle: Entity },
    RiderEjected { vehicle: Entity, velocity: Vec3 },  // the driver's seat's, before the hit; gameplay knows who rides
}
impl Event for VehicleEvent {}

pub struct VehiclesPlugin;
impl EnginePlugin for VehiclesPlugin { /* components, systems in VehicleSet, cvars, agent surface */ }

#[derive(thiserror::Error, Debug)]
pub enum VehicleError {
    #[error("invalid vehicle description: {0}")] InvalidDesc(String),
    #[error("net state does not match description layout")] NetStateMismatch,
    #[error("vehicle {0:?} has no chassis body")] NoChassis(Entity),
}
```

## Data formats and schemas

- **`VehicleDesc`** (RON source, cooked to `euc_reflect` binary): one asset per vehicle model; shared tyre, engine and gearbox sub-assets (`TyreParams`, `EngineDesc`) referenced by `AssetRef` so a manufacturer's engine can be reused.
- **Example descriptions** (`descs/*.vehicle.ron`, `examples::ALL`), to start a vehicle from. None is a game's or a maker's:

  | Name | What it is |
  |---|---|
  | `car` | a rear-driven saloon, 1,350 kg |
  | `hatchback` | front-driven, 1,150 kg, 80 kW |
  | `sports_car` | rear-driven, 1,400 kg, 300 kW, with downforce |
  | `suv` | all four driven, 2,100 kg, 190 kW, long springs |
  | `truck` | a rigid lorry of 18 t on three axles, two driven, 260 kW |
  | `motorbike` | a two-wheeler with its rider |
  | `bicycle` | a road bicycle with its rider, whose legs are its engine |
  | `gravity_cart` | no engine: it rolls downhill |
  | `boat` | a small motor boat that planes |
  | `speedboat` | 2,400 kg, 220 kW: heavier and faster than the boat |
  | `jet_ski` | 450 kg with its rider, 110 kW, steered by its jet alone |

- **Torque and polar curves**: `Spline` (from `euc_math`) control points, baked to 64-entry LUTs at cook time.
- **`SurfaceGripTable`** (RON): `PhysicsMaterialId`/`SurfaceType` → `{grip, rolling_resistance, roughness, wet_grip_scale, deform}`; the wetness factor is supplied each tick by gameplay from `SurfaceWetness` ([time-weather](../world/time-weather.md)).
- **Feel goldens**: per-vehicle RON of trajectory samples for scripted manoeuvres (0–100 km/h, 100–0 braking, 80 m skid-pad, slalom, jump landing), stored in `GoldenStore`.
- **Network**: `VehicleNetState` is 32 to 42 bytes for a car before delta compression. `NetVehicleWheels` in `euc_gameplay_net` carries it to the driver (VEH-17); this crate has no edge to replication. `VehicleDamageNetState` carries the damage beside it: a mask as wide as the component count, a byte for each damaged component, and the phase and the side in a byte; the burn timer is not sent.
- **CVars owned**: `vehicles.full_lod_distance_m` (150), `vehicles.reduced_lod_distance_m` (400), `vehicles.max_full` (64 client / 80 server), `vehicles.max_reduced` (300), `vehicles.substeps` (4), `vehicles.assists_default` (mode-dependent), `vehicles.arcade_blend` (0..1 global handling blend toward assisted arcade feel), `vehicles.debug_draw`.

## Integration points

| Module | Vehicles consumes | Vehicles provides |
|---|---|---|
| [physics](physics.md) | `PhysicsWorld`, `RigidBody`, `Collider`, `SceneQuery` (`sweep`, `batch_raycast`), `PhysicsMaterialId`, `CollisionEvent::Impact`, `PhysicsSnapshot`, `Ccd::Swept`, `Joint` (v2 articulated mode, trailers) | Forces/impulses on chassis bodies |
| [environment](../rendering/environment.md) | `WaterQuery` trait from `euc_env_water` (height, flow at a point and tick; `sample_batch`) | — |
| [ecs](../core/ecs.md), [kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md) | `Query`, `par_iter_mut`, `Events<T>`, `Relation`, `Pool<T>`, `WorldPos`, `Spline`, `Patch`, `CVar<T>`, `Metrics` | `Vehicle`, `VehicleInput`, `VehicleTelemetry`, `KinematicPath` components; `VehicleEvent`; `euc.vehicles.*` spans |
| [destruction](destruction.md) | Part-detached and deformation-applied events (to update aero/damage) | `DamageEvent`s from impacts on vehicles; impact point/impulse |
| [population](../game-ai/population.md) | `KinematicPath` writes for traffic, fidelity requests | `spawn_vehicle`, `make_vehicle`, `give_path_body`, `take_path_body`, `take_path`, `leave_path`, `can_follow_path`, LOD control, `VehicleCapabilities` |
| [behavior](../game-ai/behavior.md) | — (no crate edge: its driver task emits a `Drive` request in `BrainActions`; gameplay turns it into `VehicleInput`; behavior is not a direct `VehicleInput` writer) | — |
| [navigation](../game-ai/navigation.md) | — | No crate edge: navigation reads no `VehicleCapabilities`; the caller's `LaneCost` carries the vehicle footprint and turn radius |
| [gameplay-framework](../gameplay/gameplay-framework.md) | `VehicleInput` from player controllers and from behaviour's `Drive` requests; wetness sample; seat requests | Seats, `VehicleEvent`s, camera rig hints in `VehicleDesc`; `VehicleCapabilities`, `predict_path` and `VehicleTelemetry` for AI drivers |
| [prediction-lag-compensation](../networking/prediction-lag-compensation.md) | — (no crate edge; gameplay registers vehicle components as `PredictedComponent`) | Pure `step_vehicle`, `VehicleNetState` pack/unpack, extrapolation hints |
| [replication](../networking/replication.md) | — (no crate edge) | `VehicleNetState` as bytes, which gameplay's mirror carries |
| [world-partition](../world/world-partition.md) | — | Vehicle velocity, which gameplay copies into `StreamingSource` for predictive look-ahead (no crate edge) |
| [audio-engine](../audio/audio-engine.md), [vfx](../rendering/vfx.md), [ui-runtime](../gameplay/ui-runtime.md) | — | `VehicleTelemetry` and `VehicleEvent`s, read in `Extract` by a gameplay bridge (no crate edge) |
| [input](../gameplay/input.md) | — | Haptics hints in telemetry (slip, kerb rumble); gameplay maps them to `HapticsCommand` |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `vehicles_*` tools |
| [verification](../ai-tooling/verification.md) | `GoldenStore`, `PlaytestBot` | Feel goldens, skid-pad and lap scenes, determinism scenes |

**Interface requests**

- **`WaterQuery` (environment)**: resolved. The trait, its CPU model and `sample_batch` live in
  the server-safe `euc_env_water`. The step takes `Option<StepWater>`, a `&dyn WaterQuery` and its
  tick; boats float on a flat sea (`VehicleWater::sea_level_m`) in a world without a `WaterWorld`.
- **`SurfaceType` grip data (physics)**: physics' material table carries `SurfaceType`; vehicles
  keeps grip in its own `SurfaceGripTable` keyed by `SurfaceType`. No change to physics needed.

## Performance budgets

Reference machine: console baseline (README §2.1). Benches in `euc_vehicles/benches`, CI perf gates.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Full-fidelity car step (pre-physics, incl. wheel queries) | ≤ 10 µs | 15 µs | `bench_car_full`. The example SUV takes 12.4 µs and the truck, on six wheels, 13.8 on a shared cloud machine (`bench_launch_list`, VEH-25) |
| Reduced-fidelity car step | ≤ 2 µs | 3 µs | `bench_car_reduced`. **Over the limit on a shared cloud machine**: the example car 3.8 µs, the sports car 3.6, the SUV 4.6, the truck 4.1; the hatchback 2.9 (VEH-25). An open miss for VER-20 |
| Kinematic car update | ≤ 0.2 µs | 0.3 µs | `bench_car_kinematic` |
| P4 sandbox client (v1): 32 Full + 60 Reduced + 58 Kinematic (150 total) | ≤ 0.4 ms | 1.0 ms (roadmap P4 gate) | `bench_traffic_150`, `euc.vehicles.tick` span |
| P5 dense city client (v1): 48 Full + 150 Reduced + 202 Kinematic (400 total) | ≤ 0.5 ms | 1.0 ms | `bench_city_traffic_400`. **0.75 to 0.90 ms driving along and 1.12 to 1.32 while the player jumps, on a shared cloud machine (VEH-23)**: an open miss for VER-20 and VEH-26 |
| P7 flagship city client (v3): 64 Full + 300 Reduced + 436 Kinematic (800 total) | ≤ 0.7 ms | 1.0 ms (14 workers) | `bench_city_traffic_800` |
| P7 server (150 participants at 128 Hz): 60 Full player vehicles | ≤ 0.15 ms | 0.3 ms | `bench_server_vehicles_128` |
| Re-simulation: 1 player vehicle × 16 ticks (client reconciliation) | ≤ 0.2 ms | 0.4 ms | `bench_vehicle_resim` |
| Boat with 64 buoyancy points | ≤ 12 µs | 20 µs | `bench_boat` |
| Helicopter / fixed-wing step | ≤ 8 µs | 15 µs | `bench_aircraft` |
| `predict_path`, 60 steps, Reduced | ≤ 40 µs | 80 µs | `bench_predict_path`. **237 µs on a shared cloud machine (VEH-11), over the limit**: 60 Reduced steps at their own row's budget are already 120 to 180 µs. An open miss for VER-20 |
| LOD promotion Kinematic → Full (incl. body from pool) | ≤ 20 µs | 50 µs | `bench_promote` |
| `VehicleNetState` size before delta compression | ≤ 32 B (car) | 48 B; 56 B for six wheels that stand on grounds of their own | serialisation test: a car 32 to 42 B, the example truck 41 to 43 B on one ground and 54 to 56 B on six (VEH-25) |
| Misprediction after quantised round-trip, 1 s of driving | < 5 cm | 10 cm | `net_roundtrip_drift` test |
| Memory, 800 vehicles | ≤ 2 MB runtime state | 4 MB | `MemTag::Vehicles` |
| Steady-state allocation | 0 | 0 | allocation-counting allocator |

Engine context: vehicles' pre-physics work counts against the ≤ 5 ms simulation path; its
critical-path share is 0.3 ms in the flagship city (README §2.3), and the rest runs as parallel jobs; the chassis bodies themselves are counted in physics' budget.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `rapier3d` `DynamicRayCastVehicleController` | latest stable (verify at implementation time) | 0 (P4 prototyping only) | First drivable car in days for P4 greybox | Simple friction model, no drivetrain, no LOD, not designed for re-simulation | Replace with our wheel/tyre/drivetrain modules before P4 ships; keep as a sanity baseline |
| Jolt Physics vehicle constraints (MIT, C++) | 5.x | Reference | Design reference for wheeled, tracked and motorcycle constraints | C++; constraint-based wheels cost more per vehicle | Study the motorcycle lean controller and track model |
| Pacejka "Tyre and Vehicle Dynamics" (book), brush and Magic Formula models | — | Reference | Tyre force models | Not code | Implement in-house (`BrushTyre`, `MagicFormulaTyre`) |
| `glam`/`euc_math` | — | 0 | Math | — | Owned by math |
| `egui_plot` (via editor) | latest stable | 0 | Live telemetry graphs in the tuning panel (editor only) | Editor-only | Moves to the in-house UI with the editor's v2 |

No Rust crate provides a production vehicle model covering cars, bikes, boats and aircraft with
deterministic re-simulation and LOD; the simulation is in-house from v1. The value of open source
here is reference models and test data, not code.

## Everything needed to be fully operational

- **Content**: starter vehicle set covering each class (hatchback, sports car, SUV, truck with trailer, motorbike, bicycle, speedboat, jet ski, helicopter, light aircraft) with tuned `VehicleDesc`s and feel goldens; default `SurfaceGripTable` for all project surface types.
- **Test tracks**: skid-pad (80 m), drag strip, slalom, kerb and pothole strip, jump ramp, off-road hill, water course with waves, airfield; placed in a test world 150 km from origin to exercise `f64` coordinates.
- **Editor tools**: vehicle tuning panel (live graphs of slip curves, wheel loads, torque, RPM; parameter sliders with undo; A/B desc comparison), wheel/suspension gizmos in the viewport, buoyancy point placement tool, seat and enter/exit point editor (editor-shell (studio) panels on our agent surface).
- **Physics features ready**: query snapshots, `Ccd::Swept`, batched sweeps, `PhysicsSnapshot` filtered by body (from [physics](physics.md) v1/v2).
- **Water**: `euc_env_water`'s server-safe `WaterQuery` linked in server builds.
- **AI hooks**: `VehicleCapabilities` and `predict_path` documented with examples for the gameplay and population writers (behaviour reaches vehicles only through gameplay).
- **Netcode harness**: re-simulation test that runs a vehicle through the reconciliation loop with injected latency and loss via `NetConditioner`.
- **Docs**: rustdoc with examples; `AGENT.md` listing the invariants below; a tuning guide for designers (what each parameter does, typical ranges).

### Definition of done (v1, P4)

- [ ] Items 1–9, 13–17 and 19–20 of "What to build" implemented behind this API (the roadmap's P4 scope: a car, a motorbike, a gravity cart, trucks as traffic); the ridden mount is `euc_gameplay::riding` (ANIM-25), and one gets into the others by GAME-15.
- [ ] The P4 car, motorbike and cart ride the streamed world without instability; the motorbike passes the blind feel test (≥ 4/5), and `euc_gameplay::riding`'s mount passes its own (GAME-76).
- [ ] Feel goldens recorded and approved by a human for every starter vehicle.
- [ ] Re-simulation determinism and net round-trip drift tests pass (P4 online: two riders in a race; 8-client soak at 30 Hz vehicle replication: VEH-17, done).
- [ ] P4 traffic scale met: 150 active vehicles near the player within ≤ 1 ms vehicle simulation.
- [ ] Agent surface registered with contract tests.

Later versions: P5 hardens v1 with the launch vehicle list, boats on water and law-response
pursuit inputs, at 400 active vehicles in the dense city. In P6, v2 networks the car, motorbike and mount
at session scale with rider and passenger prediction. In P7, v3 adds aircraft
(fixed-wing, 500 km/h), 800 active vehicles in the flagship city, the 128 Hz server budget at
150 participants, learned residual handling models for cheap Reduced fidelity, and towing and
trailers at scale.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Tyre model curves (peak slip, sign symmetry, zero load → zero force), drivetrain torque balance, gearbox shift logic, suspension forces, assists engage/disengage | All listed behaviours; ≥ 90% line coverage on tyre and drivetrain modules |
| Property | Random inputs never produce NaN/inf or energy gain on flat ground with zero throttle (total energy monotonic non-increasing ± 0.5%) | 10k random scenarios per PR, zero violations |
| Physics plausibility | Braking 100–0 km/h on dry asphalt, skid-pad lateral g, 0–100 times | Within ±5% of the desc's design targets |
| Stability | 300 km/h straight on bumpy road, 60 s; kerb strike at 150 km/h; parked on 20° slope 60 s | No oscillation > 1 cm body bob at steady state; creep < 1 cm per minute |
| Feel golden | Scripted manoeuvres per vehicle (trajectory samples) | Max deviation ≤ 10 cm/1° from approved golden; changes need human approval |
| Determinism | 1,000 vehicles × 2,000 ticks deterministic mode, worker counts 1/4/14 | Bit-identical state hashes |
| Re-simulation | Record 5 s of driving, restore at random ticks, re-simulate with same inputs | Bit-identical |
| Net round-trip | Quantise/unquantise `VehicleNetState` each tick for 1 s of aggressive driving | Drift < 5 cm, < 0.5° |
| LOD | Promote/demote 500 times along a route | No position discontinuity > 2 cm, no speed jump > 0.2 m/s |
| Perf | Bench table | Hard limits block merge; > 5% regression blocks unless approved |
| Soak | 1-hour city traffic soak with 800 vehicles and bot drivers | No vehicle lost (fell through world, stuck > 60 s) above 0.01%; no memory growth > 1% |
| Bot playtest | [verification](../ai-tooling/verification.md) driving bots crash, flip, ram, jump across test tracks | Zero NaN, zero tunnelling through roads, zero stuck-forever states |
| Fuzz | `VehicleDesc` and `VehicleNetState` deserialisation | 1 CPU-hour nightly, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton** and `VehicleDesc` schema with RON examples. Gate: compiles; schema export test.
2. **Spawner and ECS plumbing** (components, `VehicleSet`, chassis body creation). Gate: spawn/despawn tests.
3. **Wheel contacts and suspension** on query snapshots. Gate: parked-on-slope and bump tests.
4. **`TyreModel` + `BrushTyre`**, then `MagicFormulaTyre` and `LookupTyre` baking. Gate: tyre curve unit tests and property tests.
5. **Drivetrain and gearbox** (implicit solve). Gate: torque balance, airborne-wheel stability.
6. **Assists and aero**. Gate: braking/skid-pad plausibility.
7. **Telemetry and events**. Gate: audio/VFX consumer smoke test in a sample scene.
8. **Net state and pure `step_vehicle`**. Gate: re-simulation and round-trip drift tests.
9. **Fidelity LOD** with promotion/demotion. Gate: LOD continuity test; vehicle-count perf bench for the current phase (150 in P4, 400 in P5, 800 in P7).
10. **Boats** (P5 small boats; `WaterQuery` with flat-sea fallback). Gate: buoyancy equilibrium (floats at authored waterline ±2 cm).
11. **Damage model** with destruction integration. Gate: damage effect tests.
12. **AI interface** (`capabilities`, `predict_path`) with gameplay and population writer review. Gate: planner accuracy (predicted vs simulated end position within 1 m over 2 s).
13. **Tuning panel** (editor crate task) on the agent surface.
14. **Two-wheelers** (v1, P4), then **fixed-wing** for aircraft (v3, P7) and **helicopters** (unscheduled), one agent each.

### Context to give agents

- This doc; physics API (queries, snapshots, CCD) and invariants; `euc_math` `WorldPos`/`Spline`;
  ECS scheduling rules; the feel goldens and tuning guide; for netcode tasks, the
  prediction-lag-compensation doc's reconciliation section.

### Invariants to put in every prompt

1. `step_vehicle` is pure: output depends only on (desc, state, input, chassis, query snapshot, the motion of the dynamic bodies under the wheels and how many wheels stand on each, dt, wetness, fidelity, damage effects, tyre model, substeps, assists, surface and material tables), and with a hull the water, the tick and gravity.
2. All state needed to resume simulation is in `Wheels`, and in `VehicleNetState` within its rounding, plus chassis body state. `VehicleNetState` leaves out what held a dynamic body under a wheel.
3. Wheel queries read the last published physics snapshot, and `MovingGround` the world between two steps, before any vehicle has pushed; never the live mid-step world.
4. Forces are applied in entity order; no thread-order dependence.
5. No allocation in per-tick paths.
6. No NaN/inf leaves the module; invalid desc values are rejected at load with `VehicleError`.
7. Handling changes are visible only through `VehicleDesc`/tuning patches, never hidden constants.

### Known traps for agents

- Adding unrecorded smoothing state (filtered steering, cached slip) that breaks re-simulation.
- Making a feel golden pass by tuning damping until the car feels "dead"; feel goldens are paired with plausibility targets.
- Treating wheels as physics bodies with stiff joints (unstable at speed; rejected by design).
- Using frame `dt` instead of tick `dt` in telemetry-driven logic.
- Reading `WaterQuery` from a renderer-only implementation on the server.

### Human review required

- Feel golden approvals (a human drives it), default handling presets, tyre model changes,
  `VehicleNetState` layout (wire format), and any relaxation of determinism or perf gates.

## Agent surface

`VehiclesSurface`, behind this crate's `tools` feature, works on headless sessions; `euc_engine_mcp` registers it. The
tools that change a session need `world.write`, and `vehicles_run_manoeuvre` needs `session.manage`. Except for that one,
every tool takes the session it works on, and what only reads leaves the session's state hash as it was.

| Tool | Input beside `session` | Output | Side effects |
|---|---|---|---|
| `vehicles_list` | `near?`, `radius?` | the vehicles: entity, model, class, fidelity, place, speed, ticks an input is still held | None |
| `vehicles_spawn` | `desc`, `at`, `heading_deg?`, `speed_mps?`, `fidelity?` | entity, model id, `ride_height_m` | Spawns a vehicle; adds physics and vehicles to a session without them |
| `vehicles_set_input` | `entity`, `input`, `ticks` (3,600 at most) | `ticks` | Holds the input over what else writes it, then a neutral one for a tick. The held input is a component, so snapshots have it |
| `vehicles_telemetry` | `entity`, `ticks?` (600 at most), `wheels?` | `VehicleTelemetry` now, and of the last ticks | Records the last 600 ticks of the 8 vehicles named last, outside of the session's state |
| `vehicles_capabilities` | `entity` | `VehicleCapabilities` | None |
| `vehicles_predict_path` | `entity`, `inputs` (600 at most), `ticks_per_input?` (1 or 2) | a pose after each input | None |
| `vehicles_set_fidelity` | `entity`, `fidelity` | whether a `VehicleLod` was taken off | Sets the fidelity, which then no longer goes by distance |
| `vehicles_damage` | `entity`, `component` (its name), `amount`, `at?` | health left, phase | `damage_vehicle` |
| `vehicles_tune` | `entity`, `patch` | how many vehicles took it, whether damage was reset, the `inverse` patch | Changes the model, so every vehicle of it. A JSON merge patch that also reaches into lists by number; a field that is not there or an invalid description is refused and changes nothing. A loaded collider stays |
| `vehicles_run_manoeuvre` | `desc`, `manoeuvre` (`launch`, `brake_100_0`, `skidpad`, `step_steer`, `slalom`, `circle`), `grip?`, `speed_kmh?`, `radius_m?`, `compare_to?`, `session?` | `metrics`, `rolled_over`, `trajectory` (200 points at most), and with `compare_to` the `difference` of each metric | None: a world of its own, with the driver and ground of the handling tests |
| `vehicles_invariants` | — | the invariants above | None |

A `desc` is an example's name, the asset id of a model that the session has loaded, or a description in RON (64 KiB at
most). There is no `golden_diff`: no feel golden has been approved, so a manoeuvre is compared with another description's
(`reviews/veh11-ruling.md`). An editor's undo of a patch is its `inverse`.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P4–P5 | P4: a car, a motorbike, a gravity cart, road traffic and a ridden mount (`euc_gameplay::riding`), with brush tyres, drivetrain, assists, aero, damage states, LOD, net state (8-client soak, 30 Hz), AI riders, tuning panel; 150 active vehicles. P5: the launch vehicle list, boats, law-response pursuit inputs, 400 active vehicles | P6 needs the car, motorbike and mount networked at session scale; the 400-vehicle bench exceeds 1 ms |
| v2 | P6 | The car, motorbike and mount networked at session scale (150 participants at 60 Hz; 128 Hz for sessions of 48 or fewer) with rider and passenger prediction, articulated off-road mode, tyre temperature/wear, slipstream | P7 needs fixed-wing aircraft and 800 active vehicles; the 800-vehicle bench exceeds 1 ms; designers ask for per-surface deformation (mud ruts, snow) |
| v3 | P7 | Fixed-wing aircraft at 500 km/h, 800 active vehicles, learned residual handling models for Reduced fidelity (small MLPs trained on Full-model data), trailers and towing at scale, terrain deformation coupling, GPU-batched Kinematic traffic, cross-shard vehicle handoff (`ShardHandoff` with passengers) | — (10-year target) |

10-year notes: agents will generate vehicles from a description ("1970s muscle car, rear-wheel
drive, loose in the wet"). The `VehicleDesc` schema plus `vehicles_run_manoeuvre` let an agent
iterate tuning to plausibility targets headlessly; humans approve feel.

## Risks and open questions

- **Feel is subjective.** Mitigation: feel goldens plus human sign-off per vehicle; plausibility ranges catch broken physics, humans judge fun.
- **Re-simulation cost spikes** on high-latency clients (many ticks to replay). Mitigation: cap at 32 ticks; beyond that snap with smoothing; budgeted in netcode.
- **Wheel contact on streamed terrain seams** (heightfield edges, road splines). Mitigation: shape sweeps not rays at Full fidelity; seam test track.
- **Traffic density vs CPU.** 800 vehicles is near budget. Mitigation: population controls Full/Reduced caps; Kinematic paths are cheap.
- **Open question**: should Kinematic traffic move to a GPU or SIMD batch path owned by population instead of here? Lean: keep the model here, let population batch calls.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| VEH-D1 | One chassis body per wheeled vehicle; wheel state in vehicle SoA (raycast/shape-cast vehicle) | Cheap, stable at speed, easy rollback | Wheels as jointed bodies (unstable, costly); fully kinematic cars (no physical interaction) |
| VEH-D2 | Brush tyre model by default, Magic Formula optional, with a lookup in its place for Reduced | Physically grounded, few parameters, tunable | Magic Formula only (many coefficients, hard for designers); pure friction cones (arcade only) |
| VEH-D3 | Implicit drivetrain solve with torque-limited couplings | Stable with airborne or locked wheels | Explicit integration (needs tiny steps) |
| VEH-D4 | Three fidelity LODs with stateful promotion | Hits 800-vehicle budget without pops | Single fidelity (too costly); despawn/respawn (visible pops) |
| VEH-D5 | Pure `step_vehicle` and complete `VehicleNetState` | Prediction and replays require it | Hidden state in systems |
| VEH-D6 | Environment inputs (water, wetness, wind) arrive as caller-supplied values or traits. The step takes water as the `WaterQuery` trait; only the plugin reads the `WaterWorld` resource, and so links `euc_env_water`, `euc_weather` and `euc_terrain` (VEH-13; both server and layer checks pass) | Avoids layer edges to time-weather and renderer | Direct dependency on `euc_weather` / renderer |
| VEH-D7 | Kinematic traffic follows caller-supplied `KinematicPath` | Vehicles stays independent of population and navigation | Vehicles reading `LaneGraph` (creates cycle with population) |
| VEH-D8 | A Kinematic vehicle has a body if whoever owns it asks for one (`give_path_body`) | The owner knows who is near, and the path stays the only one that moves it | `vehicles.lod` decides, and makes it Reduced: then nobody drives it |
