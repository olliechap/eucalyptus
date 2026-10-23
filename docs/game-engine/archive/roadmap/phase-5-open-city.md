# Phase 5: a single-player open city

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
| Game | A single-player open-city game with a story, chosen when the phase is built |
| Players | 1 |
| Platforms | Windows, Linux, first console platform |
| Engine goal | The living city and the story at the phase's budgets: population, behaviour, narrative, character rendering, destruction, GI v2 |
| Previous phase | [P4: a streamed open world with vehicles](phase-4-open-world.md) |
| Next phase | [P6: sessions at scale](phase-6-sessions.md) |
| Overview | [Roadmap](README.md) |

## 1. What the phase game must be

The P5 game is an open city a player stays in, with a story that has an end. Which game it is gets
decided when the phase is built. It has to exercise:

- **A dense city** on the P4 world frame: a core of a few kilometres with streets, interiors you
  enter without a load, towers, and a main strip several kilometres long. No hard wall at the edge.
- **A living population**: pedestrians, traffic with rules, a law or security response, schedules on
  the world clock, and virtual agents off-screen, at 1,000 active pedestrians and 400 active
  vehicles near the player.
- **A story**: missions with dialogue and cinematics, from the first mission to the last, with
  side activities the story opens. The city can change state per chapter (build-out as data on a
  building, not a copy of the map).
- **Destruction**: pre-fractured cover and props, scripted collapses, debris, nav invalidation.
- **Vehicles and weapons**: the P4 vehicles plus a launch list of cars, bikes and boats; a launch
  list of melee, ranged and thrown weapons.
- **Player systems**: inventory, interaction, cover, a wanted or heat system, economy, saves of
  world state, properties, the radio, a phone, photo mode.
- **Civilians are never the target**: harming one outside an authored fail state is a test failure.
- **The first shippable chunk is a vertical slice** of a few missions in one district, built before
  the rest of the city.

**Picture**: 3D, third person, the same cameras as P3 and P4. Photo mode is the free camera from
the feel spec, up to 15 m, and it cannot pass through walls.

## 2. Scope

**Out of scope for launch**: anything the game's own design marks as not required to ship.
Drop-in co-op is P6. A persistent online city is P7.

**Who makes it**: Agents generate districts, props, ambient people, vehicles, weapons, UI, music beds
and draft lines. One person approves a district before it ships, and a person signs every voice that
ships. Agents in their own harness are the production path for meshes, textures, clips and draft
dialogue, and the [asset database](../../modules/assets/asset-database.md) holds their provenance and
review state. [Procedural generation](../../modules/world/procedural-generation.md) builds blocks and
interiors from the chapter state. The [asset pipeline](../../modules/assets/asset-pipeline.md) cooks
the city. The world editor and graph tools (studio) are where approved missions and districts are
laid. [Character rendering](../../modules/rendering/character-rendering.md) and the
[audio engine](../../modules/audio/audio-engine.md) present them. Rules the game must never break
are validators, not taste passes.

## 3. Engine modules and maturity

Everything from P4 carries forward. New or hardened in P5:

| Module | Level | What P5 needs |
|---|---|---|
| [Platform](../../modules/core/platform.md) | ↑ | First console backend, suspend/resume, platform services |
| [Asset database](../../modules/assets/asset-database.md) | v2 | Provenance and review state at the city's asset count, including the agent-made props, ambient people, vehicles and draft lines; search for agents. A person approves the district and signs the voice |
| [World partition](../../modules/world/world-partition.md) | v2 | Interiors, data layers per chapter build-out, repeated building frames |
| [Procedural generation](../../modules/world/procedural-generation.md) | v2 | City blocks and towers, interior layouts, street dressing; the build-out state is data, not a second map |
| [Time and weather](../../modules/world/time-weather.md) | ↑ | Weather per chapter, a storm the story uses, schedules on the world clock |
| [RHI](../../modules/rendering/rhi.md) | ↑ | Hardware ray tracing, the console backend |
| [Materials and shaders](../../modules/rendering/materials-shaders.md) | v2 | Layered materials, dust and neon, decals |
| [Character rendering](../../modules/rendering/character-rendering.md) | v2 | Skin, eyes, hair LOD, facial performance for the named cast, crowd rendering at the phase budget (1,000 active pedestrians plus impostors) |
| [Lighting and GI](../../modules/rendering/lighting-gi.md) | v2 | RT GI and reflections, the city at night |
| [Environment rendering](../../modules/rendering/environment.md) | v2 | Water (a lake or sea, with `WaterQuery`), rain, dust |
| [VFX](../../modules/rendering/vfx.md) | v2 | Explosions, fire, smoke, set-piece overlays |
| [Physics](../../modules/simulation/physics.md) | ↑ | Cloth, ragdolls, props |
| [Vehicles](../../modules/simulation/vehicles.md) | ↑ | The launch vehicle list, boats on water, pursuit inputs for the law response |
| [Destruction](../../modules/simulation/destruction.md) | v1 | Pre-fractured cover and props, scripted collapses in set pieces, debris pooling, nav invalidation |
| [Animation](../../modules/simulation/animation.md) | v2 | Motion matching, full-body IK, physical animation, facial animation and lipsync, crowd LOD |
| [Audio engine](../../modules/audio/audio-engine.md) | v2 | Radio and PA voices, urban occlusion, adaptive music, dialogue |
| [Navigation](../../modules/game-ai/navigation.md) | v2 | Sidewalks, crowds, runtime tile rebuild after destruction |
| [Behaviour](../../modules/game-ai/behavior.md) | v2 | Perception, squads, law and security, ambient reactions. Aim assist never helps harm a civilian; trying is a fail state |
| [Population](../../modules/game-ai/population.md) | v2 | Pedestrians, traffic with rules, law response by chapter, the heat hooks, virtual agents off-screen. Engine budget: 1,000 active pedestrians and 400 active vehicles near the player |
| [Input](../../modules/gameplay/input.md) | ↑ | The feel spec, accessibility remapping, aim assist tiers |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | v2 | Inventory, interaction, cover, heat, the economy, saves of world state, properties |
| [Scripting](../../modules/gameplay/scripting.md) | v2 | WASM sandbox for trial gameplay code; visual scripting for missions |
| [UI runtime](../../modules/gameplay/ui-runtime.md) | v2 | Localisation budget (10 languages, including RTL, as the engine target), accessibility, the phone |
| [Player settings](../../modules/gameplay/player-settings.md) | ↑ | Accessibility page, text and speech language, HDR calibration, ray tracing toggle, console Performance / Quality |
| [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | v2 | Mission graphs for every main mission, dialogue, the sequencer, cinematic cameras, phone messages |
| Editor shell (studio) | v2 | Retained UI, scale to the city team, task board and tool-call views for many harness sessions at once (the studio calls no model) |
| World editor (studio) | ↑ | District tools, build-out scrubber, interior editing, the game's content rules as validators |
| Graph tools (studio) | v2 | Quest and dialogue graphs, graph diff and merge |
| Collaboration (studio) | v2 | Real-time multi-user editing with human and agent participants |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | ↑ | Console packaging and certification checklists |

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 One block | One city block: buildings, a live ground floor, pedestrians and traffic, heat, on foot and in a car | The block holds the population budget for that area |
| M2 Vertical slice | A few missions in one district at final quality, with the launch weapons and vehicles they use | Slice meets §6 on PC min and a console devkit; feel and onboarding playtests pass their gates |
| M3 The story | Every chapter playable in rough form | Mission-runner bots finish every main mission |
| M4 Launch content | The launch vehicle and weapon lists, side activities, photo mode, the radio, accessibility | No launch-blocking bugs; budgets green nightly; content validators green |
| M5 Ship | PC and console release | Exit criteria met |

## 5. How developers and AI agents build it

**People**: a creative director who signs feel and voice, an architect, mission designers, and one
approver per district. Agents make the city, the animation, the UI and the draft lines.

**Agents**

- *District agents* run the build-out graphs from the chapter state table. A person approves landmark buildings; the agents generate the rest.
- *Mission agents* build mission graphs from the game's design. Designers own pacing.
- *Population implementers* build schedules, traffic and heat. A safety check fails any path where a civilian is harmed outside an authored fail state.
- *Cinematic agents* assemble the cutscenes. A person approves the cameras and signs the voice.
- *Mission-runner bots* play every main mission nightly.

**Key practice**: each district has CPU, GPU, memory and population budgets, enforced by a nightly
drive and a mission run. Map data is the layout source. Chapter build-out is a state on a building,
not a copy of the map.

**Example agent-sized tasks**

- "Author one chapter's build-out for a block as data, and add a validator that fails the cook if a building is in a state the chapter does not allow."
- "Implement heat with out-of-bounds bands, with a bot that walks past the edge of the play space and does not find a wall."
- "Build a mission from its design beats as a quest graph, with a mission-runner test."

## 6. Performance targets

| Metric | Target |
|---|---|
| Frame rate | 60 fps on PC min (upscaled) and the console devkit; 120 fps on PC high |
| Feel | End-to-end ≤ 80 ms at 60 fps; first motion ≤ 50 ms; fire ≤ 33 ms |
| Living city | 1,000 active pedestrians and 400 active vehicles near the player (engine budget; P7 doubles it) |
| Population simulation | ≤ 2 ms CPU for active agents, ≤ 0.5 ms for virtual agents |
| Character rendering | ≤ 2.5 ms GPU for crowds at that density |
| GI and reflections | ≤ 4 ms GPU (RT path), ≤ 3 ms (fallback) |
| Interiors | Enter an interior with no load and no hitch above 2× budget |
| Memory | ≤ 12 GB RAM / 8 GB VRAM on PC min; within the console budget with ≥ 2 GB headroom |
| Streaming | The densest street at night, in a car, inside the hitch gate |
| Saves | Save ≤ 1 s, load into the city ≤ 15 s |

## 7. Exit criteria

- [ ] The game released on PC and the first console; certification passed.
- [ ] The launch content in the build; the game's content validators green.
- [ ] §6 met on nightly city routes and mission runs.
- [ ] Every main mission playable start to finish; mission-runner bots green for 10 nights.
- [ ] Civilian-safety bots find no harm path that is not an authored fail state. Out-of-bounds heat works with no wall.
- [ ] Shipped voice signed off by a person, with the sign-off recorded.
- [ ] Population counts in §6 held in the densest street at night.
- [ ] P1–P5 replay, drive and mission suites run in CI.

## 8. Risks

| Risk | Mitigation |
|---|---|
| The city drifts from its design as agents dress it | The build-out table and the content validators are CI gates |
| Population cost in the densest districts | AI LOD, per-district budgets, the M1 measurement |
| Agents sand the voice off | Human sign-off on shipped voice; generated draft lines cannot ship unsigned |
| The vertical slice was already fun and production dilutes it | The P1–P4 games and the slice stay in the CI suites |
| Console bring-up late | Console backend started in P4; a devkit build is required at M2 |
| Scope slips past launch content | Anything not in the launch list is out of this exit list |
