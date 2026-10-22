# Phase 2: *Sky Pool Drop* (Skeleton Row crane)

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

Phase 1 behaviour stays. Phase 2 has not shipped. Of the exit criteria in §7, only determinism is met.

*Sky Pool Drop* was removed from the repository in October 2026. What follows records where it stood then; the engine rows it met are still in the engine, and the game's own folder, bot, gates, golden proposals and board tasks went with it.

**The game.** *Sky Pool Drop* was playable from `engine/games/sky-pool-drop/`. It had the four rounds from the hoist to the pool; a stand-in Troy, GPU-skinned, with imported clips; the crane and the level-forty pool as a greybox scene in RON, dressed with CC0 meshes and textures; the wind and its gusts; the judges and the night-run crowd on a navmesh; the HUD, the menus and saved progress; the tier-three camera beat; the splash and the slab dust; the night-run work lights; and the post chain and the GPU sky. Its tests land every round from the hoist and from its checkpoint, and match replays across worker counts. `--headless --bot` runs the traversal bot. CI packages a dev-signed Linux playtest archive on each merge that changes the game, and Windows and macOS archives on demand from the Actions tab (`.github/workflows/playtest.yml`), after a playtest cook checks and cooks the content. Each carries the cooked `content.mpak`, which the game loads through the game client as it loads `content/` from cargo, with the content's licence texts and credits, and the PSO payload the game warms on first launch. They are not store builds. The engine changes the game asked for were in its `docs/engine-improvements.md`.

**The studio and the agents.** The studio has the [world editor](../modules/editor/world-editor.md) v1 on World and [graph tools](../modules/editor/graph-tools.md) v1 on Graphs. Play in World's header runs the game as its own program: Standalone in the game's window, or Simulate, where the traversal bot plays and the studio pauses, steps and stops it ([editor shell](../modules/editor/editor-shell.md)). When a person lets agents drive it, a running studio serves its `editor_*` tools to them through a file mailbox in `.eucalyptus/studio/` ([engine MCP](../modules/ai-tooling/engine-mcp.md)). Placement, dressing and lighting [content agents](../modules/ai-tooling/agent-orchestration.md) work through those tools and leave one staged run for a person to accept or reject. [Verification](../modules/ai-tooling/verification.md) has a pre-merge bot gate and a nightly screenshot gate for each round. `euc-verify` runs them; CI does not run them yet. The studio still calls no model and opens no port: Play talks to the game over stdin and stdout, and agents reach the studio through files. Each module spec's Implementation status says what else it has.

**How the studio shows it.** The Engine page measures modules against the phase of the latest game under `engine/games/`, which is now P2. It reads the version due from each spec's "Phase first needed", and whether a module is started from its **Done.** paragraph. It does not record which version a module has reached, so it never moves a ring. It shows no module that P2 needs as not started.

**Rows met.** A row is at its level only when the sentence in the table above is met by the code. Met here means the engine does what the sentence says, and where the sentence names *Sky Pool Drop* content, the game has it. It does not mean the §6 budgets are measured. S in the phase table is Stub.

Met (30): asset database (no person has approved the game's third-party files yet, so a release cook of it refuses until one marks task 202 done); asset pipeline; IO and streaming; renderer (the deferred path; there is no visibility buffer); geometry; materials and shaders; character rendering; lighting and GI; time and weather; environment rendering; post and upscaling; VFX; physics; animation; audio engine; navigation; behaviour; input; gameplay framework; scripting; UI runtime; player settings (the RHI reports no adapter memory, so the probe ranks a GPU by its timed pass, up to High); narrative and cinematics; editor shell (Play runs the game as its own program, not in the viewport; a new game's `src/main.rs` opens its window and runs under Play); world editor; graph tools; collaboration; agent orchestration; engine MCP (agents place and move actors and edit the three graph kinds; other asset edits are not commands yet); packaging and deployment (the packager writes PC store builds and *Sky Pool Drop*'s package ships its cooked content and warms its PSOs on first launch, but no build has been uploaded to a store: on 2026-10-17 Ollie counted the row met without one, and a real store upload is release work for a later phase).

Not met (1):

- **Verification**: what is left is Ollie approving the goldens. Each round's screenshot gate has its shots proposed on task 201 (48 at 640x360, from linux with lavapipe, the same over two runs), and the studio's Goldens page approves them once he marks the task done. Until then the gates fail with "no golden". The bot lands every round.

The game does not use some of what the met rows built. Troy runs on an animation graph (`content/anim/troy.magraph`) with crossfades, an eased speed and the engine's foot IK, which keeps his soles out of the deck and his feet on the narrow beams ([engine improvements](../../../engine/games/sky-pool-drop/docs/engine-improvements.md)). The crane is its RON scene, not a world-editor level.

**Still outside this tree**: the visibility-buffer path, two-pass occlusion, BC6H and ASTC, TAAU and upscalers, virtual shadow maps, drawing translucent materials, store upload and real code signing, a nightly CI run, and measured budgets: the 249 baselines in `verify/baselines/` hold no samples. zstd, OpenUSD and DirectStorage are not dependencies, and their licences are not chosen. The Miri component is not published for toolchain 1.99.0, so the ECS tests were not run under Miri. Hard-limit benches stay ignored.

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 3D foundation | Asset import and cook v1, renderer v1 with lit meshes and shadows, physics v1, Troy's capsule climbing a greybox mast | A greybox crane imported from glTF is climbable |
| M2 Vertical slice | Tier three at final quality: animated Troy, materials, GI, splash, audio; editor v1 used to build it | The slice meets §6 on PC min and passes a blind feel test (≥ 4/5) |
| M3 All four rounds | Base, three tiers and the night run, built in the editor; visual scripting for wind and the landing call | A traversal bot lands every round |
| M4 Polish | Menus, saves, the player-settings menu, the feel-spec latency targets on this crane | Budgets green for 10 nightly runs; no hitch above 2× budget |
| M5 Ship | PC store release | Exit criteria met |

Where they stand: M1 is not met as written. Troy climbs the greybox crane, but the greybox is a RON scene, not a glTF import. M2 is not met: §6 is not measured, and there has been no blind feel test. M3's done-when is met: the bot lands every round from the hoist and from each checkpoint, and the wind and the landing call are visual scripts. The rounds are the RON scene, not built in the editor. M4 and M5 are not met.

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
- [x] Physics and animation deterministic at fixed tick (replay tests pass across worker counts).
- [ ] P1 and P2 replay suites run in CI.

The determinism box is ticked from `euc_physics/tests/determinism.rs` (0, 1, 2 and 4 workers) and `euc_animation/tests/ecs.rs` (0, 1, 2 and 4 workers), which pass. The rest are open. The game is not on a store. No budget is measured, and no nightly run exists. Nothing computes a crash-free rate across playtests yet ([telemetry](../modules/build-ops/telemetry-liveops.md)). The crane is a RON scene in the game's content, not built in the editor. CI's `cargo test` runs the *Sky Pool Drop* replays, but *Two-Up* is not written, so P1 has no replay suite.

## 8. Risks

| Risk | Mitigation |
|---|---|
| Editor usability falls short for non-programmers | Weekly usability sessions with the crane designer; tool requests tracked as tasks on the board |
| Movement feel is subjective and hard for agents | Designer owns tuning via cvars and curves; agents implement the feel-spec modes and tests |
| The jump is unfair | The pool, the board and the slab are measured in the editor; the bot records miss distance |
| PSO compile hitches | Precompile from cook-time PSO lists; install-time warm-up; hitch gate in verification |
| Generated placeholders leak into release | Provenance flags; release validation blocks unapproved generated assets |
