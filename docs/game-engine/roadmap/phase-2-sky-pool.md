# Phase 2: *Sky Pool Drop* (Skeleton Row crane)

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
| Game | *Sky Pool Drop*: climb the tallest crane on Skeleton Row, walk the jib, jump into the level-forty Sky Pool |
| Players | 1 |
| Platforms | Windows, Linux, macOS; PC store release |
| Engine goal | 3D rendering, content pipeline, physics, animation, and an editor that artists and designers can use without programmers |
| Previous phase | [P1 *Two-Up*](phase-1-two-up.md) |
| Next phase | [P3 *Night Shift*](phase-3-night-shift.md) |
| Overview | [Roadmap](README.md) |

## 1. Why this slice

*Sky Pool Drop* is a finished climb. Four rounds, one crane, a pool or a slab. You can land the night run and put the game down. You do not need the rest of Skeleton Row. In the full game it opens after *Nails Juice Run*. This phase is the crane on its own.

**Picture**: 3D, third person, behind Troy. On the mast and the ladder the camera is the feel spec's on-foot follow: 3.2 m back, 0.55 m off the shoulder, no rotational lag. On the jib it opens up so the level-forty pool and the drop are both in frame before you jump. First person is the optional mode from the feel spec, not the default.

## 2. Game design and scope

**Look and feel**: Bare frames and a crane that never got its building. The lower rounds are daylight, and the wind picks up as you go higher. The night run is the party: the infinity pool lit on level forty, the diving board out over the drop, Lachie's unit with no walls beside it, Neon Dirt's light a few blocks south. Concrete, rebar, sky, water. The hoist clanks, the wind is the mix, the splash or the slab is the landing, and the crowd calls "TEN!" when you deserve it.

**The session**: One climb. Ride the hoist, take the ladder, walk the jib, jump, and steer for the water. The pool counts. Level thirty-nine's slab does not. Tier one, tier two, tier three, then the night run. The hands are the feel spec: input wins, stop means stop, climb at 1.5 m/s, hang rather than fall when stamina is empty. The game is over when you have landed the night run, or when you quit missing on purpose. You come back to get the call, and to stop hitting the slab. A clean landing is the score.

**Content**, from the Sky Pool Drop page:

- The base of the tallest crane on Skeleton Row as the start, then four rounds: tier one, tier two (the wind picks up), tier three (the top), and the night run with the party on.
- Troy on the crane. Clips for hoist, ladder, jib walk, jump, fall and land. Movement uses the feel spec: jump, vault, climb (scaffold, rebar, crane mast at 1.5 m/s, stamina, hang rather than fall when empty), crouch, sprint-slide, ladder snap.
- The level-forty infinity pool, the diving board that sticks out over the drop, and Lachie's off-plan unit with no walls beside the pool.
- In the full game a shorter variant runs off the siege tower in *Open City*. That variant waits for P5. This phase is the Skeleton Row crane only.
- Menus, a HUD for the round and stamina, checkpoints at each tier, controller support.

**Out of scope**: networking, the rest of Skeleton Row, vehicles, the Sky Pool pass reward (that is the full game's 100% payout), dialogue beyond the night-run call and Lachie's one line.

**Who makes it**: Agents generate Troy, the crane, the pool, the splash, the wind, the crowd call and the UI. One person approves each batch on the task board: the read of the drop, and that the landing is fair. There is no art or animation department. Agents write source meshes, textures, clips and sounds in their own harness, and nothing ships until that approval. The [asset pipeline](../modules/assets/asset-pipeline.md) imports them as `Origin::Generated` and cooks them, and the [asset database](../modules/assets/asset-database.md) records their provenance. [Animation](../modules/simulation/animation.md) plays the clips. The [world editor](../modules/editor/world-editor.md) is where the approved crane is placed. [Engine MCP](../modules/ai-tooling/engine-mcp.md) is how content agents dress and preview.

## 3. Engine modules and maturity

Everything from P1 carries forward. New or hardened in P2:

| Module | Level | What P2 needs |
|---|---|---|
| [Asset pipeline](../modules/assets/asset-pipeline.md) | v1 | glTF/FBX/PNG/EXR/WAV import; mesh optimisation; BC7/BC5 compression; animation compression; local derived-data cache; hot reload |
| [IO and streaming](../modules/assets/io-streaming.md) | v1 | Async IO, priorities, `.mpak` packages for release builds, residency budgets |
| [Asset database](../modules/assets/asset-database.md) | v1 | Metadata, dependencies, search, provenance, validation rules; provenance and budget rules for the agent-made crane, Troy, the pool and the sounds, approved on the task board before cook |
| [Renderer](../modules/rendering/renderer.md) | v1 | Render graph with barriers and transient aliasing, views, deferred/visibility-buffer path, debug views |
| [Geometry](../modules/rendering/geometry.md) | v1 | Instanced static/skinned meshes, frustum + HZB occlusion culling, discrete LODs |
| [Materials and shaders](../modules/rendering/materials-shaders.md) | v1 | Material graph → shader, material instances, PSO cache, hot reload |
| [Character rendering](../modules/rendering/character-rendering.md) | S | Troy, with simple skin shading on standard materials |
| [Lighting and GI](../modules/rendering/lighting-gi.md) | v1 | Clustered lights, cascaded shadow maps, screen-space GI and AO, light probes; the night run's work lights |
| [Time and weather](../modules/world/time-weather.md) | S | Wind field that picks up with height, for the upper jib |
| [Environment rendering](../modules/rendering/environment.md) | S | Analytic sky, height fog, wind on the upper jib |
| [Post and upscaling](../modules/rendering/post-upscaling.md) | v1 | TAA, tonemapping, exposure, bloom, colour grading |
| [VFX](../modules/rendering/vfx.md) | v1 | GPU particles, the pool splash, dust off the slab |
| [Physics](../modules/simulation/physics.md) | v1 | Rigid bodies, colliders, character-controller primitives, scene queries, fixed-tick determinism |
| [Animation](../modules/simulation/animation.md) | v1 | Clips, blend trees, state machines, foot IK; animation follows the capsule |
| [Audio engine](../modules/audio/audio-engine.md) | ↑ | 3D spatialisation, wind and crowd by height, the landing call |
| [Navigation](../modules/game-ai/navigation.md) | S | Offline navmesh on the pool deck for the night-run crowd |
| [Behaviour](../modules/game-ai/behavior.md) | S | The crowd that scores a landing; no combat AI |
| [Input](../modules/gameplay/input.md) | ↑ | Contexts (climb, fall, menu), gamepad curves, haptics |
| [Gameplay framework](../modules/gameplay/gameplay-framework.md) | v1 | Pawn/controller, movement modes from the feel spec (walk, jump, vault, climb, ladder, slide), checkpoints, saves |
| [Scripting](../modules/gameplay/scripting.md) | v1 | Visual-script runtime for tier gates and the wind |
| [UI runtime](../modules/gameplay/ui-runtime.md) | v1 | Menus, HUD, data binding, controller navigation |
| [Player settings](../modules/gameplay/player-settings.md) | v1 | Display with confirm and revert, presets and a GPU probe, graphics rows that exist, dead-zone visualizer, haptics intensity. Imports the ring's volume and binding files once |
| [Narrative and cinematics](../modules/gameplay/narrative-cinematics.md) | S | A camera beat at the top of tier three, before the jump |
| [Editor shell](../modules/editor/editor-shell.md) | v1 | Docking, inspector, content browser, undo/redo, PIE, project templates, agent integration v1 (Run and Launch open the user's harness in a terminal; the studio calls no model) |
| [World editor](../modules/editor/world-editor.md) | v1 | Viewports, gizmos, snapping, surface placement, outliner, prefabs, lighting preview |
| [Graph tools](../modules/editor/graph-tools.md) | v1 | Material, animation and visual-script graphs on one framework |
| [Collaboration](../modules/editor/collaboration.md) | v1 | Git + LFS, file locks for binary assets, in-editor change review |
| [Agent orchestration](../modules/ai-tooling/agent-orchestration.md) | ↑ | Content agents (placement, dressing, lighting suggestions) working through the editor |
| [Engine MCP](../modules/ai-tooling/engine-mcp.md) | ↑ | Editor automation (spawn, place, edit assets, run PIE) |
| [Verification](../modules/ai-tooling/verification.md) | ↑ | Golden images per tier, a traversal bot that lands each round |
| [Packaging and deployment](../modules/build-ops/packaging-deployment.md) | v1 | PC store packages, install-time PSO cache warm-up |

## Engine call surface

Phase 1 behaviour stays. This phase adds engine modules only. Sky Pool Drop is not written: no crane, pool, Troy, or landing content.

Callable on top of phase 1: `load_mesh` of `meshes/box.gltf` into positions and indices (a later call, after that file changes on disk, returns the new vertex count), a perspective `draw_mesh` of that box in the studio, a drag that orbits onto a different face, and one editor light in that view whose move changes which face is bright, `weld_positions`, `mesh_bounds`, and an in-memory derived cache; async `Vfs` reads, `order_reads`, uncompressed `.mpak` packages, and a residency budget; asset metadata, dependencies, search, provenance, and `validate`; render-graph order, text quads, and transient alias slots; frustum culling, a CPU depth-pyramid test, instances, and discrete LODs; a material graph that emits WGSL and a PSO key cache; linear-blend skinning; light cluster bins, cascade splits, and an occlusion factor; analytic sky, height fog, and wind; tonemap, grade, bloom, and a history blend; a CPU particle `burst`; 3D spheres, a capsule push, and a sphere raycast on a fixed step; clips, blend, a state machine, and foot reach; stereo gains, `spatial_gains`, and a height shelf; a triangle navmesh query and a vertex `path`; a crowd score with combat off; gamepad curves and haptics; movement modes, checkpoints, and a save blob; visual-script gates and a `Wind` node; menus, HUD values, `Bindings::resolve`, and controller focus; a camera beat; git porcelain, file locks, and review notes; one graph document for three kinds; snap, surface placement, `project_top`, and `lights_at`; a template name, left-panel tabs, the box preview in Content's detail, and Settings for the engine pin and the module map; golden bytes, a perf gate, and a traversal cursor. Content suggestions and headless place / edit / PIE ticks are recorded locally. They do not call a model and they do not open a port.

The studio module map does not move a ring. Asset pipeline, renderer, VFX, character rendering, lighting, environment, navigation, behaviour, narrative, the editor shell, and the world editor stay Stub. Packaging stays not started. S in the phase table is Stub. A row is v1 only when the sentence in the table above is met.

The Miri component is not published for toolchain 1.99.0, so the ECS tests were not run under Miri. Hard-limit benches stay ignored.

Still outside this tree: GPU deferred shading, GPU particles, GPU occlusion, GPU TAA, FBX, EXR, block compression, animation compression, Git LFS transfer, and PC store packages. zstd, OpenUSD, and DirectStorage are not dependencies, and their licences are not chosen.

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 3D foundation | Asset import and cook v1, renderer v1 with lit meshes and shadows, physics v1, Troy's capsule climbing a greybox mast | A greybox crane imported from glTF is climbable |
| M2 Vertical slice | Tier three at final quality: animated Troy, materials, GI, splash, audio; editor v1 used to build it | The slice meets §6 on PC min and passes a blind feel test (≥ 4/5) |
| M3 All four rounds | Base, three tiers and the night run, built in the editor; visual scripting for wind and the landing call | A traversal bot lands every round |
| M4 Polish | Menus, saves, the player-settings menu, the feel-spec latency targets on this crane | Budgets green for 10 nightly runs; no hitch above 2× budget |
| M5 Ship | PC store release | Exit criteria met |

## 5. How developers and AI agents build it

**People**: an architect, a designer for the climb and for movement feel, and one approver for the generated crane, the animation and the sound. Agents make the models, the clips, the audio and the dressing. The approver accepts or rejects a batch.

**Agents**

- *Engine implementers* build renderer, geometry, materials, physics and animation crates from their specs, with perf agents watching budgets on tier three.
- *Editor agents* build the editor shell, world editor and graph tools from designer requests filed as tasks in the studio.
- *Content agents* work inside the editor through [engine MCP](../modules/ai-tooling/engine-mcp.md): dress the crane from approved kits, propose lights, generate collision and LODs. Humans approve each batch.
- *Tester agents* write the traversal bot, golden images per camera bookmark, and animation-state coverage for climb, jib and fall.

**Key practice**: designers never wait on programmers for tooling. Every tool request goes to the task board with an acceptance test written by the designer in plain language.

**Example agent-sized tasks**

- "Add climb as a `CharacterMovement` mode per the feel spec (1.5 m/s, stamina drain, hang on empty); include a replay test on the mast."
- "Implement HZB occlusion culling per [geometry](../modules/rendering/geometry.md); gate on the tier-two culling benchmark."
- "Place the level-forty pool and the overhanging diving board in [world editor](../modules/editor/world-editor.md), with undo, and a bot test that a steered fall lands in the water."

## 6. Performance targets

| Metric | Target (PC min, 1080p) |
|---|---|
| Frame rate | 60 fps locked; 120 fps on PC high |
| GPU frame | ≤ 14 ms |
| CPU game + render submission | ≤ 4 ms + ≤ 3 ms |
| Input-to-photon latency | ≤ 50 ms at 60 fps (feel-spec target; ceiling 67 ms to first motion) |
| Memory | ≤ 4 GB RAM, ≤ 3 GB VRAM |
| Round restart | ≤ 3 s, no hitch > 33 ms |
| Asset hot reload | Textures/materials ≤ 1 s, meshes ≤ 3 s |
| Editor | Opens the crane project ≤ 10 s; viewport ≥ 60 fps on tier three |

## 7. Exit criteria

- [ ] *Sky Pool Drop* released on a PC store: all four rounds, land or slab.
- [ ] §6 targets met; all v1 module budgets green for 10 nightly runs.
- [ ] Crash-free sessions ≥ 99.5% across closed playtests that return their local reports.
- [ ] The crane built in the editor by designers and artists.
- [ ] Content round-trip: import → edit → hot reload → cook → ship works for every asset type used.
- [ ] Physics and animation deterministic at fixed tick (replay tests pass across worker counts).
- [ ] P1 and P2 replay suites run in CI.

## 8. Risks

| Risk | Mitigation |
|---|---|
| Editor usability falls short for non-programmers | Weekly usability sessions with the crane designer; tool requests tracked as tasks on the board |
| Movement feel is subjective and hard for agents | Designer owns tuning via cvars and curves; agents implement the feel-spec modes and tests |
| The jump is unfair | The pool, the board and the slab are measured in the editor; the bot records miss distance |
| PSO compile hitches | Precompile from cook-time PSO lists; install-time warm-up; hitch gate in verification |
| Generated placeholders leak into release | Provenance flags; release validation blocks unapproved generated assets |
