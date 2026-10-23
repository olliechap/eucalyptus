# Phase 4: *Scrub Derby* (emu racing on the fringe)

> **Archived.** This roadmap is superseded by the build plan, [`docs/game-engine/build/`](../../build/README.md),
> which sets the order of work. It is kept because module specs and the build plan cite its phase
> levels, budgets and gates (P1 to P7).

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Game | *Scrub Derby*: Nor Dunphy's board on the scrub fringe, raced on an emu or a dirt bike, plus the other races that use those roads |
| Players | 1; drop-in co-op for a race is two players, as the wiki's tier B co-op. The replication soak still runs 8 clients on the streamed roads |
| Platforms | Windows, Linux; PC store |
| Engine goal | A seamless streamed world at speed: world partition, streaming, terrain, time and weather, vehicles |
| Previous phase | [P3 *Night Shift*](phase-3-night-shift.md) |
| Next phase | [P5 *Aus Vegas*](phase-5-aus-vegas.md) |
| Overview | [Roadmap](README.md) |

## 1. Why this slice

*Scrub Derby* is a race night you can finish. Bet with Jarrod, stay on the bird or eat dirt, and clear Nor's board. You do not need the Teeth, the chapters or a garage full of cars. In the full game it opens after *Emus Don’t Brake*. This phase hands you the whistle at the start so the night can be played.

**Picture**: 3D, third person. On the emu and the dirt bike, a chase camera close enough to read the bird's feet, the lean, and the ground you are not going to stop for. In the ute, the feel spec's driving camera: 5.5 m back, field of view widening by 8° at top speed, look-back on a held button. The emu is a mount, not a car, so it does not use the ute's chase distance.

## 2. Game design and scope

**Look and feel**: Red dirt, saltbush, and two containers on the sanctuary fence. Dunphy's Bird Hire, a chalk board under a shot-up highway sign, the scrub going south. The calm round is daylight. The third round is the fringe after dark. The final is dusk, every punter on a bird. The screen is the animal under you and the course in front, with no brake but the whistle. Jarrod calls the book. Heels, the bird, the bike, the wind. On-clock hi-vis in the distance is a temper spike, not scenery.

**The session**: One night on Nor's board. You put money on yourself, pick the emu or the Goanna TX250, and ride. Steer the emu with your weight. Stop it with the Dunphy whistle. Mash, pass hi-vis, or ride near gunfire and the temper meter fills; a full meter bucks you off. The dirt bike is easier to stop and harder to keep up. Four Derby rounds: calm birds, temperament, night, the final. The night pays out from Jarrod's book, or it laughs at you. You have finished the game when you have stayed on for the final and cleared the other three challenges on that same board: Emu Express, Checkpoint Chicken and Hard Bird. The road courses on this ground (Clem's Logbook Sprints, Wombat Road, the salt pan, Aldous Descent) are the rest of the same map, not a second game. You come back because the odds change, the night round bucks you, and a second player can take the other bird.

**Content**

- Nor's board, all four challenges: Scrub Derby, Emu Express (FIFO lunches and hangover cures across Camp Yellow against the clock), Checkpoint Chicken (ride the Redline booms without being stopped), Hard Bird (the emu jumps off Skeleton Row ramps).
- The Derby rounds: calm birds, emu temperament, night, and the final at dusk with every punter on a bird.
- The other races that sit on this ground, so the streamed roads are a game and not a single loop: Clem's Logbook Sprints (Scrub Gate to the red-dirt lip), Wombat Road (Scrub Gate to the Halfway roadhouse and back), Salt Pan Speed Trials (the old salt flats), Aldous Descent (Aldous Jump-Up to the salt pan, on the billy cart the full game awards; here the cart is the vehicle for that hill).
- Mounts and vehicles this phase actually rides: the emu, the Goanna TX250 dirt bike, the fringe-yard loaner ute (Troy's own ute waits for *Ute Grit* in P5). Light traffic on the haul road is the road trains and haul trucks the wiki already puts there day and night.
- The ground: Dunphy's Bird Hire (two containers on the sanctuary fence), the scrub fringe, Bobert Swirlin Sanctuary's fence line, Camp Yellow's edge for Emu Express, Scrub Gate, the red dirt road, the scrub highway, the salt flats, Aldous Jump-Up, Halfway. The rest of the Zone frame streams as greybox so a scripted run can cross it.
- Day, night and weather on that ground, including the Derby's night round. Red dirt and the salt pan use the feel spec's surface grip.
- Photo mode and a replay of a race.
- Two-player drop-in on a race. That is the wiki's co-op, pulled forward onto this course. It is not an 8-player free-roam mode. Eight clients remain the replication soak.

**Out of scope**: the Teeth, the Drag, on-foot missions, heat as a city system, the Drink, boats, the plane, *Emus Don’t Brake* itself (P5 tells that story; here the whistle is already in your hand). The Zone frame still streams, so a ride can cross it. Only the fringe and these courses are dressed. That greybox is not a place you are asked to play.

**Who makes it**: Agents generate the bird, the bike, the loaner ute, the containers, the saltbush, the dust, the UI and the race audio. One person approves the bird and the course before a round ships: if the emu reads as a car, the batch is rejected. There is no environment-art team. Agents write the props, the mount and the sounds in their own harness, and the [asset database](../../modules/assets/asset-database.md) checks their provenance and budgets. [Procedural generation](../../modules/world/procedural-generation.md) builds the scrub and the roads from the GeoJSON. The [asset pipeline](../../modules/assets/asset-pipeline.md) cooks per cell. The world editor is where an approved course is laid. [Population](../../modules/game-ai/population.md) spawns the haul-road traffic.

## 3. Engine modules and maturity

Everything from P3 carries forward. New or hardened in P4:

| Module | Level | What P4 needs |
|---|---|---|
| [Runtime kernel](../../modules/core/runtime-kernel.md) | v2 | Streaming-aware job priorities with deadlines |
| [Memory](../../modules/core/memory.md) | v2 | Per-subsystem budgets with pressure events driving streaming eviction |
| [Math](../../modules/core/math.md) | v2 | `WorldPos` (`f64`) everywhere in storage and networking; camera-relative `f32` rendering |
| [ECS](../../modules/core/ecs.md) | v2 | In-house storage and scheduler per its evolution path; batched cell spawn/despawn |
| [Reflection](../../modules/core/reflection.md) | v2 | Fast binary path for cell data, migrations for world data |
| [Diagnostics](../../modules/core/diagnostics.md) | v2 | Streaming and hitch heatmaps by world location |
| [Asset pipeline](../../modules/assets/asset-pipeline.md) | v2 | Cook farm, shared remote derived-data cache, per-cell cooking, HLOD and meshlet processors |
| [IO and streaming](../../modules/assets/io-streaming.md) | v2 | Deadline-based scheduler, GPU decompression path, prefetch from the rider's velocity |
| [Asset database](../../modules/assets/asset-database.md) | ↑ | Provenance and budget rules for the agent-made bird, bikes, scrub props and race audio; a person approves each batch on the task board |
| [World partition](../../modules/world/world-partition.md) | v1 | Cells across the Zone frame, streaming sources with look-ahead, HLOD, data layers for race routes |
| [Terrain and foliage](../../modules/world/terrain-foliage.md) | v1 | The frame's heightfield, red dirt and saltbush, roads conformed to terrain, GPU foliage |
| [Procedural generation](../../modules/world/procedural-generation.md) | v1 | Scrub macro shape, the highway and the haul road, scatter along the fringe |
| [Time and weather](../../modules/world/time-weather.md) | v1 | World clock, weather state machine, wind, wetness for grip; the Derby night round |
| [RHI](../../modules/rendering/rhi.md) | v2 | Native Vulkan and D3D12 backends, bindless heaps, async compute |
| [Renderer](../../modules/rendering/renderer.md) | v2 | Persistent GPU scene, virtual texturing, multi-view |
| [Geometry](../../modules/rendering/geometry.md) | v2 | Virtualised geometry with streamed pages, GPU-driven two-pass culling, impostors |
| [Materials and shaders](../../modules/rendering/materials-shaders.md) | ↑ | Red dirt, salt pan, the bird, bike and ute |
| [Lighting and GI](../../modules/rendering/lighting-gi.md) | ↑ | Real-time GI, virtual shadow maps, night on the fringe |
| [Environment rendering](../../modules/rendering/environment.md) | v1 | Physically based sky, volumetric clouds and fog, the dry salt and the dust |
| [Post and upscaling](../../modules/rendering/post-upscaling.md) | v2 | Upscaler plugins, dynamic resolution, motion blur tuned for speed |
| [Physics](../../modules/simulation/physics.md) | v2 | Large-world broadphase, CCD for the bike and the ute, heightfield colliders |
| [Vehicles](../../modules/simulation/vehicles.md) | v1 | Ute and dirt bike: tyre model, suspension, drivetrain, damage states, AI riders, net state. The emu is a mount on the character controller (weight, heels, whistle, temper), not a wheeled vehicle |
| [Animation](../../modules/simulation/animation.md) | ↑ | Mount and dismount, rider lean, the buck |
| [Audio engine](../../modules/audio/audio-engine.md) | ↑ | The bird, the bike, tyre and wind, the whistle |
| [Navigation](../../modules/game-ai/navigation.md) | ↑ | Lane graph for the haul-road traffic; the Derby field follows the course |
| [Population](../../modules/game-ai/population.md) | v1 | Ambient traffic density on the haul road; spawn and despawn around streaming sources |
| [Input](../../modules/gameplay/input.md) | ↑ | Emu (weight, heels, whistle), bike and ute, wheel support where a wheel is fitted |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | ↑ | Mount and enter/exit, race rules, Jarrod's book, a save of the board; the replay viewer and photo mode (`euc_gameplay_camera`) |
| [UI runtime](../../modules/gameplay/ui-runtime.md) | ↑ | The board, the temper meter, a map of the fringe, race HUD |
| [Player settings](../../modules/gameplay/player-settings.md) | ↑ | View distance, foliage, volumetrics, shadow distance. Wheel rows only while a wheel is connected |
| [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | ↑ | Race and challenge definitions |
| [Replication](../../modules/networking/replication.md) | ↑ | Cell-based relevancy on the streamed frame; 8-client soak, 2-player races |
| [Prediction and lag compensation](../../modules/networking/prediction-lag-compensation.md) | ↑ | Prediction for the bike, the ute and the emu mount |
| [Online services](../../modules/networking/online-services.md) | ↑ | Drop-in race sessions, friends, presence |
| World editor | v2 | Partition-aware editing, region loading, terrain sculpt/paint, road splines, one file per actor |
| Graph tools | ↑ | Procedural generation graphs with live preview |
| Collaboration | ↑ | One file per actor for the fringe |
| [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md) | v2 | Parallel content tasks per region, each reviewed on the task board |
| [Engine MCP](../../modules/ai-tooling/engine-mcp.md) | v2 | World queries, region load control, streaming stats; spec search over world-data formats and procgen graphs |
| [Verification](../../modules/ai-tooling/verification.md) | v2 | Streaming gates: scripted runs at the 300 km/h engine gate, hitch detection, memory soak |
| [Build system](../../modules/build-ops/build-system.md) | v2 | Distributed builds and remote cache |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | ↑ | Delta patching with content-defined chunking |

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 Frame | World partition v1, deadline streaming, `f64` positions, terrain on the Zone frame, one rideable emu and one dirt bike on greybox scrub | A scripted crossing of the frame hits no hitch above 2× budget |
| M2 The Derby | The fringe course at final quality: Bird Hire, the fence, scrub, night, the four Derby rounds, Jarrod's book, traffic on the haul road | The course passes the streaming gate; blind feel for the bird and the bike ≥ 4/5 |
| M3 The board and the roads | Emu Express, Checkpoint Chicken, Hard Bird, Clem's sprints, Wombat Road, the salt pan, Aldous Descent | Scripted runs of every course nightly; memory flat over 1 hour |
| M4 Co-op and polish | Two-player drop-in on a race, photo mode, replays, the 8-client soak | Two players finish a Derby; the soak reports no desyncs over 2 hours |
| M5 Ship | PC store release | Exit criteria met |

## 5. How developers and AI agents build it

**People**: an architect, a world-tech lead, a designer for the bird and the bike, and one approver for the generated fringe. Agents make the models, the textures, the animation, the audio and the dressing. The designer owns the temper meter and the whistle. The approver accepts or rejects a region.

**Agents**

- *World-tech implementers* build partition, streaming v2, terrain and HLOD against the scripted runs.
- *Procgen agents* author scrub, highway and haul-road graphs from the GeoJSON. A person approves the course, not a dressing team.
- *Region content agents* generate the fringe and submit it through collaboration (studio). A person accepts or rejects the region.
- *Vehicle agents* implement the tyre model and the emu mount. The handling designer owns the temper meter and the whistle.
- *Perf agents* run the drive benchmarks and file hitch heatmaps.

**Key practice**: every change that touches world data, streaming, rendering or physics runs the scripted high-speed routes and fails on a late cell or a frame above 2× budget.

**Example agent-sized tasks**

- "Add velocity look-ahead to `StreamingSource` per [world partition](../../modules/world/world-partition.md); prove on the scrub highway at the 300 km/h gate that no cell arrives after its deadline."
- "Implement the emu temper meter: mash, on-clock hi-vis, and nearby gunfire fill it; the whistle empties the brake and calls the nearest bird."
- "Lay Scrub Derby's four rounds as race data on the fringe course, with a bot that finishes the calm round and falls off the night round when the meter is forced full."

## 6. Performance targets

| Metric | Target |
|---|---|
| Frame rate | 60 fps on PC min (1080p internal with upscaling), 120 fps on PC high |
| Streaming | No visible pop-in (0 `world.pop_in` events in `drive_300`) and no frame above 2× budget at the 300 km/h engine gate across the frame |
| Cell arrival | 100% of cells resident before their deadline on scripted routes |
| IO throughput | Sustained 1.5 GB/s compressed on NVMe without frame impact |
| Memory | ≤ 10 GB RAM, ≤ 6 GB VRAM on PC min |
| CPU game + render submission | ≤ 5 ms + ≤ 4 ms |
| Traffic budget | 150 active vehicles near the player within ≤ 1 ms simulation (engine gate; the dressed road is the haul-road traffic) |
| Online | Two riders in a race; 8-client soak at 30 Hz vehicle replication, ≤ 32 KB/s downstream per client |
| Load | Boot to the fringe ≤ 15 s |

## 7. Exit criteria

- [ ] *Scrub Derby* and the rest of this phase's board released on a PC store, with two-player drop-in on a race.
- [ ] §6 targets met on scripted routes and in telemetry heatmaps.
- [ ] A full-frame run at the 300 km/h gate with zero frames over 2× budget.
- [ ] Modules listed at v2 in §3 meet their v2 Definitions of done.
- [ ] At least half of the fringe dressing produced by agents and approved by artists, with provenance recorded.
- [ ] Crash-free sessions ≥ 99.5%.
- [ ] P1–P4 replay and ride suites run in CI.

## 8. Risks

| Risk | Mitigation |
|---|---|
| Streaming hitches only appear once the scrub is dressed | The Derby course is final density in M2; gates run from M1 |
| The bird feels like a car | The mount reuses the character controller; the whistle is the only brake; a handling designer owns it from M1 |
| v2 rewrites (ECS, RHI, geometry) destabilise the phase | Rewrites land behind existing APIs, with A/B perf runs before the switch |
| The frame is bigger than the dressed course | Greybox the rest and stream it; do not pretend the Teeth are finished in this phase |
| Large-world precision bugs | `WorldPos` tests at the far corner of the frame; that corner is a standard route |
