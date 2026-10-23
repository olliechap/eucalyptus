# Eucalyptus roadmap: seven slices of Aus Vegas, one engine

> **Archived.** This roadmap is superseded by the build plan, [`docs/game-engine/build/`](../../build/README.md),
> which sets the order of work. It is kept because module specs and the build plan cite its phase
> levels, budgets and gates (P1 to P7).

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

Eucalyptus is built by shipping Aus Vegas in slices. Each phase is a game you can finish and enjoy
without the later ones: a night at the ring, a climb, one shift, a race night, then the city,
then that city with other people. Each slice also forces a defined set of engine modules to a
defined maturity. The module levels do not move. The engine is never finished first and used later.

This doc is the overview. Each phase has its own plan:

| Phase | Slice of Aus Vegas | Plan |
|---|---|---|
| P1 | *Two-Up*: Ange Kovac's ring, in 2D | [phase-1-two-up.md](phase-1-two-up.md) |
| P2 | *Sky Pool Drop*: climb the Skeleton Row crane and jump | [phase-2-sky-pool.md](phase-2-sky-pool.md) |
| P3 | *Night Shift*: the Main *Spanner*, one deck | [phase-3-night-shift.md](phase-3-night-shift.md) |
| P4 | *Scrub Derby*: emu racing on the fringe, and the roads it needs | [phase-4-scrub-derby.md](phase-4-scrub-derby.md) |
| P5 | *Aus Vegas*: the single-player open city | [phase-5-aus-vegas.md](phase-5-aus-vegas.md) |
| P6 | *Open City Sessions*: the same city, shared, for races and Count Night | [phase-6-open-sessions.md](phase-6-open-sessions.md) |
| P7 | *Aus Vegas Online*: that city, persistent | [phase-7-aus-vegas-online.md](phase-7-aus-vegas-online.md) |

Where they stand: *Two-Up*, the P1 game, was never written, and *Sky Pool Drop*, the P2 game, was playable but never shipped. Both were removed from the repository in October 2026; their plans stay as the record of what each phase brings, and [the P2 plan](phase-2-sky-pool.md#engine-call-surface) says which of its module rows the engine met. No game lives in the engine repository now: *Pokered*, a reimplementation of the pret/pokered disassembly that plays from each player's own data pack, has its own repository. P3 to P7 have no game yet.

**The order of work is the build plan,** [`../build/README.md`](../../build/README.md): milestones M0 (guardrails) and M1 (finish v1), then P3a, P3b and P4 to P7, each broken into work packages. This roadmap stays the definition of what each phase brings; the build plan says what to build next.

Names of slices are the wiki's names. The engine architecture, module list and budgets are in the
[main project doc](../../README.md). Aus Vegas itself is described in a wiki kept outside this repository.

## 1. Phase map

```mermaid
flowchart LR
    P1["P1 Two-Up<br/>the ring<br/>engine skeleton + agent loop"]
    P2["P2 Sky Pool Drop<br/>the crane<br/>content pipeline + editor v1"]
    P3["P3 Night Shift<br/>the Spanner deck<br/>netcode + gates"]
    P4["P4 Scrub Derby<br/>emu racing<br/>streaming world"]
    P5["P5 Aus Vegas<br/>single-player city<br/>living world + story"]
    P6["P6 Open City Sessions<br/>races and Count Night<br/>scale + live ops"]
    P7["P7 Aus Vegas Online<br/>the same city, persistent<br/>everything at v3"]
    P1 --> P2 --> P3 --> P4 --> P5 --> P6 --> P7
    P3 -. netcode .-> P6
    P4 -. streaming world .-> P6
    P5 -. city + story .-> P7
    P6 -. sessions at scale .-> P7
```

The chain alternates between two tracks that meet in the persistent city:

- **Responsiveness track** (P1 → P3 → P6): input latency, fixed-tick simulation, prediction,
  lag compensation, 150-participant replication, anti-cheat, live ops.
- **Scale track** (P2 → P4 → P5): content pipeline, streaming, the Zone, the living city,
  cinematic fidelity, the chapters.

P5 is Aus Vegas played alone. P7 is that same city kept online, at the main doc's v3 budgets,
with the session scale P6 already proved.

## 2. How each phase builds on the last

| Phase | Inherits | Adds | Proves |
|---|---|---|---|
| P1 | Nothing | Kernel, ECS, platform, basic 2D-capable RHI and renderer path, input, audio, editor-shell skeleton, the full agent loop (task board, MCP, verification, build) | Agents can build, test and ship *Two-Up* end to end on Eucalyptus |
| P2 | P1 engine and agent loop | Asset pipeline and database, 3D renderer, materials, physics, animation, UI runtime, gameplay framework v1, editor shell v1 and world editor v1, graph tools v1 | Designers can build the Skeleton Row crane in the editor; content flows source → cooked → hot reload |
| P3 | P2 3D stack | Transport, replication, prediction and lag compensation, weapons in the gameplay framework, basic anti-cheat, online services v1, navigation v1 and playtest bots, telemetry v1 | *Spanner* on the Night Shift deck, with 16 clients at 60 Hz under realistic latency and loss |
| P4 | P3 net stack (two-player race sessions) | World partition, IO streaming at speed, terrain and foliage, procedural generation v1, time and weather, vehicles, the emu mount, environment rendering, lighting GI v1, the navigation lane graph, light haul-road traffic | The Zone frame streamed at the 300 km/h gate without hitches, with the Derby course dressed |
| P5 | P4 open world | City build-out, population (pedestrians, traffic, Redline), behaviour v2, narrative and cinematics, character rendering, destruction, GI v2, agent-made content in production, collaboration at team scale | Single-player Aus Vegas, tier A, at the living-city budgets |
| P6 | P3 netcode, P4 world, P5 city | 150-participant replication with interest management, 128 Hz for sessions of 48 or fewer, full anti-cheat, online services at fleet scale, live ops, packaging and patching, telemetry-driven tuning | Races and Count Night with a second player, and a 150-participant soak of the same city, operated live |
| P7 | Everything | Everything at v3: server meshing and persistence for this city, full AI-native production pipeline, platform certification | Aus Vegas Online, the same city, at the main doc's v3 budgets |

## 3. Module maturity levels

Each module doc defines its own v1/v2/v3 in its "Evolution path". The roadmap uses these levels:

| Level | Meaning |
|---|---|
| — | Not needed yet |
| S | Stub: minimal implementation behind the final public API, enough for the phase's game |
| v1 | Bootstrap: built on open-source crates (Tier 0/1), meets the phase's budgets, full test suite |
| v2 | In-house or heavily improved where scale demands; meets flagship "hard limit" budgets |
| v3 | 10-year target: flagship "target" budgets, flagship-scale soak tests |
| ↑ | Hardened in this phase (same level, new features or tighter budgets) |

A module may enter at S in an early phase so later code compiles against the real API, but it
must reach v1 in the phase whose game first depends on it for real.

A module may jump more than one level in a phase when that phase's game is the first to stress it
(for example, destruction enters at v1 in P5 and reaches v2 in P6).

## 4. Module maturity by phase

Bold marks the phase in which a module is **introduced** (first real use). Each phase plan lists
the concrete features behind every cell.

### Core and assets

| Module | P1 | P2 | P3 | P4 | P5 | P6 | P7 |
|---|---|---|---|---|---|---|---|
| [Runtime kernel](../../modules/core/runtime-kernel.md) | **v1** | ↑ | ↑ latency priorities | v2 | ↑ | ↑ | v3 |
| [Memory](../../modules/core/memory.md) | **v1** | ↑ | ↑ | v2 budgets per subsystem | ↑ | ↑ | v3 |
| [Math](../../modules/core/math.md) | **v1** | ↑ 3D | ↑ determinism, quantisation | v2 `f64` world | ↑ | ↑ | v3 |
| [ECS](../../modules/core/ecs.md) | **v1** | ↑ | ↑ rollback snapshots | v2 | ↑ | ↑ | v3 |
| [Platform](../../modules/core/platform.md) | **v1** desktop | ↑ gamepads | ↑ raw high-poll input | ↑ | ↑ first console | ↑ | v3 all platforms |
| [Reflection](../../modules/core/reflection.md) | **v1** | ↑ editor hints | ↑ replication attributes | v2 | ↑ | ↑ | v3 |
| [Diagnostics](../../modules/core/diagnostics.md) | **v1** | ↑ GPU profiling | ↑ net metrics | v2 | ↑ | ↑ | v3 |
| [Asset pipeline](../../modules/assets/asset-pipeline.md) | S loose files | **v1** | ↑ | v2 cook farm, DDC | ↑ | ↑ | v3 |
| [IO and streaming](../../modules/assets/io-streaming.md) | S sync loads | **v1** async | ↑ packages | v2 deadline streaming | ↑ | ↑ | v3 |
| [Asset database](../../modules/assets/asset-database.md) | S | **v1** generated-asset provenance | ↑ | ↑ generated props, foliage | v2 provenance at scale | ↑ | v3 |

### World and rendering

| Module | P1 | P2 | P3 | P4 | P5 | P6 | P7 |
|---|---|---|---|---|---|---|---|
| [World partition](../../modules/world/world-partition.md) | — | — | — | **v1** | v2 interiors, data layers | ↑ server interest grid | v3 |
| [Terrain and foliage](../../modules/world/terrain-foliage.md) | — | — | — | **v1** | ↑ | v2 Zone frame | v3 |
| [Procedural generation](../../modules/world/procedural-generation.md) | — | — | — | **v1** terrain, roads | v2 city, buildings | ↑ | v3 |
| [Time and weather](../../modules/world/time-weather.md) | — | S wind field | (unchanged) | **v1** | ↑ | ↑ networked | v3 |
| [RHI](../../modules/rendering/rhi.md) | **v1** `wgpu` | ↑ | ↑ low-latency present | v2 native backends, bindless | ↑ ray tracing | ↑ | v3 consoles |
| [Renderer](../../modules/rendering/renderer.md) | S 2D passes | **v1** render graph | ↑ | v2 GPU scene, virtual texturing | ↑ | ↑ | v3 |
| [Geometry](../../modules/rendering/geometry.md) | — | **v1** instancing, culling | ↑ | v2 virtualised geometry | ↑ | ↑ | v3 |
| [Materials and shaders](../../modules/rendering/materials-shaders.md) | S sprite shaders | **v1** material graph | ↑ PSO precompile | ↑ terrain domain | v2 layered BSDF | ↑ | v3 |
| [Character rendering](../../modules/rendering/character-rendering.md) | — | S Troy | **v1** the deck's cast | ↑ | v2 skin, hair, crowds | ↑ 150-participant LOD | v3 |
| [Lighting and GI](../../modules/rendering/lighting-gi.md) | — | **v1** direct + shadows + screen-space GI | ↑ | ↑ real-time GI, virtual shadow maps | v2 RT GI, night city | ↑ | v3 |
| [Environment rendering](../../modules/rendering/environment.md) | — | S sky | ↑ | **v1** atmosphere, clouds, dust | v2 the Drink, rain | ↑ | v3 |
| [Post and upscaling](../../modules/rendering/post-upscaling.md) | S simple glow | **v1** TAA, tonemap | ↑ competitive mode | v2 upscalers, dynamic resolution | ↑ | ↑ | v3 |
| [VFX](../../modules/rendering/vfx.md) | S 2D particles | **v1** | ↑ impacts, tracers | ↑ dust, spray | v2 explosions, fire | ↑ | v3 |

### Simulation, audio and game AI

| Module | P1 | P2 | P3 | P4 | P5 | P6 | P7 |
|---|---|---|---|---|---|---|---|
| [Physics](../../modules/simulation/physics.md) | S planar collisions | **v1** | ↑ rewind, batched queries, determinism | v2 large world, CCD | ↑ cloth, ragdolls | ↑ | v3 |
| [Vehicles](../../modules/simulation/vehicles.md) | — | — | — | **v1** ute, bike, emu mount | ↑ tier A list, tinnies | v2 networked in a session | v3 the plane |
| [Destruction](../../modules/simulation/destruction.md) | — | — | — | — | **v1** | v2 networked | v3 |
| [Animation](../../modules/simulation/animation.md) | — | **v1** | ↑ net sync, aim offsets | ↑ driving | v2 motion matching, crowd LOD | ↑ | v3 |
| [Audio engine](../../modules/audio/audio-engine.md) | **v1** | ↑ 3D | ↑ gunshot readability | ↑ vehicles, propagation | v2 acoustics, adaptive music | ↑ voice playback | v3 |
| [Navigation](../../modules/game-ai/navigation.md) | — | S | **v1** bots | ↑ lane graph | v2 crowds, dynamic tiles | ↑ | v3 |
| [Behaviour](../../modules/game-ai/behavior.md) | — | S | **v1** combat bots | ↑ | v2 perception, squads, LLM intent | ↑ | v3 |
| [Population](../../modules/game-ai/population.md) | — | — | — | **v1** haul-road traffic | v2 pedestrians, Redline, schedules | (unchanged) | v3 |

### Gameplay and networking

| Module | P1 | P2 | P3 | P4 | P5 | P6 | P7 |
|---|---|---|---|---|---|---|---|
| [Input](../../modules/gameplay/input.md) | **v1** | ↑ contexts, gamepad | ↑ timestamped `InputFrame`, aim assist | ↑ vehicle controls | ↑ | v2 competitive tuning | v3 |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | S the pot | **v1** climb and jump | ↑ the spanner, predicted hits | ↑ mount, race rules, replays, photo mode | v2 inventory, saves, interaction | ↑ race sessions, Count Night | v3 |
| [Scripting](../../modules/gameplay/scripting.md) | S Rust hot reload | **v1** visual scripting | ↑ | ↑ | v2 WASM sandbox | ↑ | v3 mods |
| [UI runtime](../../modules/gameplay/ui-runtime.md) | S text, the pot | **v1** menus, HUD | ↑ mission HUD | ↑ the fringe map | v2 localisation, accessibility | ↑ | v3 |
| [Player settings](../../modules/gameplay/player-settings.md) | — | **v1** display, presets, controls | ↑ locks, look units, roam | ↑ distance, foliage | ↑ accessibility, HDR, console | ↑ voice, telemetry | v3 |
| [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | — | S the jump beat | ↑ the apron beat | ↑ race definitions | **v2** missions, dialogue, sequencer | ↑ weekly Swing Sheet, Count Night | v3 |
| [Transport](../../modules/networking/transport.md) | — | — | **v1** | ↑ | ↑ | v2 | v3 |
| [Replication](../../modules/networking/replication.md) | — | — | **v1** | ↑ cells | ↑ | v2 interest management at 150p | v3 server meshing |
| [Prediction and lag compensation](../../modules/networking/prediction-lag-compensation.md) | — | — | **v1** | ↑ vehicles | ↑ | v2 128 Hz | v3 |
| [Anti-cheat](../../modules/networking/anti-cheat.md) | — | — | **v1** server validation | ↑ | ↑ | v2 detection, integrity | v3 |
| [Online services](../../modules/networking/online-services.md) | — | — | **v1** servers, private sessions | ↑ race drop-in | ↑ | v2 fleet scale, voice, parties | v3 persistence |

### Editor, AI tooling and build-ops

| Module | P1 | P2 | P3 | P4 | P5 | P6 | P7 |
|---|---|---|---|---|---|---|---|
| Editor shell | S launcher, log, inspector, agent Run and Launch | **v1** | ↑ multi-client PIE | ↑ | v2 retained UI | ↑ | v3 |
| World editor | — | **v1** | ↑ | v2 partition-aware, terrain tools | ↑ city tools | ↑ | v3 |
| Graph tools | — | **v1** | ↑ | ↑ procgen graphs | v2 | ↑ | v3 |
| Collaboration | S Git | **v1** VCS, locks | ↑ | ↑ one file per actor | v2 real-time multi-user | ↑ | v3 |
| [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md) | **v1** task board | ↑ content tasks | ↑ | v2 | ↑ | ↑ live-ops tasks | v3 |
| [Engine MCP](../../modules/ai-tooling/engine-mcp.md) | **v1** module catalogue, spec search | ↑ editor automation | ↑ multi-world | v2 | ↑ | ↑ | v3 |
| [Verification](../../modules/ai-tooling/verification.md) | **v1** | ↑ golden images | ↑ bots, net soak | v2 streaming gates | ↑ | ↑ 150-player soak | v3 |
| [Build system](../../modules/build-ops/build-system.md) | **v1** | ↑ | ↑ | v2 distributed builds | ↑ | ↑ | v3 |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | S desktop zip | **v1** PC store | ↑ server images | ↑ patching | ↑ consoles | v2 live patches, DLC | v3 |
| [Telemetry and live ops](../../modules/build-ops/telemetry-liveops.md) | S reads local crash reports | ↑ | **v1** uploads | ↑ | ↑ | v2 live ops | v3 |

## 5. Gates between phases

A phase ends only when its game ships (to players or a closed audience, as the phase defines) and
every gate below passes. Gates are automated in [verification](../../modules/ai-tooling/verification.md)
wherever possible; the rest are human sign-offs.

### 5.1 Gates every phase must pass

1. **Game gate**: the phase's game meets its exit criteria (each phase doc, "Exit criteria").
2. **Budget gate**: every module at v1+ meets its doc's hard-limit budgets on the phase's
   reference hardware; perf gates are green for 10 consecutive nightly runs.
3. **Quality gate**: zero open crash bugs; crash-free session rate at or above the phase target;
   all module test suites green; fuzzers clean for the phase's last 7 nights.
4. **API gate**: public APIs of modules touched in the phase match their specs; spec freshness
   check (verification's `DocFreshness` gate) reports no stale sections; deprecated APIs have migration notes.
5. **Agent-loop gate**: the share of merged changes produced end to end by agents, and the
   human-review rate, are measured and reported; every gate failure in the phase has a
   regression test.
6. **Retrospective gate**: the phase doc's "Risks" section is updated with what happened, and
   budgets or plans for the next phase are adjusted (budget relaxations need human approval,
   README §4.3).

### 5.2 Phase-specific gate highlights

| Transition | Must be true before starting the next phase |
|---|---|
| P1 → P2 | Agent loop proven: a scoped feature request goes from issue to merged, gated change with no human code edits. ECS, kernel and RHI APIs frozen at v1. |
| P2 → P3 | Content round-trip in the editor: an artist imports, edits and hot-reloads assets without a programmer. Physics and animation deterministic in fixed tick. |
| P3 → P4 | 16 clients on the Night Shift deck under 100 ms RTT, 1% loss feel responsive (blind playtest rating ≥ 4/5); hit registration agrees with the client claim ≥ 99% at ≤ 150 ms RTT; bots run nightly net soaks. |
| P4 → P5 | A scripted run at the 300 km/h gate across the Zone frame with zero frames over 2× budget; streaming and memory budgets green. |
| P5 → P6 | The Teeth and the Drag at the P5 population budgets; every Main playable start to finish; destruction and GI at v1+ budgets; Drink stage 1 fills. |
| P6 → P7 | 150-participant sessions at 60 Hz (and 128 Hz sessions of 48 or fewer) in public tests, server CPU ≤ 12 ms/tick at 60 Hz and ≤ 6 ms/tick at 128 Hz; a weekly Swing Sheet turnover shipped with no downtime; anti-cheat v2 in production. |
| P7 → ship | Every module at v3; flagship soak (README §2) green; platform certification passed. |

## 6. How every phase is built

The same working model applies to all phases; each phase doc adds specifics.

1. **Spec first.** Before a phase starts, update the relevant module docs' "What to build" for the
   features the phase needs, and write the slice notes in `games/<phase-slug>/DESIGN.md`. The
   wiki wins where this roadmap and the wiki disagree about Aus Vegas.
2. **Plan.** An agent in a developer's harness splits the phase into milestones and agent-sized
   tasks on the [agent orchestration](../../modules/ai-tooling/agent-orchestration.md) task board,
   each linked to spec sections and acceptance tests. Humans approve the plan.
3. **Build engine and game together.** Engine tasks and slice tasks run in parallel; game code
   lives in `games/<phase-slug>/` as plugin crates and never forks engine crates. P5 and P7 share
   the Aus Vegas city data; P7 does not fork a second map.
4. **Vertical slice early.** Each phase hits a playable vertical slice in its second milestone,
   so budgets are measured on real content, not synthetic tests alone.
5. **Gates continuously.** Verification gates run on every change; nightly soaks and bot
   playtests run from the first playable build.
6. **Humans own taste and risk.** Humans own game design, art direction, feel, protected areas
   (README §4.3) and ship decisions. Agents own most code, tests, tooling and much of the content.
7. **Carry forward.** Each phase's slice remains a regression suite: the ring, the crane, *Spanner*,
   the Derby, the missions and the session soaks run in CI for every later phase.

## 7. Reference hardware per phase

| Phase | Client reference | Server reference |
|---|---|---|
| P1 | Integrated-GPU laptop, 60 fps | — |
| P2 | PC min tier (README §2.1), 60 fps | — |
| P3 | PC min tier, 120 fps competitive | 8 vCPU VM, 16 clients on the deck at 60 Hz |
| P4 | PC min tier at 60 fps; PC high at 120 fps | 8 vCPU VM, two-player race; 8-client soak |
| P5 | PC min tier and first console devkit, 60 fps | — (single player) |
| P6 | Console baseline 120 fps competitive; PC min 60 fps | 16–32 vCPU VM, 150 participants at 60 Hz; 128 Hz for sessions of 48 or fewer |
| P7 | All README §2.1 tiers at their targets | Meshed shard for the persistent city |

## 8. Risks across the roadmap

| Risk | Impact | Mitigation |
|---|---|---|
| Agent-written code quality plateaus at large scale | Slower phases, fragile engine | Strong gates, small crates, spec freshness checks, human review on protected areas; measure agent output quality per phase |
| Bootstrap crates block later scale | Rewrites mid-phase | Every crate wrapped behind Eucalyptus APIs; Tier-change triggers defined in module docs; v2 scheduled a phase before it is needed |
| Scope creep inside a slice | Phases slip, engine work starves | Each slice is scoped by the module features it must prove and by the wiki pages it cites; anything else waits |
| The open city is too much content for P5 | Launch slips | Tier A is the exit bar; tier B and C are listed in §9 and are not required to ship P5 |
| Content production cost at P5–P7 | Districts unaffordable to dress | Procedural build-out plus agent-made content from P4; P6 and P7 reuse the P5 city |
| Netcode surprises at 150 participants | P6 slip | P3 builds the netcode stack on the Night Shift deck; P4 keeps a two-player race alive; bot soaks with 150 clients from mid-P5 |
| Platform/console access | P5–P7 slip | Platform abstraction from P1; console backend work starts in P4 under NDA |

## 9. What the phases do not schedule

P5 ships the wiki's tier A. These are real wiki items with no phase of their own. P6 takes only the co-op line. P7 can pick up leftover tier B if it is still unbuilt, because it is the same game, not because a phase was written for it.

**Tier B (designed, not required at launch)**

- Drink stages 2 and 3, and what needs them: the Tinnie Ticket, the wet Drink Regatta, the houseboat, Opportunity Beach.
- Second Swing, Build the City Back, the weekly Swing Sheet bounty board (P6 uses the board as the live-ops turnover), clips.
- Tier B vehicles: water road trains, Lady Overburden's haul truck, the knuckle-boom crane truck, the arrow-board truck, Big Tailings, aircraft (the Flying Doc plane is the v3 aircraft in P7), cruisers and choppers, quads, water bikes, speedboats, the party pontoon and houseboat.
- Tier B weapons: cane knife, golf club, Quandong .44 Big Pokie, Gilgai M-Pack, Ironbark coach gun, Mullaway .30, Ironbark .243, jib rifle, flare pistol, Gilgai Dunny Can 40, spray can.

**Tier C (cut-safe)**

- Any Side whose reward is also reachable another way, the secret achievements, the founding commentary mode.
- Cordless drill, stub gun, Gilgai Knock-Knock 12.
- Bikes, buggies and oddballs; fishing boats; oddball watercraft.

**Also not given a slice**

- The full 100% list as its own phase. The 42 activities, 18 street events and the collectible sets land with the chapters that open them, inside P5, except the fringe races P4 already plays.
- Dating, barbers, tattoos, gyms and the wardrobe are player systems of the open city. They are part of P5's city, not phases.
- Factions beyond what a chapter's missions and heat need: Conti's crew, the collective, Redline, Shaw's column, the rebels and Knit Radio, the FIFOs, the Rebar Rats, Croft's mob, the Dunphys, casino security. Bobert is not a faction.
- Lore pages (the Sale, the Basin, FIFO life, the war, the short count, the calendar, Bobert's empty paddock) are background. They are not activities to ship.
