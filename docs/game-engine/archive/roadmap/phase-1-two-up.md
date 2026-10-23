# Phase 1: *Two-Up* (Ange Kovac's ring)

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
| Game | *Two-Up*, Ange Kovac's ring in Neon Dirt: two pennies, one kip, heads or tails |
| Players | 1, or 2 local (spinner and a punter on the same ring) |
| Platforms | Windows, Linux, macOS |
| Engine goal | Stand up the engine skeleton and prove the full AI agent loop end to end |
| Previous phase | None |
| Next phase | [P2 *Sky Pool Drop*](phase-2-sky-pool.md) |
| Overview | [Roadmap](README.md) |

## 1. Why this slice

*Two-Up* is a finished night at Ange Kovac's ring. You can lose the pot, get barred, or walk out ahead, and you do not need the city, the crane or the story to do it. In the full game the ring opens in *Conti Jobs*, in Neon Dirt, and spinning the kip comes after *Lucky Patrons*. This phase is that night on its own.

**Picture**: 2D. A fixed side-on camera, the whole ring in frame. You see the kip, the two pennies leave it, and the coins above the spinner's head. Nothing scrolls. There is no third dimension and no free camera.

## 2. Game design and scope

**Look and feel**: Night, inside the ground floor at Neon Dirt, where the casinos are already open and the towers above are bare concrete. Neon and pokie glow against red dirt and unfinished slab. The kip is a flat wooden paddle. The crowd is loud and close. Ange calls the toss. A casino PA drifts over the plywood. The screen is the ring and the coins; the call is the loudest thing on it.

**The session**: One night. You start on the open ring with a stake, call heads or tails, put the money down, and watch the toss. Two heads, heads win. Two tails, tails win. One of each, throw again. A wobbly toss is a no-spin and pays nobody. If you are still holding money you step in as spinner, then into Ange's Sunday high ring, where the ring bets heavier against you. Once a night on that ring you can bring in the double-header. Get caught and you are barred for a week. The night ends when you are broke, barred, or you take the pot and leave. You come back to beat Sunday, and to land the double-header without Ange seeing it. A second local player is the punter on the other side of your call.

**Content**, as the wiki defines the ring:

- Three rings, authored as data: the open ring (small stakes, every night), spinning (the ring bets heavier against the spinner; a wobbly toss is a no-spin), and Ange's Sunday high ring.
- The kip, a flat wooden paddle, with two pennies. The spinner holds it.
- Ange's double-header, once a night on the high ring: call heads and mean it. Get caught and the ring bars you for a week.
- Screens: title, ring select, the toss, pause, the pot, settings (audio, key rebinding). The crate for later menus is not linked. Those two pages follow the P1 rules in [player settings](../../modules/gameplay/player-settings.md): perceptual bus sliders, listen-and-conflict rebinding with keyboard and pad stored apart, saved on change.
- Local two-player is the ring as it already works: one player spins, the other bets the other side. There is no second board.

**Out of scope**: the rest of Neon Dirt, *Lucky Patrons*, casinos (keno, roulette, blackjack, craps, pokies), Dot's book, the pubs, 3D, networking, and any activity that is not this ring. Strings use `LocKey` from the first build.

**Who makes it**: Agents generate the 2D art (the ring, the kip, the pennies, Ange, the crowd), the UI, and the sounds (the toss, the call, the PA bed). One person approves each batch before it ships: the look of the ring and whether the toss reads. There is no art department. [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md) tracks each batch as a task. The [asset pipeline](../../modules/assets/asset-pipeline.md) stub loads the PNG, WAV and RON, packs the atlas and hot-reloads. The [audio engine](../../modules/audio/audio-engine.md) plays the buses. The [UI runtime](../../modules/gameplay/ui-runtime.md) draws the screens. Agents make the files in their own harness; the engine runs no model. The files are agent-made source, approved by a person on the task board, then cooked by the stub.

## 3. Engine modules and maturity

| Module | Level | What P1 needs |
|---|---|---|
| [Runtime kernel](../../modules/core/runtime-kernel.md) | v1 | Job system, fixed 120 Hz tick with variable render, `App` builder, plugins, frame pacing |
| [Memory](../../modules/core/memory.md) | v1 | Global allocator, frame arenas, tagged budgets and reports |
| [Math](../../modules/core/math.md) | v1 | 2D/3D vectors, transforms, AABB, `Rng` streams for the toss |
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
| [Post and upscaling](../../modules/rendering/post-upscaling.md) | S | A simple glow on the coins and the ring lights |
| [VFX](../../modules/rendering/vfx.md) | S | CPU-simulated 2D particles (coin glint) |
| [Physics](../../modules/simulation/physics.md) | S | Planar motion of the two pennies through the `SceneQuery` API |
| [Audio engine](../../modules/audio/audio-engine.md) | v1 | Mixer, buses, the toss, the call, the crowd, volume settings |
| [Input](../../modules/gameplay/input.md) | v1 | Actions, contexts, rebinding, input recording and replay |
| [Gameplay framework](../../modules/gameplay/gameplay-framework.md) | S | Game mode, the pot, a saved night's take |
| [Scripting](../../modules/gameplay/scripting.md) | S | Rust hot reload of the game crate with ECS state preserved |
| [UI runtime](../../modules/gameplay/ui-runtime.md) | S | Text, buttons, simple layout, controller navigation |
| Editor shell | S | Launcher, output log, entity inspector, cvar panel, agent integration (Run and Launch open the user's harness in a terminal; the studio calls no model), PIE |
| Collaboration | S | Git integration for change review |
| [Agent orchestration](../../modules/ai-tooling/agent-orchestration.md) | v1 | Task board, plans, approval gates, git-worktree workspaces, provenance |
| [Engine MCP](../../modules/ai-tooling/engine-mcp.md) | v1 | Headless sessions, `ecs.*`, `render.capture_frame`, `input.replay`, metrics; module catalogue, spec and symbol search (`euc_knowledge`) |
| [Verification](../../modules/ai-tooling/verification.md) | v1 | Unit/property test harness, perf gates, golden frames, replay-based gameplay tests |
| [Build system](../../modules/build-ops/build-system.md) | v1 | Workspace, `xtask`, CI, `cargo-deny`, layer checks |
| [Packaging and deployment](../../modules/build-ops/packaging-deployment.md) | S | Desktop archives with signed binaries |
| [Telemetry and live ops](../../modules/build-ops/telemetry-liveops.md) | S | Reads the local crash report diagnostics writes, with symbols; no upload |

## Engine call surface

A game plugin can call the rows above from `engine/`. The studio module map shows that status. These rows are not in the tree, because they need the game:

- **Packaging.** `euc_package` builds signed desktop archives for all three OSes (see [packaging and deployment](../../modules/build-ops/packaging-deployment.md)). Two-Up was never written; the phase 1 and 2 games were removed in October 2026.
- **Telemetry crash-rate.** `euc_telemetry` reads diagnostics' crash reports, uploads them to a local ingest and computes the crash-free figure; no real service receives them yet.
- **Player-ship.** There is no release channel.

ECS archetypes, sparse sets, schedules, snapshots, and the system graph are callable. Diagnostics links the Tracy client behind `ProfilerHooks` and writes `trace.json`. Scripting can swap a gameplay cdylib and keep an ECS snapshot. The studio project section shows the launcher, inspector, cvars, PIE, and that graph. The Miri component is not published for toolchain 1.99.0, so it was not run. The ECS hard-limit benches stay ignored. zstd, OpenUSD, and DirectStorage are not dependencies, and their licences are not chosen.

Modules not listed are not needed in P1.

## 4. Milestones

| Milestone | Deliverables | Done when |
|---|---|---|
| M1 Skeleton | Workspace, `xtask`, CI, layer checks; kernel, memory, math, ECS v1 (wrapped), platform window, `wgpu` clear-screen; agent loop wired (task board, worktree, gates) | A task planned by a harness agent ("draw a coin that follows the pointer") is implemented, gated and merged by agents |
| M2 Playable ring | Sprite renderer, input actions, the toss, audio, the open ring playable; replay recording | A recorded replay of the open ring reproduces bit-identically in CI |
| M3 Three rings | Spinning, the Sunday high ring, the double-header, the bar, menus, settings, local spinner-and-punter, hot reload | A scripted bot and a human can play all three rings; budget gates green |
| M4 Editor and tools | Editor shell S (inspector, log, cvars, agent Run and Launch, PIE), golden-frame tests, crash reports | A designer tweaks stake values live, files a task to add a cvar for the no-spin and presses Run; the harness agent's change ships through the gates |
| M5 Ship | Packaged builds for three OSs | Exit criteria (§7) met |

## 5. How developers and AI agents build it

**People**: an engine architect (owns APIs and protected areas), a designer (owns the feel of the toss), and one approver for the pictures and the sound. Agents make the art, the UI and the audio. The approver accepts or rejects a batch. Nobody is staffed to draw the ring by hand.

**Agents** (sessions in each developer's own harness, working tasks from the board; the engine runs none of them)

- *Planner* turns this doc into milestone task graphs.
- *Implementers* each own one crate per task, working from the crate's spec and its dependencies' APIs.
- *Tester* writes property tests and replay tests for heads, tails, odds and the no-spin.
- *Reviewer* checks diffs against specs and the invariants listed in each module doc.
- *Perf agent* watches budget dashboards and files regressions.

**Task streams** (parallel)

1. Foundation crates (kernel, memory, math, ECS, reflection, diagnostics, platform).
2. Output (RHI, renderer S, materials S, post S, audio).
3. Game (`games/two-up/`: the three rings, the kip, the pot, UI).
4. Tooling (task board, MCP, verification, build, editor shell S).

**Example agent-sized tasks**

- "Implement `Rng` with stream splitting per [math](../../modules/core/math.md); add property tests for distribution and determinism across platforms."
- "Add the no-spin rule as data plus one system; write a replay test that a wobbly toss throws again and pays nobody."
- "Expose `render.capture_frame` through [engine MCP](../../modules/ai-tooling/engine-mcp.md) with a golden test on the open ring."

**Process rules for P1**: humans write no engine code unless an agent is stuck for more than three attempts on a task; every such case becomes a note in the crate's spec so agents do better next time.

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

- [ ] The ring shipped to players (closed or public) on three desktop OSs.
- [ ] All targets in §6 met; P1 module budgets green for 10 nightly runs.
- [ ] Crash-free sessions ≥ 99.5% across closed playtests that return their local reports.
- [ ] ECS, kernel, platform, RHI, input, audio and reflection at v1 per their Definitions of done.
- [ ] ≥ 80% of merged changes produced end to end by agents; every human code edit logged with a reason.
- [ ] A ring-rule tweak can go from a task filed in the studio, run by a harness through Run, to a shipped patch with no human code edits.
- [ ] Replays of all three rings run in CI for all later phases.

## 8. Risks

| Risk | Mitigation |
|---|---|
| Agent loop immature; agents thrash on foundational crates | Start with the most specified crates (ECS, math); keep tasks small; keep engine MCP spec search working from day one |
| Over-engineering the stub modules | Stubs implement only what the ring needs, behind the final public API from the module docs |
| Wrapped ECS leaks third-party types | `xtask check-deps` forbids imports outside `euc_ecs` (see [ECS](../../modules/core/ecs.md) risks) |
| Latency targets hard to measure | Build the latency measurement rig in M2, not at the end |
| The toss is faked instead of simulated | Replay tests assert heads, tails and odds from the same `Rng` stream the player saw |
