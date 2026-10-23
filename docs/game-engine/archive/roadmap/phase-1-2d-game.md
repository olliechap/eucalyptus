# Phase 1: a small 2D game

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
| Game | A small, finished 2D game, chosen when the phase is built |
| Players | 1, or 2 local on the same screen |
| Platforms | Windows, Linux, macOS |
| Engine goal | Stand up the engine skeleton and prove the full AI agent loop end to end |
| Previous phase | None |
| Next phase | [P2: a 3D traversal game](phase-2-traversal.md) |
| Overview | [Roadmap](README.md) |

## 1. What the phase game must be

The P1 game is a short 2D game a player can finish in one sitting. Which game it is gets decided
when the phase is built; this plan only fixes what it has to exercise so the engine modules below
are used for real:

- **Picture**: 2D, a fixed camera with the whole play area in frame. No scrolling, no third
  dimension, no free camera.
- **Rules as data**: modes, stakes or levels are authored as RON, so agents and designers change
  them without code.
- **A seeded random outcome** that the player sees and that replays bit-identically from its `Rng`
  stream, so replay tests can assert the result instead of faking it.
- **Screens**: title, mode select, play, pause, results, and settings (audio and key rebinding,
  following the P1 rules in [player settings](../../modules/gameplay/player-settings.md):
  perceptual bus sliders, listen-and-conflict rebinding with keyboard and pad stored apart, saved
  on change). Strings use `LocKey` from the first build.
- **Local two-player** on the same screen, if the game has a second role, with no second board.

## 2. Scope

**Out of scope**: 3D, networking, and anything the game does not need to be finished.

**Who makes it**: Agents generate the 2D art, the UI and the sounds. One person approves each batch
before it ships. [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md) tracks each
batch as a task. The [asset pipeline](../../modules/assets/asset-pipeline.md) stub loads the PNG,
WAV and RON, packs the atlas and hot-reloads. The [audio engine](../../modules/audio/audio-engine.md)
plays the buses. The [UI runtime](../../modules/gameplay/ui-runtime.md) draws the screens. Agents
make the files in their own harness; the engine runs no model.

## 3. Engine modules and maturity

| Module | Level | What P1 needs |
|---|---|---|
| [Runtime kernel](../../modules/core/runtime-kernel.md) | v1 | Job system, fixed 120 Hz tick with variable render, `App` builder, plugins, frame pacing |
| [Memory](../../modules/core/memory.md) | v1 | Global allocator, frame arenas, tagged budgets and reports |
| [Math](../../modules/core/math.md) | v1 | 2D/3D vectors, transforms, AABB, `Rng` streams for the game's random outcome |
| [ECS](../../modules/core/ecs.md) | v1 | Full v1 per its Definition of done |
| [Platform](../../modules/core/platform.md) | v1 | Windows/Linux/macOS windows, keyboard, mouse, gamepad, timers, dynamic libraries |
| [Reflection](../../modules/core/reflection.md) | v1 | `Reflect` derive, RON/binary serialisation, cvars, JSON Schema export |
| [Diagnostics](../../modules/core/diagnostics.md) | v1 | Tracing, Tracy, metrics, budget monitors, debug draw, crash capture |
| [Asset pipeline](../../modules/assets/asset-pipeline.md) | S | Load PNG/WAV/RON directly; atlas packing as a build step; file-watch hot reload |
| [IO and streaming](../../modules/assets/io-streaming.md) | S | Synchronous loads at boot through the `Vfs` API |
| [Asset database](../../modules/assets/asset-database.md) | S | `AssetId` assignment and lookup by path |
| [RHI](../../modules/rendering/rhi.md) | v1 | `wgpu` backend, swapchain with low-latency present mode, buffers, textures, pipelines |
| [Renderer](../../modules/rendering/renderer.md) | S | Render graph with sprite, text and post passes; 2D camera |
| [Materials and shaders](../../modules/rendering/materials-shaders.md) | S | WGSL sprite shaders, shader hot reload |
| [Post and upscaling](../../modules/rendering/post-upscaling.md) | S | A simple glow on highlighted sprites |
| [VFX](../../modules/rendering/vfx.md) | S | CPU-simulated 2D particles |
| [Physics](../../modules/simulation/physics.md) | S | Planar motion and collisions through the `SceneQuery` API |
| [Audio engine](../../modules/audio/audio-engine.md) | v1 | Mixer, buses, effects and music, volume settings |
| [Input](../../modules/gameplay/input.md) | v1 | Actions, contexts, rebinding, input recording and replay |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | S | Game mode, score or currency, a saved result |
| [Scripting](../../modules/gameplay/scripting.md) | S | Rust hot reload of the game crate with ECS state preserved |
| [UI runtime](../../modules/gameplay/ui-runtime.md) | S | Text, buttons, simple layout, controller navigation |
| Editor shell (studio) | S | Launcher, output log, entity inspector, cvar panel, agent integration (Run and Launch open the user's harness in a terminal; the studio calls no model), PIE |
| Collaboration (studio) | S | Git integration for change review |
| [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md) | v1 | Task board, plans, approval gates, git-worktree workspaces, provenance |
| [Engine MCP](../../modules/ai-tooling/engine-mcp.md) | v1 | Headless sessions, `ecs.*`, `render.capture_frame`, `input.replay`, metrics; module catalogue, spec and symbol search (`euc_knowledge`) |
| [Verification](../../modules/ai-tooling/verification.md) | v1 | Unit/property test harness, perf gates, golden frames, replay-based gameplay tests |
| [Build system](../../modules/build-ops/build-system.md) | v1 | Workspace, `xtask`, CI, `cargo-deny`, layer checks |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | S | Desktop archives with signed binaries |
| [Telemetry and live ops](../../modules/build-ops/telemetry-liveops.md) | S | Reads the local crash report diagnostics writes, with symbols; no upload |

Modules not listed are not needed in P1.

## Engine call surface

A game plugin can call the rows above from `engine/`. These need a game, so they are not met in the
engine alone:

- **Packaging.** `euc_package` builds signed desktop archives for all three OSes (see
  [packaging and deployment](../../modules/build-ops/packaging-deployment.md)). No P1 game was
  written; the phase 1 and 2 games were removed from the repository in October 2026.
- **Telemetry crash-rate.** `euc_telemetry` reads diagnostics' crash reports, uploads them to a
  local ingest and computes the crash-free figure; no real service receives them yet.
- **Player-ship.** There is no release channel.

ECS archetypes, sparse sets, schedules, snapshots, and the system graph are callable. Diagnostics
links the Tracy client behind `ProfilerHooks` and writes `trace.json`. Scripting can swap a
gameplay cdylib and keep an ECS snapshot. The Miri component is not published for toolchain
1.99.0, so it was not run. The ECS hard-limit benches stay ignored. zstd, OpenUSD, and
DirectStorage are not dependencies, and their licences are not chosen.

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 Skeleton | Workspace, `xtask`, CI, layer checks; kernel, memory, math, ECS v1 (wrapped), platform window, `wgpu` clear-screen; agent loop wired (task board, worktree, gates) | A task planned by a harness agent ("draw a sprite that follows the pointer") is implemented, gated and merged by agents |
| M2 Playable core | Sprite renderer, input actions, the core rule, audio, the first mode playable; replay recording | A recorded replay of the first mode reproduces bit-identically in CI |
| M3 Every mode | The remaining modes, menus, settings, local two-player, hot reload | A scripted bot and a human can play every mode; budget gates green |
| M4 Editor and tools | Editor shell S (inspector, log, cvars, agent Run and Launch, PIE), golden-frame tests, crash reports | A designer tweaks a rule value live, files a task to add a cvar and presses Run; the harness agent's change ships through the gates |
| M5 Ship | Packaged builds for three OSs | Exit criteria (§7) met |

## 5. How developers and AI agents build it

**People**: an engine architect (owns APIs and protected areas), a designer (owns the feel of the
game), and one approver for the pictures and the sound. Agents make the art, the UI and the audio.

**Agents** (sessions in each developer's own harness, working tasks from the board; the engine runs
none of them)

- *Planner* turns this doc into milestone task graphs.
- *Implementers* each own one crate per task, working from the crate's spec and its dependencies' APIs.
- *Tester* writes property tests and replay tests for the game's rules and its random outcome.
- *Reviewer* checks diffs against specs and the invariants listed in each module doc.
- *Perf agent* watches budget dashboards and files regressions.

**Task streams** (parallel)

1. Foundation crates (kernel, memory, math, ECS, reflection, diagnostics, platform).
2. Output (RHI, renderer S, materials S, post S, audio).
3. Game (in the game's own repository, as a plugin crate).
4. Tooling (task board, MCP, verification, build, editor shell S).

**Example agent-sized tasks**

- "Implement `Rng` with stream splitting per [math](../../modules/core/math.md); add property tests for distribution and determinism across platforms."
- "Add a rule as data plus one system; write a replay test that the rule's outcome matches the `Rng` stream."
- "Expose `render.capture_frame` through [engine MCP](../../modules/ai-tooling/engine-mcp.md) with a golden test on the first mode."

**Process rules for P1**: humans write no engine code unless an agent is stuck for more than three
attempts on a task; every such case becomes a note in the crate's spec so agents do better next time.

## 6. Performance targets

| Metric | Target |
|---|---|
| Frame rate | 120 fps on the reference laptop (integrated GPU), 240+ fps on PC min |
| Input-to-photon latency | ≤ 30 ms at 120 Hz |
| Simulation tick | 120 Hz fixed, ≤ 0.5 ms per tick |
| CPU frame (render submission) | ≤ 1 ms |
| Memory | ≤ 256 MB |
| Boot to title | ≤ 2 s |
| Hot reload | Code ≤ 2 s, sprites/sounds ≤ 0.5 s |
| Determinism | Replays bit-identical across worker counts on the same platform |

## 7. Exit criteria

- [ ] The game shipped to players (closed or public) on three desktop OSs.
- [ ] All targets in §6 met; P1 module budgets green for 10 nightly runs.
- [ ] Crash-free sessions ≥ 99.5% across closed playtests that return their local reports.
- [ ] ECS, kernel, platform, RHI, input, audio and reflection at v1 per their Definitions of done.
- [ ] ≥ 80% of merged changes produced end to end by agents; every human code edit logged with a reason.
- [ ] A rule tweak can go from a task filed in the studio, run by a harness through Run, to a shipped patch with no human code edits.
- [ ] Replays of every mode run in CI for all later phases.

## 8. Risks

| Risk | Mitigation |
|---|---|
| Agent loop immature; agents thrash on foundational crates | Start with the most specified crates (ECS, math); keep tasks small; keep engine MCP spec search working from day one |
| Over-engineering the stub modules | Stubs implement only what the game needs, behind the final public API from the module docs |
| Wrapped ECS leaks third-party types | `xtask check-deps` forbids imports outside `euc_ecs` (see [ECS](../../modules/core/ecs.md) risks) |
| Latency targets hard to measure | Build the latency measurement rig in M2, not at the end |
| The random outcome is faked instead of simulated | Replay tests assert the outcome from the same `Rng` stream the player saw |
