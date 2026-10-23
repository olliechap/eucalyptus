# Phase 5: *Aus Vegas* (single-player open city)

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
| Game | *Aus Vegas*: Troy Hale's single-player open city, eight chapters, from the charter to *Open City* |
| Players | 1 |
| Platforms | Windows, Linux, first console platform |
| Engine goal | The living city and the story at the phase's budgets: population, behaviour, narrative, character rendering, destruction, GI v2 |
| Previous phase | [P4 *Scrub Derby*](phase-4-scrub-derby.md) |
| Next phase | [P6 *Open City Sessions*](phase-6-open-sessions.md) |
| Overview | [Roadmap](README.md) |

## 1. Why this slice

This is the game you stay in. The ring, the crane, the shift and the Derby are already finished games. Here they sit inside Troy Hale's city, and the city is playable from the charter to the open end of *Open City* without waiting for a session or a shard.

**Picture**: 3D, third person, the same cameras as the crane and the Derby. On foot, 3.2 m back and 0.55 m off the shoulder. In a vehicle, the driving chase (5.5 m, or 8 m in a truck), field of view widening at speed. Photo mode, when it ships with tier A, is the free camera from the feel spec, up to 15 m, and it cannot pass through walls.

## 2. Game design and scope

**Look and feel**: Two cities at street level. East of Neon Dirt, on the Drag, the light is imported: pastel podiums, convertibles, palms in white-sand planters. Everywhere else is red dirt, steel palms, dongas and dirty neon, and the towers above both are still bare. Night is when the ground floors are loudest and the concrete goes dark a few floors up. The Brochure PA talks over it. Red Dirt FM is the ute. Glasshouse is the only fully glazed tower until *Open City* glazes two more on the Drag.

**The session**: A session is as long as you want, and the game has an end. You play the Mains from *Founding Aus Vegas* through *Open City*. Between them you take the job, the race, the ring or the street event the chapter has opened. You are done when the last *Open City* Main has played and the Drink has started to fill. You keep playing because the boards, Count Night and the city do not close. Heat chases you. After the war it becomes a queue. Civilians are never the target.

**Story and map**

- Eight chapters: *Founding Aus Vegas*, *Arrival*, *Night Shift*, *Conti Jobs*, *Double Agent*, *Desert Escape*, *City at War*, *Open City*. Every Main. Sides whose reward exists another way are tier C and can slip.
- The Zone, opening the way the wiki opens it. *Night Shift* is one tower. *Conti Jobs* is the Teeth, Camp Yellow, Merv's yard, Oasis Links and the dry Cut, out to Scrub Gate. *Double Agent* adds Glasshouse, the Scrub Relay, the north Drag, the Estates, the Yards and the Loop. *Desert Escape* is the one-way scrub trip (*Wombat Crossing*). *City at War* is the same city as a war board. *Open City* is the transit chit, the highway, the salt flats, the sanctuary, and Croft's Cut filling.
- City build-out by chapter: about 20% at Founding, about 55% at Arrival and Night Shift, then 60%, 75%, 75%, about 70% standing in the war, and 80%+ in *Open City*. Permanent skeletons stay skeletons: about 70% of Skeleton Row, the Night Shift tower, the Loop on-ramp to nowhere, the WINDOWS COMING SOON tower. Glasshouse is the only fully glazed tower until *Open City*, when Redline glazes exactly two Drag towers.
- The city core is about two kilometres across. The Drag (Opportunity Parade) runs about four kilometres from the Royal Sandstone to the Lucky Country. There is no hard wall. Leaving the play space is out-of-bounds heat: Clem on the two-way, a tail, dingoes and static, then heat that does not cool.

**The wiki's Slice 1, inside this phase**

The first shippable chunk of P5 is the wiki's vertical slice, not a new layout: *Aus Fuckin Vegas* (Swing Field to Sunset), *Spanner*, *Back-Seat Roster*, *Ute Grit*, *Nails Juice Run*; Skeleton Row's Night Shift tower, Neon Dirt, the south half of the Drag, the Camp Yellow gate; the six guns plus the spanner and fists; Troy's ute, the Cruiser, a Drag convertible, a FIFO sedan, a Redline SUV, and the Dollarbird loaner at Merv's fringe yard; heat at *Conti Jobs* rules; Teeth Jumps, Sky Pool Drop, Two-Up, Last Bus, and the four street events Cage Stuck, Flat Out, Pokie Jackpot Riot and Lost Dog; the Brochure PA, one hour of Red Dirt FM, Clem's achievement card.

**Launch (tier A) around that slice**

- The rest of the Mains, the district build-out, the transit chit, region locks, lolly shop fronts you can own, ticket upgrades, photo mode and the Swing Sheet front page, the street events, and Count Night as a single-player heist.
- Tier A vehicles: Troy's ute, the utes cars and vans, the Cruiser, Redline's vehicles, Drag traffic and convertibles, the gold courtesy limo, road trains, the Last Bus and FIFO buses, emus, road bikes, sport bikes, scooters, trail and enduro bikes, tinnies on Drink stage 1. Garages, mods and the motorbike handling model.
- Tier A weapons: the adjustable spanner, fists, star picket, cricket bat, nail gun, Mallee .38, Ironbark 9, Brolga Shift SMG, Mallee Pump 12, Desert Rifle, Brolga R-7, Glitter Cannon, Molotov, gel stick, smoke canister, fire extinguisher, rebar grapnel.
- Player systems that the open city runs on: Troy's stats, heat and checkpoints, health money and passes, respect, saves and properties, the radio, pagers and phones, wardrobe, the map unlocks, controls and photo mode. Count Night uses the crew the wiki names (Nails, Frost, Paulie, Nash, Dot Farrugia, Bron Hatch), two at a time, and never Conti.
- Drink stage 1 fills on screen in *Open City*. That shot ships. Stages 2 and 3 do not.

**Out of scope for launch**: everything the wiki marks tier B or C (see the roadmap overview). Drop-in co-op is P6. A persistent online city is P7.

**Who makes it**: Agents generate districts, props, ambient people, vehicles, weapons, UI, music beds and draft lines. One person approves a district before it ships, and a person signs the voice: the Brochure PA, Red Dirt FM and Clem. Agents do not ship those three unsigned. There is no art department and no capture stage staffed as a team. Agents in their own harness are the production path for meshes, textures, clips and draft dialogue, and the [asset database](../../modules/assets/asset-database.md) holds their provenance and review state. [Procedural generation](../../modules/world/procedural-generation.md) builds blocks and interiors from the chapter state. The [asset pipeline](../../modules/assets/asset-pipeline.md) cooks the city. The world editor and graph tools are where approved missions and districts are laid. [Character rendering](../../modules/rendering/character-rendering.md) and the [audio engine](../../modules/audio/audio-engine.md) present them. The glaze rule is a validator, not a taste pass.

## 3. Engine modules and maturity

Everything from P4 carries forward. New or hardened in P5:

| Module | Level | What P5 needs |
|---|---|---|
| [Platform](../../modules/core/platform.md) | ↑ | First console backend, suspend/resume, platform services |
| [Asset database](../../modules/assets/asset-database.md) | v2 | Provenance and review state at the city's asset count, including the agent-made props, ambient people, vehicles and draft lines; search for agents. A person approves the district and signs the PA, the radio and Clem |
| [World partition](../../modules/world/world-partition.md) | v2 | Interiors (lolly fronts, count rooms, the donga), data layers per chapter build-out, repeated tower frames |
| [Procedural generation](../../modules/world/procedural-generation.md) | v2 | Teeth blocks and bare towers, the Drag's podiums, interior layouts, street dressing; the build-out state is data, not a second map |
| [Time and weather](../../modules/world/time-weather.md) | ↑ | Weather per chapter, the dust storm in *Camp Yellow Squeeze*, schedules on the world clock |
| [RHI](../../modules/rendering/rhi.md) | ↑ | Hardware ray tracing, the console backend |
| [Materials and shaders](../../modules/rendering/materials-shaders.md) | v2 | Layered materials, dust and neon, decals, bare concrete against glazed Glasshouse |
| [Character rendering](../../modules/rendering/character-rendering.md) | v2 | Skin, eyes, hair LOD, facial performance for the named cast, crowd rendering at the phase budget (1,000 active pedestrians plus impostors) |
| [Lighting and GI](../../modules/rendering/lighting-gi.md) | v2 | RT GI and reflections, neon and the unfinished towers at night |
| [Environment rendering](../../modules/rendering/environment.md) | v2 | Drink stage 1 filling the Cut, rain, dust, the imported palms on the Drag |
| [VFX](../../modules/rendering/vfx.md) | v2 | Explosions, fire, smoke, the C4 that must not go off, war overlays |
| [Physics](../../modules/simulation/physics.md) | ↑ | Cloth, ragdolls, props in the Teeth |
| [Vehicles](../../modules/simulation/vehicles.md) | ↑ | The tier A list, tinnies on stage 1 water, pursuit inputs for Redline |
| [Destruction](../../modules/simulation/destruction.md) | v1 | Pre-fractured cover and props, scripted collapses in the war set pieces, debris pooling, nav invalidation. Funded Teeth decks never gain glass |
| [Animation](../../modules/simulation/animation.md) | v2 | Motion matching, full-body IK, physical animation, facial animation and lipsync, crowd LOD |
| [Audio engine](../../modules/audio/audio-engine.md) | v2 | The Brochure PA, Red Dirt FM, urban occlusion, adaptive music, dialogue. The voice is never cut |
| [Navigation](../../modules/game-ai/navigation.md) | v2 | Sidewalks, the Strip, crowds, runtime tile rebuild after destruction |
| [Behaviour](../../modules/game-ai/behavior.md) | v2 | Perception, squads, Redline and casino security, ambient reactions. Aim assist never helps harm a civilian; trying is a fail state |
| [Population](../../modules/game-ai/population.md) | v2 | Pedestrians, traffic with rules, Redline response by chapter, the wanted-style heat hooks, virtual agents off-screen. Engine budget: 1,000 active pedestrians and 400 active vehicles near the player |
| [Input](../../modules/gameplay/input.md) | ↑ | The feel spec, accessibility remapping, aim assist tiers |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | v2 | Inventory, interaction, cover, heat, the economy of toys and cash, saves of world state, properties |
| [Scripting](../../modules/gameplay/scripting.md) | v2 | WASM sandbox for trial gameplay code; visual scripting for missions |
| [UI runtime](../../modules/gameplay/ui-runtime.md) | v2 | Localisation budget (10 languages, including RTL, as the engine target), accessibility, the pager and the phone |
| [Player settings](../../modules/gameplay/player-settings.md) | ↑ | Accessibility page, text and speech language, HDR calibration, ray tracing toggle, console Performance / Quality |
| [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | v2 | Mission graphs for every Main, dialogue, the sequencer, cinematic cameras, pager messages |
| Editor shell | v2 | Retained UI, scale to the city team, task board and tool-call views for many harness sessions at once (the studio calls no model) |
| World editor | ↑ | District tools, build-out scrubber, interior editing, the Glasshouse glaze rule as a validator |
| Graph tools | v2 | Quest and dialogue graphs, graph diff and merge |
| Collaboration | v2 | Real-time multi-user editing with human and agent participants |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | ↑ | Console packaging and certification checklists |

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 A Teeth block | One block of Neon Dirt and the Night Shift tower: bare frame, a live ground floor, pedestrians and traffic, heat at *Conti Jobs* rules, on foot and in the ute | The block holds the population budget for that area |
| M2 Vertical slice | The wiki's Slice 1 at final quality, including the five missions, the six guns, the five vehicles, and the five activities already prototyped in P1, P2 and P4 where they overlap | Slice meets §6 on PC min and a console devkit; feel and onboarding playtests pass their gates |
| M3 The chapters | *Conti Jobs* through *Open City* playable in rough form, including *Wombat Crossing*, the war, the transit chit, Drink stage 1, and single-player Count Night | Mission-runner bots finish every Main |
| M4 Launch content | Tier A vehicles and weapons, street events, lolly fronts, photo mode, the PA and the radio, accessibility | No launch-blocking bugs; budgets green nightly; lockcheck green, including the glaze rule |
| M5 Ship | PC and console release of single-player Aus Vegas | Exit criteria met |

## 5. How developers and AI agents build it

**People**: a creative director who signs feel and voice, an architect, mission designers, and one approver per district. Agents make the city, the animation, the UI and the draft lines. A person signs the PA, the radio and Clem. There is no art staff.

**Agents**

- *District agents* run the build-out graphs from the chapter state table. A person approves Glasshouse, the Night Shift tower, the Loop on-ramp and the two glazed Drag towers. The agents generate the rest.
- *Mission agents* build mission graphs from the wiki's chapter pages. Designers own pacing.
- *Population implementers* build schedules, traffic and heat. A safety check fails any path where a civilian is harmed outside an authored fail state.
- *Cinematic agents* assemble the charter, the apron and the war. A person approves the cameras and signs the voice. The shots are generated, then accepted.
- *Mission-runner bots* play every Main nightly.

**Key practice**: each district has CPU, GPU, memory and population budgets, enforced by a nightly drive and a mission run. The GeoJSON is the layout source. Chapter build-out is a state on a building, not a copy of the map.

**Example agent-sized tasks**

- "Author the *Conti Jobs* build-out for the Night Shift tower as a permanent frame, and add the validator that fails the cook if any other tower is fully glazed before *Open City*."
- "Implement heat for *Conti Jobs*, including the Motel Row carport and the out-of-bounds bands, with a bot that walks past the deep line and does not find a wall."
- "Build *Nails Juice Run* from its wiki beats as a quest graph, ending on the Sky Pool diving board, with a mission-runner test."

## 6. Performance targets

| Metric | Target |
|---|---|
| Frame rate | 60 fps on PC min (upscaled) and the console devkit; 120 fps on PC high |
| Feel | End-to-end ≤ 80 ms at 60 fps; first motion ≤ 50 ms; fire ≤ 33 ms |
| Living city | 1,000 active pedestrians and 400 active vehicles near the player (engine budget; P7 doubles it) |
| Population simulation | ≤ 2 ms CPU for active agents, ≤ 0.5 ms for virtual agents |
| Character rendering | ≤ 2.5 ms GPU for crowds at that density |
| GI and reflections | ≤ 4 ms GPU (RT path), ≤ 3 ms (fallback) |
| Interiors | Enter a lolly front or a count room with no load and no hitch above 2× budget |
| Memory | ≤ 12 GB RAM / 8 GB VRAM on PC min; within the console budget with ≥ 2 GB headroom |
| Streaming | The Drag at night, in the ute, inside the hitch gate |
| Saves | Save ≤ 1 s, load into the city ≤ 15 s |

## 7. Exit criteria

- [ ] Single-player Aus Vegas released on PC and the first console; certification passed.
- [ ] Tier A content from §2 in the build; Drink stage 1 fills on screen; Glasshouse and the two *Open City* Drag towers are the only fully glazed towers.
- [ ] §6 met on nightly city routes and mission runs.
- [ ] Every Main playable start to finish; mission-runner bots green for 10 nights.
- [ ] Civilian-safety bots find no harm path that is not an authored fail state. Out-of-bounds heat works with no wall.
- [ ] The Brochure PA, Red Dirt FM and Clem's logbook shipped; voice sign-off recorded.
- [ ] Population counts in §6 held in the densest stretch of the Drag at night.
- [ ] P1–P5 replay, ride and mission suites run in CI.

## 8. Risks

| Risk | Mitigation |
|---|---|
| The city finishes itself | The build-out table and the glaze validator are CI gates; funded floors in the later loop never gain glass |
| Population cost in the Teeth | AI LOD, per-district budgets, the M1 measurement |
| Agents sand the voice off | Human sign-off on the PA, the radio and Clem; generated draft lines cannot ship as those |
| Slice 1 was already fun and production dilutes it | *Spanner*, the crane and the ring stay in the CI suites from P1–P3 |
| Console bring-up late | Console backend started in P4; a devkit build is required at M2 |
| Scope slips into tier B | Drink stages 2 and 3, Second Swing, Build the City Back and the weekly bounty board are out of this exit list |
