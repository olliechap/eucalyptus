# Phase 4: a streamed open world with vehicles

> **Archived.** This roadmap is superseded by the build plan, [`docs/game-engine/build/`](../../build/README.md),
> which sets the order of work. It is kept because module specs and the build plan cite its phase
> levels, budgets and gates (P1 to P7).

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-23 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Game | A racing or driving game across a large streamed landscape, chosen when the phase is built |
| Players | 1; two-player drop-in on a race. The replication soak runs 8 clients on the streamed roads |
| Platforms | Windows, Linux; PC store |
| Engine goal | A seamless streamed world at speed: world partition, streaming, terrain, time and weather, vehicles |
| Previous phase | [P3a and P3b: a third-person action slice, then online](phase-3-action-slice.md) |
| Next phase | [P5: a single-player open city](phase-5-open-city.md) |
| Overview | [Roadmap](README.md) |

## 1. What the phase game must be

The P4 game is a set of races or drives a player can finish, on a large landscape that streams with
no loading screens. Which game it is gets decided when the phase is built. It has to exercise:

- **A large world frame** (about 11 km × 11 km) that streams end to end, with one region dressed at
  final quality and the rest streamed as greybox so a scripted run can cross it.
- **Vehicles**: at least one car and one motorbike on the tyre model, plus one ridden mount on the
  character controller if the game wants a vehicle that is not wheeled.
- **Light ambient traffic** on the roads, from population v1 and the lane graph.
- **Terrain and foliage** generated from map data, with roads conformed to the terrain and surfaces
  that change grip.
- **Day, night and weather**, including a night race.
- **Several courses** on the same map, so the streamed roads are a game and not a single loop.
- **Photo mode and race replays.**
- **Two-player drop-in** on a race. Eight clients remain the replication soak, not a free-roam mode.

**Picture**: 3D, third person. A chase camera on vehicles; for cars, the feel spec's driving camera
(5.5 m back, field of view widening by 8° at top speed, look-back on a held button).

## 2. Scope

**Out of scope**: dense city districts, on-foot missions, boats, aircraft.

**Who makes it**: Agents generate the vehicles, the props, the foliage, the effects, the UI and the
race audio. One person approves each vehicle and each course before it ships. Agents write the
props and sounds in their own harness, and the [asset database](../../modules/assets/asset-database.md)
checks their provenance and budgets. [Procedural generation](../../modules/world/procedural-generation.md)
builds the landscape and the roads from map data. The [asset pipeline](../../modules/assets/asset-pipeline.md)
cooks per cell. The world editor (studio) is where an approved course is laid.
[Population](../../modules/game-ai/population.md) spawns the traffic.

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
| [IO and streaming](../../modules/assets/io-streaming.md) | v2 | Deadline-based scheduler, GPU decompression path, prefetch from the player's velocity |
| [Asset database](../../modules/assets/asset-database.md) | ↑ | Provenance and budget rules for the agent-made vehicles, props and race audio; a person approves each batch on the task board |
| [World partition](../../modules/world/world-partition.md) | v1 | Cells across the world frame, streaming sources with look-ahead, HLOD, data layers for race routes |
| [Terrain and foliage](../../modules/world/terrain-foliage.md) | v1 | The frame's heightfield, surface layers and foliage, roads conformed to terrain, GPU foliage |
| [Procedural generation](../../modules/world/procedural-generation.md) | v1 | Landscape macro shape, roads, scatter |
| [Time and weather](../../modules/world/time-weather.md) | v1 | World clock, weather state machine, wind, wetness for grip; a night race |
| [RHI](../../modules/rendering/rhi.md) | v2 | Native Vulkan and D3D12 backends, bindless heaps, async compute |
| [Renderer](../../modules/rendering/renderer.md) | v2 | Persistent GPU scene, virtual texturing, multi-view |
| [Geometry](../../modules/rendering/geometry.md) | v2 | Virtualised geometry with streamed pages, GPU-driven two-pass culling, impostors |
| [Materials and shaders](../../modules/rendering/materials-shaders.md) | ↑ | Terrain surfaces and the vehicles |
| [Lighting and GI](../../modules/rendering/lighting-gi.md) | ↑ | Real-time GI, virtual shadow maps, night across the landscape |
| [Environment rendering](../../modules/rendering/environment.md) | v1 | Physically based sky, volumetric clouds and fog, dust |
| [Post and upscaling](../../modules/rendering/post-upscaling.md) | v2 | Upscaler plugins, dynamic resolution, motion blur tuned for speed |
| [Physics](../../modules/simulation/physics.md) | v2 | Large-world broadphase, CCD for vehicles, heightfield colliders |
| [Vehicles](../../modules/simulation/vehicles.md) | v1 | Car and motorbike: tyre model, suspension, drivetrain, damage states, AI drivers, net state. A ridden mount, if the game has one, is on the character controller, not a wheeled vehicle |
| [Animation](../../modules/simulation/animation.md) | ↑ | Mount and dismount, rider lean, enter and exit |
| [Audio engine](../../modules/audio/audio-engine.md) | ↑ | Engines, tyres and wind |
| [Navigation](../../modules/game-ai/navigation.md) | ↑ | Lane graph for traffic; AI racers follow the course |
| [Population](../../modules/game-ai/population.md) | v1 | Ambient traffic density on the roads; spawn and despawn around streaming sources |
| [Input](../../modules/gameplay/input.md) | ↑ | Vehicle and mount controls, wheel support where a wheel is fitted |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | ↑ | Mount and enter/exit, race rules, saved race results; the replay viewer and photo mode (`euc_gameplay_camera`) |
| [UI runtime](../../modules/gameplay/ui-runtime.md) | ↑ | A world map, race HUD |
| [Player settings](../../modules/gameplay/player-settings.md) | ↑ | View distance, foliage, volumetrics, shadow distance. Wheel rows only while a wheel is connected |
| [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | ↑ | Race and challenge definitions |
| [Replication](../../modules/networking/replication.md) | ↑ | Cell-based relevancy on the streamed frame; 8-client soak, 2-player races |
| [Prediction and lag compensation](../../modules/networking/prediction-lag-compensation.md) | ↑ | Prediction for vehicles and mounts |
| [Online services](../../modules/networking/online-services.md) | ↑ | Drop-in race sessions, friends, presence |
| World editor (studio) | v2 | Partition-aware editing, region loading, terrain sculpt/paint, road splines, one file per actor |
| Graph tools (studio) | ↑ | Procedural generation graphs with live preview |
| Collaboration (studio) | ↑ | One file per actor for the world |
| [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md) | v2 | Parallel content tasks per region, each reviewed on the task board |
| [Engine MCP](../../modules/ai-tooling/engine-mcp.md) | v2 | World queries, region load control, streaming stats; spec search over world-data formats and procgen graphs |
| [Verification](../../modules/ai-tooling/verification.md) | v2 | Streaming gates: scripted runs at the 300 km/h engine gate, hitch detection, memory soak |
| [Build system](../../modules/build-ops/build-system.md) | v2 | Distributed builds and remote cache |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | ↑ | Delta patching with content-defined chunking |

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 Frame | World partition v1, deadline streaming, `f64` positions, terrain on the world frame, one drivable car and one motorbike on greybox | A scripted crossing of the frame hits no hitch above 2× budget |
| M2 First course | One course at final quality: dressing, night, weather, traffic | The course passes the streaming gate; blind feel for each vehicle ≥ 4/5 |
| M3 Every course | The remaining courses on the same map | Scripted runs of every course nightly; memory flat over 1 hour |
| M4 Co-op and polish | Two-player drop-in on a race, photo mode, replays, the 8-client soak | Two players finish a race; the soak reports no desyncs over 2 hours |
| M5 Ship | PC store release | Exit criteria met |

## 5. How developers and AI agents build it

**People**: an architect, a world-tech lead, a designer for vehicle handling, and one approver for the
generated world. Agents make the models, the textures, the animation, the audio and the dressing.

**Agents**

- *World-tech implementers* build partition, streaming v2, terrain and HLOD against the scripted runs.
- *Procgen agents* author landscape and road graphs from map data. A person approves the course.
- *Region content agents* generate a region and submit it through collaboration (studio). A person accepts or rejects the region.
- *Vehicle agents* implement the tyre model and any mount. The handling designer owns the tuning.
- *Perf agents* run the drive benchmarks and file hitch heatmaps.

**Key practice**: every change that touches world data, streaming, rendering or physics runs the
scripted high-speed routes and fails on a late cell or a frame above 2× budget.

**Example agent-sized tasks**

- "Add velocity look-ahead to `StreamingSource` per [world partition](../../modules/world/world-partition.md); prove on a scripted highway run at the 300 km/h gate that no cell arrives after its deadline."
- "Lay a course's rounds as race data, with a bot that finishes each round."

## 6. Performance targets

| Metric | Target |
|---|---|
| Frame rate | 60 fps on PC min (1080p internal with upscaling), 120 fps on PC high |
| Streaming | No visible pop-in (0 `world.pop_in` events in `drive_300`) and no frame above 2× budget at the 300 km/h engine gate across the frame |
| Cell arrival | 100% of cells resident before their deadline on scripted routes |
| IO throughput | Sustained 1.5 GB/s compressed on NVMe without frame impact |
| Memory | ≤ 10 GB RAM, ≤ 6 GB VRAM on PC min |
| CPU game + render submission | ≤ 5 ms + ≤ 4 ms |
| Traffic budget | 150 active vehicles near the player within ≤ 1 ms simulation (engine gate) |
| Online | Two players in a race; 8-client soak at 30 Hz vehicle replication, ≤ 32 KB/s downstream per client |
| Load | Boot to the world ≤ 15 s |

## 7. Exit criteria

- [ ] The game released on a PC store, with two-player drop-in on a race.
- [ ] §6 targets met on scripted routes and in telemetry heatmaps.
- [ ] A full-frame run at the 300 km/h gate with zero frames over 2× budget.
- [ ] Modules listed at v2 in §3 meet their v2 Definitions of done.
- [ ] At least half of the world dressing produced by agents and approved by a person, with provenance recorded.
- [ ] Crash-free sessions ≥ 99.5%.
- [ ] P1–P4 replay and drive suites run in CI.

## 8. Risks

| Risk | Mitigation |
|---|---|
| Streaming hitches only appear once the world is dressed | The first course is final density in M2; gates run from M1 |
| A mount feels like a car | The mount reuses the character controller; a handling designer owns it from M1 |
| v2 rewrites (ECS, RHI, geometry) destabilise the phase | Rewrites land behind existing APIs, with A/B perf runs before the switch |
| The frame is bigger than the dressed region | Greybox the rest and stream it; do not pretend the whole frame is finished in this phase |
| Large-world precision bugs | `WorldPos` tests at the far corner of the frame; that corner is a standard route |
