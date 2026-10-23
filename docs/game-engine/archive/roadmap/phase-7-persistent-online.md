# Phase 7: a persistent online world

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
| Game | The P5 city as a persistent shared world, with the single-player story still in the build |
| Players | 1 for the story; persistent sessions of the same world; competitive sessions up to the 150-player budgets from P6, with 128 Hz in the densest pockets at v3 |
| Platforms | All README §2.1 tiers: consoles, PC, cloud streaming; a dedicated server fleet |
| Engine goal | Every module at v3: server meshing, persistence, the flagship budgets |
| Previous phase | [P6: sessions at scale](phase-6-sessions.md) |
| Next phase | Ongoing live operation |
| Overview | [Roadmap](README.md) |

## 1. What the phase game must be

The P7 game is the same city, still there tomorrow. P5 is the city alone; P6 is one activity with
other people; P7 is coming back to the same property, with your vehicles and records kept and other
people still in the world. It has to exercise:

- **Server meshing**: one persistent session spans many servers covering the world frame. Crossing
  a boundary does not hitch, cut the camera, or drop a vehicle or a passenger.
- **Persistence**: properties, owned items, vehicle damage and activity records persist.
- **The single-player story** still playable from the same build.
- **The P6 activities and budgets**: 150 participants at 60 Hz, and 128 Hz in the densest pockets
  at ≤ 6 ms server CPU with 150 connected.
- **The engine's v3 world budgets** (200+ km² capability, 500 km/h streaming, the pedestrian and
  vehicle counts in the main doc), proved by engine soaks and scripted runs on the real map,
  including a scripted flight.
- **Private-server mods** in a WASM sandbox, unable to switch off the game's protected rules.

**Picture**: P5's cameras, on a world that does not unload when you log off.

## 2. Scope

**Out of scope**: a new map, a second playable protagonist, and activities the game's design does
not describe.

**Who makes it**: The city is the one P5 already approved. Agents generate only what a live week
adds. A person approves that each addition fits the world. The
[asset database](../../modules/assets/asset-database.md) holds provenance for that variation. The
[asset pipeline](../../modules/assets/asset-pipeline.md) cooks it into the same world.
[Online services](../../modules/networking/online-services.md) stores the persistent records.
Replication's `ShardHandoff` moves players between servers. A person still signs voice and the
civilian rule.

## 3. Engine modules and maturity

Every module reaches **v3** in P7 per its doc's evolution path. Highlights:

| Area | Modules | P7 requirement |
|---|---|---|
| Foundation | [Runtime kernel](../../modules/core/runtime-kernel.md), [memory](../../modules/core/memory.md), [math](../../modules/core/math.md), [ECS](../../modules/core/ecs.md), [platform](../../modules/core/platform.md), [reflection](../../modules/core/reflection.md), [diagnostics](../../modules/core/diagnostics.md) | The flagship entity and memory budgets; all platforms; flagship soak green |
| Content and streaming | [Asset pipeline](../../modules/assets/asset-pipeline.md), [IO and streaming](../../modules/assets/io-streaming.md), [asset database](../../modules/assets/asset-database.md) | Full-world cook under the main doc's warm-cache budget; streaming across the frame at the high-speed gate and in flight; provenance on every asset |
| World | [World partition](../../modules/world/world-partition.md), [terrain and foliage](../../modules/world/terrain-foliage.md), [procedural generation](../../modules/world/procedural-generation.md), [time and weather](../../modules/world/time-weather.md) | The world frame, chapter build-out as data, server-side partition for meshing |
| Rendering | [RHI](../../modules/rendering/rhi.md), [renderer](../../modules/rendering/renderer.md), [geometry](../../modules/rendering/geometry.md), [materials and shaders](../../modules/rendering/materials-shaders.md), [character rendering](../../modules/rendering/character-rendering.md), [lighting and GI](../../modules/rendering/lighting-gi.md), [environment rendering](../../modules/rendering/environment.md), [post and upscaling](../../modules/rendering/post-upscaling.md), [VFX](../../modules/rendering/vfx.md) | The main doc's rendering targets on the city: night, water, crowd budgets at v3 (2,000 / 800) |
| Simulation | [Physics](../../modules/simulation/physics.md), [vehicles](../../modules/simulation/vehicles.md), [destruction](../../modules/simulation/destruction.md), [animation](../../modules/simulation/animation.md) | Aircraft; persistent destruction inside a session; mounts and the launch vehicles at v3 |
| Audio | [Audio engine](../../modules/audio/audio-engine.md) | Radio and PA voices, the city's emitters, spatial voice |
| Game AI | [Navigation](../../modules/game-ai/navigation.md), [behaviour](../../modules/game-ai/behavior.md), [population](../../modules/game-ai/population.md) | The v3 population budgets; the law response; civilian safety held with other players present |
| Gameplay | [Input](../../modules/gameplay/input.md), [gameplay framework](../../modules/gameplay/gameplay-framework.md), [scripting](../../modules/gameplay/scripting.md), [UI runtime](../../modules/gameplay/ui-runtime.md), [player settings](../../modules/gameplay/player-settings.md), [narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | The single-player story and the persistent profile; machine settings stay on the device when the profile roams; WASM mods sandboxed on private servers |
| Networking | [Transport](../../modules/networking/transport.md), [replication](../../modules/networking/replication.md), [prediction and lag compensation](../../modules/networking/prediction-lag-compensation.md), [anti-cheat](../../modules/networking/anti-cheat.md), [online services](../../modules/networking/online-services.md) | Server meshing with a seamless handoff across the frame; persistent items, damage and properties; 150 participants at 128 Hz in the densest pockets |
| Editor | Editor shell, world editor, graph tools, collaboration (studio) | The city team and their agents on one world |
| AI tooling | [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md), [engine MCP](../../modules/ai-tooling/engine-mcp.md), [verification](../../modules/ai-tooling/verification.md) | Parallel agents across districts; bots that play the story, the activities and a meshed session |
| Build and ops | [Build system](../../modules/build-ops/build-system.md), [packaging and deployment](../../modules/build-ops/packaging-deployment.md), [telemetry and live ops](../../modules/build-ops/telemetry-liveops.md) | Certification on every platform; live patches; telemetry that files regressions with a replay |

### 3.1 New capabilities first proven in P7

- **Server meshing**: one persistent session spans many servers; a vehicle with a passenger crosses the boundary without a lost or duplicated entity ([replication](../../modules/networking/replication.md) `ShardHandoff`, [world partition](../../modules/world/world-partition.md)).
- **Aircraft**, with streaming look-ahead along flight routes ([vehicles](../../modules/simulation/vehicles.md), [IO and streaming](../../modules/assets/io-streaming.md)).
- **Persistence**: properties, owned items, vehicle damage, activity records ([online services](../../modules/networking/online-services.md)).
- **Private-server mods**: WASM, sandboxed, unable to disable the game's protected rules ([scripting](../../modules/gameplay/scripting.md)).

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 Mesh | The P5 city on a 4-server shard; handoff for a vehicle and for a mount | Cross the frame with no hitch above 2× budget; 200 bot crossings lose zero entities |
| M2 Slice | One district online with a race and a co-op activity; the single-player story still launches from the same build | §6 met on the console baseline; story and session feel ≥ 4/5 |
| M3 The world | Every district in the persistent session; story missions still runnable; heat and the civilian rule held with other players nearby | Nightly bots finish the main missions and a scripted co-op activity |
| M4 Persistence | Properties, items, vehicle damage, activity records, anti-cheat at v3 | A public beta where a player returns to the same property |
| M5 Certification | Final art, voice, accessibility, every platform | Certification passed |
| M6 Launch | The single-player game and the persistent world, together | Exit criteria met |

## 5. How developers and AI agents build it

**Humans**: the same creative ownership as P5, plus online and live-ops leads. Humans own the voice,
the feel, the civilian rule, and every live change.

**Agents**, coordinated by [agent orchestration](../../modules/ai-tooling/agent-orchestration.md)

- *District agents* keep the P5 city consistent under mesh. A person approves any generated change to a finished district.
- *Online agents* build handoff and persistence. The network lead reviews protocol changes.
- *QA* runs the story bots, a two-player race, a co-op activity, and an exploit pass.

**Key practices**

1. Every district keeps the P5 budget sheet, now also under a full session.
2. Earlier phase games stay in CI, with the 150-participant soak.
3. A live regression is filed with a replay.

**Example agent-sized tasks**

- "Implement `ShardHandoff` for a vehicle with a passenger and for a ridden mount; 500 crossings in 2 hours, zero lost or duplicated entities."
- "Persist vehicle damage so a second session shows the same dents."
- "A co-op activity on a meshed shard: items, events and a civilian-hit fail stay in step when its two ends are on different servers."

## 6. Performance targets

These are the main doc's §2 targets, measured on the shipped world. Key lines:

| Metric | Target |
|---|---|
| Frame rate | 60 fps single-player at 4K output on the console baseline; 120 fps in a competitive session |
| Input-to-photon latency | ≤ 50 ms single-player, ≤ 25 ms in a competitive session |
| World | The frame, streamed at the main doc's high-speed gates, with no pop-in on the scripted highway run and the flight route |
| Living city | The v3 budgets: 2,000 active pedestrians, 800 active vehicles, 100k+ virtual agents |
| Memory | ≤ 24 GB on console with ≥ 2 GB headroom |
| Server meshing | Entity handoff ≤ 1 tick of added latency; zero lost entities in the soak |
| Competitive | 150 participants, 60 Hz, and 128 Hz in the densest pockets at ≤ 6 ms server CPU, ≤ 64 KB/s average downstream |
| Hit registration | ≥ 99% agreement at ≤ 150 ms RTT |
| Production | The main doc's cook and incremental-build targets, on this world |

## 7. Exit criteria

- [ ] Launch on all target platforms with the single-player story and a persistent session.
- [ ] Every module at v3 per its Definition of done; the flagship soak is green on this world.
- [ ] All §6 targets met in live telemetry for 4 consecutive weeks.
- [ ] Certification passed on every platform.
- [ ] Crash-free sessions ≥ 99.7%; backend availability ≥ 99.95%.
- [ ] A returning player finds the same property, items and records.
- [ ] Civilian safety and the game's protected rules hold in a full session.
- [ ] P1–P7 suites run in CI.

## 8. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Server meshing slips | The persistent world slips | Prototype in M1; if handoff fails, one server per session, with the world instanced, until handoff is green |
| Online rules drift from the single-player game | Activities and heat mean different things in each mode | Shared rules, one test suite, the civilian-hit fail on the mesh |
| The v3 budgets are larger than the shipped world | Time spent proving empty kilometres | Prove the budgets with engine soaks; dress and ship the world the game needs; do not invent districts to fill 200 km² |
| Persistence exploits | Items duplicated | Server-authoritative records, exploit bots, staged rollouts |
| Protected rules regressed by a mod or a live patch | The game stops matching its design | Protected rules cannot be disabled by mods; live changes stay human-approved |
