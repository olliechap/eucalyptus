# Phase 2: a 3D traversal game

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
| Game | A short, finished third-person 3D traversal game (climb, jump, land), chosen when the phase is built |
| Players | 1 |
| Platforms | Windows, Linux, macOS; PC store release |
| Engine goal | 3D rendering, content pipeline, physics, animation, and an editor that artists and designers can use without programmers |
| Previous phase | [P1: a small 2D game](phase-1-2d-game.md) |
| Next phase | [P3a and P3b: a third-person action slice, then online](phase-3-action-slice.md) |
| Overview | [Roadmap](README.md) |

## 1. What the phase game must be

The P2 game is a short 3D traversal course a player can finish: a few rounds of rising difficulty
on one structure, ending in a landing that is scored. Which game it is gets decided when the phase
is built. It has to exercise:

- **Picture**: 3D, third person, behind the player character, using the feel spec's on-foot follow
  camera (3.2 m back, 0.55 m off the shoulder, no rotational lag). The camera opens up where the
  next move and its landing both need to be in frame. First person is the feel spec's optional
  mode, not the default.
- **Movement from the feel spec**: walk, jump, vault, climb (1.5 m/s, stamina, hang rather than fall
  when empty), crouch, sprint-slide, ladder snap. Input wins and stop means stop.
- **A few rounds** with checkpoints, getting harder (wind that rises with height, a night round with
  work lights), each landed by a traversal bot.
- **A small crowd** on a navmesh that reacts to the landing, with no combat AI.
- **One camera beat** before the final move, played from data.
- Menus, a HUD for the round and stamina, saved progress and controller support.

## 2. Scope

**Out of scope**: networking, vehicles, combat, dialogue beyond a line or two.

**Who makes it**: Agents generate the player character, the course, the effects, the wind, the crowd
and the UI. One person approves each batch on the task board: the read of each move, and that the
landing is fair. Agents write source meshes, textures, clips and sounds in their own harness, and
nothing ships until that approval. The [asset pipeline](../../modules/assets/asset-pipeline.md)
imports them as `Origin::Generated` and cooks them, and the
[asset database](../../modules/assets/asset-database.md) records their provenance.
[Animation](../../modules/simulation/animation.md) plays the clips. The world editor (studio) is
where the approved course is placed. [Engine MCP](../../modules/ai-tooling/engine-mcp.md) is how
content agents dress and preview.

## 3. Engine modules and maturity

Everything from P1 carries forward. New or hardened in P2:

| Module | Level | What P2 needs |
|---|---|---|
| [Asset pipeline](../../modules/assets/asset-pipeline.md) | v1 | glTF/FBX/PNG/EXR/WAV import; mesh optimisation; BC7/BC5 compression; animation compression; local derived-data cache; hot reload |
| [IO and streaming](../../modules/assets/io-streaming.md) | v1 | Async IO, priorities, `.mpak` packages for release builds, residency budgets |
| [Asset database](../../modules/assets/asset-database.md) | v1 | Metadata, dependencies, search, provenance, validation rules; provenance and budget rules for the agent-made course, character and sounds, approved on the task board before cook |
| [Renderer](../../modules/rendering/renderer.md) | v1 | Render graph with barriers and transient aliasing, views, deferred/visibility-buffer path, debug views |
| [Geometry](../../modules/rendering/geometry.md) | v1 | Instanced static/skinned meshes, frustum + HZB occlusion culling, discrete LODs |
| [Materials and shaders](../../modules/rendering/materials-shaders.md) | v1 | Material graph → shader, material instances, PSO cache, hot reload |
| [Character rendering](../../modules/rendering/character-rendering.md) | S | The player character, with simple skin shading on standard materials |
| [Lighting and GI](../../modules/rendering/lighting-gi.md) | v1 | Clustered lights, cascaded shadow maps, screen-space GI and AO, light probes; the night round's work lights |
| [Time and weather](../../modules/world/time-weather.md) | S | Wind field that picks up with height |
| [Environment rendering](../../modules/rendering/environment.md) | S | Analytic sky, height fog, wind |
| [Post and upscaling](../../modules/rendering/post-upscaling.md) | v1 | TAA, tonemapping, exposure, bloom, colour grading |
| [VFX](../../modules/rendering/vfx.md) | v1 | GPU particles, splash and dust on landing |
| [Physics](../../modules/simulation/physics.md) | v1 | Rigid bodies, colliders, character-controller primitives, scene queries, fixed-tick determinism |
| [Animation](../../modules/simulation/animation.md) | v1 | Clips, blend trees, state machines, foot IK; animation follows the capsule |
| [Audio engine](../../modules/audio/audio-engine.md) | ↑ | 3D spatialisation, wind and crowd by height, the landing call |
| [Navigation](../../modules/game-ai/navigation.md) | S | Offline navmesh for the crowd |
| [Behaviour](../../modules/game-ai/behavior.md) | S | The crowd that scores a landing; no combat AI |
| [Input](../../modules/gameplay/input.md) | ↑ | Contexts (climb, fall, menu), gamepad curves, haptics |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | v1 | Pawn/controller, movement modes from the feel spec (walk, jump, vault, climb, ladder, slide), checkpoints, saves |
| [Scripting](../../modules/gameplay/scripting.md) | v1 | Visual-script runtime for round gates and the wind |
| [UI runtime](../../modules/gameplay/ui-runtime.md) | v1 | Menus, HUD, data binding, controller navigation |
| [Player settings](../../modules/gameplay/player-settings.md) | v1 | Display with confirm and revert, presets and a GPU probe, graphics rows that exist, dead-zone visualizer, haptics intensity. Imports the P1 volume and binding files once |
| [Narrative and cinematics](../../modules/gameplay/narrative-cinematics.md) | S | A camera beat before the final move |
| Editor shell (studio) | v1 | Docking, inspector, content browser, undo/redo, PIE, project templates, agent integration v1 (Run and Launch open the user's harness in a terminal; the studio calls no model) |
| World editor (studio) | v1 | Viewports, gizmos, snapping, surface placement, outliner, prefabs, lighting preview |
| Graph tools (studio) | v1 | Material, animation and visual-script graphs on one framework |
| Collaboration (studio) | v1 | Git + LFS, file locks for binary assets, in-editor change review |
| [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md) | ↑ | Content agents (placement, dressing, lighting suggestions) working through the editor |
| [Engine MCP](../../modules/ai-tooling/engine-mcp.md) | ↑ | Editor automation (spawn, place, edit assets, run PIE) |
| [Verification](../../modules/ai-tooling/verification.md) | ↑ | Golden images per round, a traversal bot that lands each round |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | v1 | PC store packages, install-time PSO cache warm-up |

## Engine call surface

Phase 1 behaviour stays. Phase 2 has not shipped. Of the exit criteria in §7, only determinism is
met.

A P2 game was playable in the repository until October 2026, when it was removed with the studio.
What follows records where the engine stood then; the engine rows it met are still in the engine.

**The game.** It had four rounds on one structure, a GPU-skinned stand-in character with imported
clips, a greybox scene in RON dressed with CC0 meshes and textures, wind and gusts, a crowd on a
navmesh, the HUD, menus and saved progress, a camera beat, splash and dust, work lights, the post
chain and the GPU sky. Its tests landed every round from the start and from each checkpoint, and
matched replays across worker counts. A traversal bot ran headless. Playtest archives carried the
cooked `content.mpak`, the content's licence texts and credits, and the PSO payload the game warmed
on first launch. They were not store builds.

**The studio and the agents.** The studio (now in its own repository) has the world editor v1 and
graph tools v1. Play runs the game as its own program, Standalone or Simulate. A running studio
serves its `editor_*` tools to agents through a file mailbox in `.eucalyptus/studio/`
([engine MCP](../../modules/ai-tooling/engine-mcp.md)). [Verification](../../modules/ai-tooling/verification.md)
has a pre-merge bot gate and a nightly screenshot gate for each round, run by `euc-verify`.

**Rows met.** A row is at its level only when the sentence in the table above is met by the code.
Met here means the engine does what the sentence says, and where the sentence names game content,
the game had it. It does not mean the §6 budgets are measured.

Met (30): asset database (no person approved the game's third-party files, so a release cook of it
refused until one did); asset pipeline; IO and streaming; renderer (the deferred path; there is no
visibility buffer); geometry; materials and shaders; character rendering; lighting and GI; time and
weather; environment rendering; post and upscaling; VFX; physics; animation; audio engine;
navigation; behaviour; input; gameplay framework; scripting; UI runtime; player settings (the RHI
reports no adapter memory, so the probe ranks a GPU by its timed pass, up to High); narrative and
cinematics; editor shell; world editor; graph tools; collaboration; agent orchestration; engine MCP
(agents place and move actors and edit the three graph kinds; other asset edits are not commands
yet); packaging and deployment (the packager writes PC store builds, but no build has been uploaded
to a store: on 2026-10-17 Ollie counted the row met without one).

Not met (1):

- **Verification**: the screenshot gates' goldens were proposed but never approved by a person, so
  the gates failed with "no golden". The bot landed every round.

**Still outside this tree**: the visibility-buffer path, two-pass occlusion, BC6H and ASTC, TAAU
and upscalers, virtual shadow maps, drawing translucent materials, store upload and real code
signing, a nightly CI run, and measured budgets: the baselines in `verify/baselines/` hold no
samples. zstd, OpenUSD and DirectStorage are not dependencies, and their licences are not chosen.
The Miri component is not published for toolchain 1.99.0, so the ECS tests were not run under
Miri. Hard-limit benches stay ignored.

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 3D foundation | Asset import and cook v1, renderer v1 with lit meshes and shadows, physics v1, a character capsule climbing a greybox structure | A greybox course imported from glTF is climbable |
| M2 Vertical slice | The hardest round at final quality: animated character, materials, GI, effects, audio; editor v1 used to build it | The slice meets §6 on PC min and passes a blind feel test (≥ 4/5) |
| M3 Every round | Every round built in the editor; visual scripting for wind and the landing call | A traversal bot lands every round |
| M4 Polish | Menus, saves, the player-settings menu, the feel-spec latency targets on the course | Budgets green for 10 nightly runs; no hitch above 2× budget |
| M5 Ship | PC store release | Exit criteria met |

Where the removed game stood: M1 was not met as written (the greybox was a RON scene, not a glTF
import). M2 was not met: §6 was not measured, and there was no blind feel test. M3's done-when was
met, though the rounds were the RON scene, not built in the editor. M4 and M5 were not met.

## 5. How developers and AI agents build it

**People**: an architect, a designer for the course and for movement feel, and one approver for the
generated course, the animation and the sound. Agents make the models, the clips, the audio and the
dressing.

**Agents**

- *Engine implementers* build renderer, geometry, materials, physics and animation crates from their specs, with perf agents watching budgets on the hardest round.
- *Editor agents* build the editor shell, world editor and graph tools from designer requests filed as tasks in the studio.
- *Content agents* work inside the editor through [engine MCP](../../modules/ai-tooling/engine-mcp.md): dress the course from approved kits, propose lights, generate collision and LODs. Humans approve each batch.
- *Tester agents* write the traversal bot, golden images per camera bookmark, and animation-state coverage for each movement mode.

**Key practice**: designers never wait on programmers for tooling. Every tool request goes to the
task board with an acceptance test written by the designer in plain language.

**Example agent-sized tasks**

- "Add climb as a `CharacterMovement` mode per the feel spec (1.5 m/s, stamina drain, hang on empty); include a replay test on a greybox wall."
- "Implement HZB occlusion culling per [geometry](../../modules/rendering/geometry.md); gate on the culling benchmark."
- "Place the landing target in the world editor, with undo, and a bot test that a steered fall lands on it."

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
| Editor | Opens the project ≤ 10 s; viewport ≥ 60 fps on the hardest round |

## 7. Exit criteria

- [ ] The game released on a PC store, every round.
- [ ] §6 targets met; all v1 module budgets green for 10 nightly runs.
- [ ] Crash-free sessions ≥ 99.5% across closed playtests that return their local reports.
- [ ] The course built in the editor by designers and artists.
- [ ] Content round-trip: import → edit → hot reload → cook → ship works for every asset type used.
- [x] Physics and animation deterministic at fixed tick (replay tests pass across worker counts).
- [ ] P1 and P2 replay suites run in CI.

The determinism box is ticked from `euc_physics/tests/determinism.rs` (0, 1, 2 and 4 workers) and
`euc_animation/tests/ecs.rs` (0, 1, 2 and 4 workers), which pass. The rest are open.

## 8. Risks

| Risk | Mitigation |
|---|---|
| Editor usability falls short for non-programmers | Weekly usability sessions with the course designer; tool requests tracked as tasks on the board |
| Movement feel is subjective and hard for agents | Designer owns tuning via cvars and curves; agents implement the feel-spec modes and tests |
| The landing is unfair | Targets and hazards are measured in the editor; the bot records miss distance |
| PSO compile hitches | Precompile from cook-time PSO lists; install-time warm-up; hitch gate in verification |
| Generated placeholders leak into release | Provenance flags; release validation blocks unapproved generated assets |
