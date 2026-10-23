# Phase 7: *Aus Vegas Online* (the same game, persistent)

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
| Game | *Aus Vegas Online*: Aus Vegas as a persistent shared city. The single-player chapters remain. The map does not change |
| Players | 1 for the story; persistent sessions of the same Zone; competitive sessions up to the 150-player budgets from P6, with 128 Hz in the densest pockets at v3 |
| Platforms | All README §2.1 tiers: consoles, PC, cloud streaming; a dedicated server fleet |
| Engine goal | Every module at v3, on this city: server meshing, persistence, the flagship budgets |
| Previous phase | [P6 *Open City Sessions*](phase-6-open-sessions.md) |
| Next phase | Ongoing live operation |
| Overview | [Roadmap](README.md) |

## 1. Why this slice

This is the same game, still there tomorrow. P5 is Aus Vegas alone. P6 is one race or one Count Night with a friend. P7 is coming back to the same donga, with the scars still on the ute and other people still on the Drag. A session here does not end when the heist ends.

**Picture**: P5's cameras, on a city that does not unload when you log off. Crossing from one server to the next does not cut the camera or drop the passenger.

## 2. Game design and scope

**Look and feel**: Unchanged from P5. Unfinished towers, neon at knee height, red dirt past the gate, the PA, the radio. Other players are in that picture. They do not get a different city, a different Troy, or a rule that lets a punter be the objective.

**The session**: You log in at the bed you saved. The single-player chapters are still in the same build if you want them. Otherwise you take a race or a Count Night the way P6 does, then stay: the board records, the ute's dents and the donga are there next time. You leave, and the city keeps the toys. That is the reason to come back.

**Story**

- The eight chapters and every Main stay playable single-player, from the same build.
- Second Swing (fly back in on the charter and play from *Arrival*, keeping your toys) stays the wiki's new-game-plus. It is tier B. It ships here if it did not ship in P5, because this is the phase that keeps a long-lived profile.

**The city**

- The Zone frame from the GeoJSON: 11 km east–west, 11 km north–south. Districts, region locks and the chapter build-out are the P5 city. Online does not add a map.
- The engine's v3 world budgets (200+ km² capability, 500 km/h streaming, the pedestrian and vehicle counts in the main doc) are what the modules must reach. The dressed, shipped ground is the Zone. A scripted flight in the Flying Doc plane and a scripted run on the scrub highway are the proofs on the real map.
- Drink stage 1 is already in P5. Stages 2 and 3 (the Tinnie Ticket, the wet regatta, the houseboat, Opportunity Beach) are tier B. They are the same lake, built here only if launch did not include them. They are not a new region.
- Build the City Back, if it was not in P5, stays the wiki's rule: slabs, rails and work lights, never glass, and Glasshouse plus the two Redline Drag towers stay the only fully glazed towers.

**Online**

- A persistent session is a meshed group of servers covering the Zone. Crossing a server boundary does not hitch and does not drop the ute, the bird or the passenger.
- Properties the wiki already has (the donga and the other beds) persist, with the toys, the ute's scars, and the board records.
- Races and Count Night from P6 stay. Co-op is still the wiki's drop-in for those two, on top of a city that is already shared.
- Competitive sessions keep P6's budgets: 150 participants at 60 Hz, and 128 Hz when the session is densest, at ≤ 6 ms server CPU with 150 connected. The activities inside them are races and Count Night, not a new mode list.
- The civilian rule, heat, and the voice travel with the city. A session that lets a punter be the objective has failed.

**Out of scope**: a new map, a second playable protagonist, a shrinking zone, and any activity the wiki does not describe. WASM mods are the scripting module's v3 capability for private servers; they are an engine feature, not a wiki mode, and they cannot turn off civilian safety or the glaze rule.

**Who makes it**: The city is the one P5 already approved. Agents generate only what a live week adds, and any tier B piece (Drink stages 2 and 3, Second Swing, Build the City Back) if it is still unbuilt. A person approves that the addition is still this city: no new district, no glass on a funded deck, no unsigned PA line. The [asset database](../../modules/assets/asset-database.md) holds provenance for that variation. The [asset pipeline](../../modules/assets/asset-pipeline.md) cooks it into the same world. [Online services](../../modules/networking/online-services.md) stores the donga, the scars and the board records. Replication's `ShardHandoff` moves you. A person still signs voice and the civilian rule.

## 3. Engine modules and maturity

Every module reaches **v3** in P7 per its doc's evolution path. Highlights:

| Area | Modules | P7 requirement |
|---|---|---|
| Foundation | [Runtime kernel](../../modules/core/runtime-kernel.md), [memory](../../modules/core/memory.md), [math](../../modules/core/math.md), [ECS](../../modules/core/ecs.md), [platform](../../modules/core/platform.md), [reflection](../../modules/core/reflection.md), [diagnostics](../../modules/core/diagnostics.md) | The flagship entity and memory budgets; all platforms; flagship soak green |
| Content and streaming | [Asset pipeline](../../modules/assets/asset-pipeline.md), [IO and streaming](../../modules/assets/io-streaming.md), [asset database](../../modules/assets/asset-database.md) | Full-city cook under the main doc's warm-cache budget; streaming across the Zone at the high-speed gate and in the plane; provenance on every asset |
| World | [World partition](../../modules/world/world-partition.md), [terrain and foliage](../../modules/world/terrain-foliage.md), [procedural generation](../../modules/world/procedural-generation.md), [time and weather](../../modules/world/time-weather.md) | The Zone, chapter build-out as data, Drink stages the release includes, server-side partition for meshing |
| Rendering | [RHI](../../modules/rendering/rhi.md), [renderer](../../modules/rendering/renderer.md), [geometry](../../modules/rendering/geometry.md), [materials and shaders](../../modules/rendering/materials-shaders.md), [character rendering](../../modules/rendering/character-rendering.md), [lighting and GI](../../modules/rendering/lighting-gi.md), [environment rendering](../../modules/rendering/environment.md), [post and upscaling](../../modules/rendering/post-upscaling.md), [VFX](../../modules/rendering/vfx.md) | The main doc's rendering targets, on this city: the Drag at night, the bare Teeth, Drink stage 1, crowd budgets at v3 (2,000 / 800) |
| Simulation | [Physics](../../modules/simulation/physics.md), [vehicles](../../modules/simulation/vehicles.md), [destruction](../../modules/simulation/destruction.md), [animation](../../modules/simulation/animation.md) | The Flying Doc plane; persistent destruction inside a session; the emu mount and the tier A vehicles at v3 |
| Audio | [Audio engine](../../modules/audio/audio-engine.md) | The PA, Red Dirt FM, the city's emitters, spatial voice |
| Game AI | [Navigation](../../modules/game-ai/navigation.md), [behaviour](../../modules/game-ai/behavior.md), [population](../../modules/game-ai/population.md) | The v3 population budgets; Redline heat; civilian safety held with other players present |
| Gameplay | [Input](../../modules/gameplay/input.md), [gameplay framework](../../modules/gameplay/gameplay-framework.md), [scripting](../../modules/gameplay/scripting.md), [UI runtime](../../modules/gameplay/ui-runtime.md), [player settings](../../modules/gameplay/player-settings.md), [narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | The single-player chapters and the persistent profile; pager, phone, Count Night; machine settings stay on the device when the profile roams; WASM mods sandboxed on private servers |
| Networking | [Transport](../../modules/networking/transport.md), [replication](../../modules/networking/replication.md), [prediction and lag compensation](../../modules/networking/prediction-lag-compensation.md), [anti-cheat](../../modules/networking/anti-cheat.md), [online services](../../modules/networking/online-services.md) | Server meshing with a seamless handoff across the Zone; persistent toys, scars and properties; 150 participants at 128 Hz in the densest pockets |
| Editor | Editor shell, world editor, graph tools, collaboration (studio) | The city team and their agents on one world |
| AI tooling | [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md), [engine MCP](../../modules/ai-tooling/engine-mcp.md), [verification](../../modules/ai-tooling/verification.md) | Parallel agents across districts; bots that play the chapters, the races and a meshed session |
| Build and ops | [Build system](../../modules/build-ops/build-system.md), [packaging and deployment](../../modules/build-ops/packaging-deployment.md), [telemetry and live ops](../../modules/build-ops/telemetry-liveops.md) | Certification on every platform; live patches; telemetry that files regressions with a replay |

### 3.1 New capabilities first proven in P7

- **Server meshing**: one persistent session spans many servers; a ute with a passenger crosses the boundary without a lost or duplicated entity ([replication](../../modules/networking/replication.md) `ShardHandoff`, [world partition](../../modules/world/world-partition.md)).
- **The plane**, with streaming look-ahead along the Swing Field routes ([vehicles](../../modules/simulation/vehicles.md), [IO and streaming](../../modules/assets/io-streaming.md)). Glasshouse airspace is a no-fly zone in *Open City*, as the wiki locks it.
- **Persistence**: the donga and the other beds, the ute's scar ladder, board records ([online services](../../modules/networking/online-services.md)).
- **Private-server mods**: WASM, sandboxed, unable to disable civilian safety or the glaze rule ([scripting](../../modules/gameplay/scripting.md)).

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 Mesh | The P5 city on a 4-server shard; handoff for a ute and for an emu | Cross the Zone with no hitch above 2× budget; 200 bot crossings lose zero entities |
| M2 Slice | Neon Dirt plus the fringe, online, with a race and a Count Night; the single-player *Spanner* still launches from the same build | §6 met on the console baseline; story and session feel ≥ 4/5 |
| M3 The Zone | Every district in the persistent session; chapter missions still runnable; heat and the civilian rule held with other players nearby | Nightly bots finish the Mains and a scripted Count Night |
| M4 Persistence | Properties, toys, the scar ladder, the race boards, anti-cheat at v3 | A public beta where a player returns to the same donga |
| M5 Certification | Final art, voice, accessibility, every platform | Certification passed |
| M6 Launch | The single-player game and the persistent city, together | Exit criteria met |

## 5. How developers and AI agents build it

**Humans**: the same creative ownership as P5, plus online and live-ops leads. Humans own the voice, the feel, the civilian rule, and every live change.

**Agents**, coordinated by [agent orchestration](../../modules/ai-tooling/agent-orchestration.md)

- *District agents* keep the P5 city consistent under mesh. A person approves any generated change to a finished district. There is no art director's department. Agents propose the change; one person accepts it.
- *Online agents* build handoff and persistence. The network lead reviews protocol changes.
- *QA* runs the chapter bots, a two-player Derby, a Count Night, and an exploit pass on the boom and the count room.

**Key practices**

1. Every district keeps the P5 budget sheet, now also under a full session.
2. Earlier slices stay in CI: the ring, the crane, *Spanner*, the Derby, the Mains, the 150-participant soak.
3. A live regression is filed with a replay.

**Example agent-sized tasks**

- "Implement `ShardHandoff` for a ute with a passenger and for a ridden emu; 500 crossings in 2 hours, zero lost or duplicated entities."
- "Persist the ute's scar ladder from UTE ENDLESS so a second session shows the same dents."
- "A Count Night on a meshed shard: the bags, the boom and a punter-hit fail all stay in step when the count room and the fringe yard are on different servers."

## 6. Performance targets

These are the main doc's §2 targets, measured on Aus Vegas. Key lines:

| Metric | Target |
|---|---|
| Frame rate | 60 fps single-player at 4K output on the console baseline; 120 fps in a competitive session |
| Input-to-photon latency | ≤ 50 ms single-player, ≤ 25 ms in a competitive session |
| World | The Zone, streamed at the main doc's high-speed gates, with no pop-in on the scripted highway run and the plane route |
| Living city | The v3 budgets: 2,000 active pedestrians, 800 active vehicles, 100k+ virtual agents |
| Memory | ≤ 24 GB on console with ≥ 2 GB headroom |
| Server meshing | Entity handoff ≤ 1 tick of added latency; zero lost entities in the soak |
| Competitive | 150 participants, 60 Hz, and 128 Hz in the densest pockets at ≤ 6 ms server CPU, ≤ 64 KB/s average downstream |
| Hit registration | ≥ 99% agreement at ≤ 150 ms RTT |
| Production | The main doc's cook and incremental-build targets, on this city |

## 7. Exit criteria

- [ ] Launch on all target platforms with the single-player chapters and a persistent Aus Vegas session.
- [ ] Every module at v3 per its Definition of done; the flagship soak is green on this city.
- [ ] All §6 targets met in live telemetry for 4 consecutive weeks.
- [ ] Certification passed on every platform.
- [ ] Crash-free sessions ≥ 99.7%; backend availability ≥ 99.95%.
- [ ] A returning player finds the same donga, the same scars and the same board records.
- [ ] Civilian safety, the glaze rule and the voice hold in a full session.
- [ ] P1–P7 suites run in CI.

## 8. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Server meshing slips | The persistent city slips | Prototype in M1; if handoff fails, one server per session, with the Zone instanced, until handoff is green |
| Online rules drift from the single-player game | Count Night and heat mean different things in each mode | Shared rules, one test suite, the punter-hit fail on the mesh |
| The v3 budgets are larger than the Zone | Time spent proving empty kilometres | Prove the budgets with the engine soaks; dress and ship the Zone; do not invent districts to fill 200 km² |
| Persistence exploits | Toys and scars duplicated | Server-authoritative records, exploit bots, staged rollouts |
| Voice and civilian safety regressed by a mod or a live patch | The game stops being Aus Vegas | Both are protected; mods cannot disable them; live changes stay human-approved |
