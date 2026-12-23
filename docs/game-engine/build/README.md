# Build specs: work packages for every module

| | |
|---|---|
| Created | 2026-10-22 |
| Author | Claude Code |
| Status | Draft. The milestone order follows option C of the [direction review](#milestones), which Ollie chose on 2026-10-22 |
| Checked against | `main` at `7ae8947` (2026-10-21) |

The module specs in [`../modules/`](../modules/) say **what** each module is and **why**: purpose, design,
API sketch, budgets, levels. The build specs in this folder say **what to do next, in what order, and
how to know it is done**. Each one breaks its module's remaining work into numbered work packages
(WPs) small enough for one agent session and one pull request, written so a cheaper model can
implement a WP from the build spec plus the sections of the module spec it points to, and so Claude
can review the result against a fixed checklist.

The design spec stays the source of truth for design. A build spec never contradicts it; when a WP
needs a design change, the WP says so and the change goes into the module spec first (by a person or
in a reviewed PR), not silently into code.

## Contents

1. [How to use a build spec](#how-to-use-a-build-spec)
2. [Milestones](#milestones)
3. [Work package format](#work-package-format)
4. [Rules for every work package](#rules-for-every-work-package)
5. [Handing a WP to a model](#handing-a-wp-to-a-model)
6. [Reviewing a WP](#reviewing-a-wp)
7. [Index](#index)

## How to use a build spec

1. **Pick a WP.** Any WP whose status is `todo` and whose every `Depends on` WP is `done`, or, for
   agents, merged to main at `review` and not reopened (`cargo run -p xtask -- plan --ready
   --allow-review`). A WP built on a dependency that is not `done` lists it under "Provisional
   dependencies" in its PR and as `Provisional on:` in its `Built` paragraph, carries forward any
   person-only check the dependency still has, and is marked `done` only after every dependency
   is `done`. If a dependency is reopened, it stops counting, and the work that relied on it is
   rechecked against the fix. Within a milestone, lower numbers first unless the dependencies say
   otherwise. `cargo run -p xtask -- plan --ready` lists the WPs whose dependencies are all `done`.

   This is an interim rule from the ruling in `reviews/p3b-review-deps-decision.md` (AGENT-15),
   which Ollie confirmed on 2026-10-29.

   A person-only check (a run on a person's hardware, a manual check, a protected-area, golden or
   threshold approval) is written in the WP's `Still open:` list as a bullet starting `Person
   check:`. That is what `xtask plan` flags. `cargo run -p xtask -- plan --accept-order` lists the
   `review` WPs in the order to mark them `done`, starting with those that unblock the most work,
   and holds back any whose dependency was reopened.
2. **Hand it over.** Give the implementing model the prompt in [Handing a WP to a model](#handing-a-wp-to-a-model),
   or file it as a board task with that prompt as its brief: `cargo run -p xtask -- plan --file <ID>`
   (with `--allow-review` for a WP on provisional dependencies).
   It works on a branch named `wp/<id>-<slug>` (for example `wp/ECS-03-typed-queries`), sets the WP's
   status to `doing` in its first commit, and to `review` in its last.
3. **Check locally.** GitHub Actions is off for this repository, so every WP is verified on a
   person's or agent's machine with the commands under its **Done when**, ending with
   `cargo run -p xtask -- ci --affected`.
4. **Review.** Claude reviews the PR with the WP's **Review** list and the
   [standard review](#reviewing-a-wp). Findings go back to the implementer on the PR.
5. **Merge.** A person merges and sets the status to `done` (AGENTS.md: a person marks work done).

Later milestones are written as **outline WPs**: a title, a scope paragraph, a size and the spec
sections to read. Before a milestone starts, Claude expands its outline WPs into full ones against
the code as it stands then. Writing them in full now would describe code that does not exist yet.

## Milestones

The milestone order is the one decision the [direction review](https://claude.ai/artifact/46rmD2tsjRfppoQ9mhyePU)
left to Ollie, who chose option C on 2026-10-22: a single-player 3D slice first, then networking on
that same slice, then the streaming world.

| Milestone | Name | What it proves | Roadmap phase | Gate |
|---|---|---|---|---|
| **M0** | Guardrails | Sim and server crates build without window, GPU or audio code; sim code is deterministic by lint; a headless world runs 10,000 ticks; the checks run in `xtask ci` | new (from RFC-002 P0) | `cargo run -p xtask -- ci` green with the new checks |
| **M1** | Finish v1 | The P1 and P2 debts that later milestones build on are paid: typed queries and parallel systems, the reflection derive, deterministic kernel mode, crash handling, the stale docs | P1–P2 debts in `progress.md` | Every M1 WP `done`; `progress.md` debts updated |
| **P3a** | Single-player 3D slice | A third-person 3D action game with a melee or ranged weapon, damage, bots that navigate and fight, characters at v1, impacts and tracers, played alone | P3 ([plan](../archive/roadmap/phase-3-action-slice.md#p3a-and-p3b)), offline | The phase game is playable start to end with bots; determinism double-run passes on a 60 s recording |
| **P3c** | 2D games | A top-down 2D game builds in its own repository without the 3D stack or libopus, collides, paths and moves on a cell grid, and draws rotated, shadowed and lit pixel art on the canvas; `2d_top_down` is a real starter | new (2D engine recommendations, 2026-10-30) | Every P3c WP `done`; the `2d_top_down` starter repository's checks (`cargo test`, clippy, `--shot` on lavapipe, `cargo tree -e normal,dev` free of the world crates and Opus) pass at the engine commit `new-game.ron` names; `xtask starter-check 2d_top_down` passes at the gate commit; and its sim tests pass without a GPU |
| **P3b** | Multiplayer on the slice | The same game with 2 to 16 players over real UDP: replication, prediction and lag compensation, server validation, private sessions, multi-client Play, net soak | P3 ([plan](../archive/roadmap/phase-3-action-slice.md#p3a-and-p3b)), networked | Roadmap P3b → P4 gate (16 clients, 100 ms RTT, 1% loss) |
| **P4** | Streaming world and vehicles | World partition, terrain, procedural generation v1, time and weather, vehicles, the lane graph | P4 | Roadmap P4 → P5 gate |
| **P4m** | Phase 4 multiplayer | The follow-ups that review and the done sweeps filed against P3b and that neither block a P3b package nor fix a real security or correctness bug: hardening, budgets, test and tool gaps, small netcode, kernel, scripting and animation fixes. P4 stays on non-multiplayer work | P4 (beside it) | Every P4m WP `done` |
| **P4w** | Web play | Games built on the engine play in Chrome from a static web host: 2D games first, then the 3D slice on WebGPU, then online play through a WebTransport gateway ([plan](../web-play.md)) | P4 (beside it) | The `2d_top_down` starter and the P3a phase game play in desktop Chrome from `xtask web`'s folder, with the browser smoke in `xtask ci`; a browser client joins a dedicated-server session beside native clients (VER-34) |
| **P5** | Single-player open city | Population, behaviour v2, narrative v2, character rendering v2, destruction, GI v2 | P5 | Roadmap P5 → P6 gate |
| **P6** | Sessions at scale | 150 participants, 128 Hz small sessions, anti-cheat v2, online services at fleet scale, live ops | P6 | Roadmap P6 → P7 gate |
| **P7** | Persistent online | Every module at v3, server meshing, persistence | P7 | Roadmap P7 → ship |

The **P3c** milestone (2D games) is not on P3b's gate, and nothing in P3b waits on it. It holds the
engine work a 2D game in its own repository asked for on 2026-10-30 (decision record:
`reviews/2d-engine-recommendations-decision.md` on the project mount). Ollie chose on 2026-10-30 to
do it before P3b finishes, so it sits before P3b in `xtask plan`'s order and `plan --ready` lists
its work first.

The **P4m** milestone (Phase 4 multiplayer) was opened on 2026-11-22 by Ollie's follow-up policy: a
follow-up filed against P3b stays in P3b only if it blocks a P3b package from working correctly or
is a real security or correctness bug; every other one goes to P4m, never to P4, which stays on
non-multiplayer work. P4m sits after P4 in `xtask plan`'s order, so nothing in P3b or P4 may depend
on a P4m package. Its packages keep their full text and are not outline WPs.

The **P4w** milestone (web play) was opened on 2026-11-27 at Ollie's request, to run beside P4 and
P4m: games built on the engine should be playable in Chrome. It builds on PLAT-24's browser build
of the 2D client and goes in three steps, 2D single-player, then 3D single-player on WebGPU, then
online play; [`web-play.md`](../web-play.md) is the plan and says why. P4w sits after P4m in
`xtask plan`'s order, so its packages may depend on P4 and P4m work but nothing earlier depends on
them.

Under option A (roadmap as written), P3a and P3b merge into one P3. Under option B (RFC-002 as
written), P3b and the networking parts of P4 to P6 move after P5. Only the order changes; the WPs
stay the same.

The phase games (P3a onward) are game work in their own repositories, not engine modules, and have
no build spec here. Each phase game is generic: its roadmap plan says what it must exercise, and
the game itself is chosen when the phase is built (Ollie, 2026-10-23).

### What lives elsewhere

The studio and the games moved out of this repository in October 2026 (the branch
`archive/studio-and-games` keeps the last tree that held them):

- **The studio** (`eucalyptus-studio`): the editor shell, world editor, graph tools and collaboration
  modules, with their specs and build specs (the `SHELL`, `WED`, `GRAPH` and `COLLAB` work packages).
  Engine WPs that name a studio WP say so in their text instead of under **Depends on**.
- **Games**: each in its own repository. The tilemap, voxel, chip audio, grid movement and dialogue
  work was first built for a 2D game that is no longer being developed, so no engine WP waits on a
  game: each proves its change with engine tests.

## Work package format

Every WP starts with a heading and one metadata row, which `xtask plan` reads:

```markdown
### ECS-03 Typed queries and system parameters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | ECS-02, MEM-03 | todo |
```

- **Id**: the module's prefix (table below) and a two-digit number, unique and never reused. New WPs
  take the next free number; order within a milestone is by dependency, not by number.
- **Milestone**: `M0`, `M1`, `P3a`, `P3c`, `P3b`, `P4`, `P4m`, `P4w`, `P5`, `P6` or `P7`.
- **Size**: agent-days, including fixes after review. `XS` = 0.5, `S` = 1, `M` = 2, `L` = 4,
  `XL` = 8. An `XL` WP should be split before it starts.
- **Depends on**: WP ids, comma-separated, or `—`. Cross-module dependencies are normal.
- **Status**: `todo`, `doing`, `review`, `done`, or `blocked: <reason>`. A WP that needs a person's
  decision first is `blocked: decision` and says which.

A full WP then has these parts, in this order:

| Part | What it holds |
|---|---|
| **Goal** | One or two sentences: the capability that exists afterwards |
| **Read first** | Module spec sections and code files to read before starting |
| **Change** | The files to add or modify |
| **API** | The public signatures to add or change, as Rust. Names here are binding; private code is the implementer's choice |
| **Steps** | The order to build it in, with the decisions already made |
| **Tests** | Named tests and what each asserts. Tests are part of the WP, not a follow-up |
| **Settings** | Rows to add to or change in the module's `.settings.ron`, or "none" |
| **Done when** | Commands that must pass and facts a reviewer can check |
| **Review** | What Claude checks beyond the standard review |

Outline WPs have only **Scope** and **Spec**.

## Rules for every work package

These hold for every WP whether or not it repeats them. Put them in every prompt.

1. **Stay in scope.** Change only what the WP names. Anything else found on the way becomes a note in
   the PR description, not a change.
2. **Engine stays generic.** No game's names, rules or content in an `euc_*` crate. A game records an
   engine change it needs in its `docs/engine-improvements.md`.
3. **No game content in the engine.** No game's text, graphics, maps, music or tables, not even in
   tests; tests generate what they need. A game built from third-party data has its players make a
   data pack from their own copy; that content never enters any repository.
4. **Layers.** A crate depends only on lower layers, or on a same-layer peer listed in `peers` in
   `engine/layers.ron` with both module specs naming the edge. A new crate gets a row in its
   `layers` and in `engine/Cargo.toml`.
5. **Settings.** A new setting goes in the module's `<module>.settings.ron` beside its spec, never in a
   page or a constant of its own. It gets `live: true` only in the WP that makes the engine read it.
   `cargo run -p xtask -- check-settings` must pass.
6. **Licences.** New third-party crates need an allowed licence (README §7.2), one wrapping crate, and
   a `[workspace.dependencies]` entry. zstd is decided (BSD-3-Clause): use it only through
   `euc_compress`. Opus is decided (BSD-3-Clause): use it only through `euc_audio_codec`.
   TLS, protobuf and SDL3 are decided (reviews/p3b-crates-tran04-decision.md): use each only through the
   crate AGENTS.md names, and never link `tokio` into a client or server crate.
   MPL-2.0 crates are allowed; `symphonia` only in the asset pipeline's importers. OpenUSD and
   DirectStorage are undecided: do not add them.
7. **Determinism in sim code.** No `std::time::Instant`/`SystemTime`, `thread_rng`, or iteration over a
   `HashMap`/`HashSet` where order changes a result, in code that runs on the fixed tick. Use
   `euc_kernel` time, seeded `euc_math` RNG streams and `BTreeMap` or sorted keys.
8. **No `unsafe`** outside the crates README §7.3 allows. Where allowed, every block has a
   `// SAFETY:` comment and a test that exercises it.
9. **No secrets**, tokens or keys, not even test ones that look real.
10. **Docs move with code.** When a WP changes what a module has built, update the module spec's
    **Implementation status** and the module's row in `progress.md` in the same PR. Do not mark an
    Open section of any doc Decided.
11. **Tests are deterministic.** No sleeps, no wall-clock thresholds in unit tests, no network beyond
    loopback. Perf checks go through `euc_verify` budgets, not `assert!(elapsed < …)`.
12. **Agent surfaces live with their module.** A module's `<ns>_*` tools live in its own crate behind
    a `tools` feature, over an optional dependency on `euc_agent_surface` without `host`.
    `euc_engine_mcp` registers them and hosts only cross-module tools (`engine_*`, `session_*`,
    `tasks_*`, `games_*`, the studio and `probe`). A new surface never goes into `euc_engine_mcp`.
13. **Local checks.** `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, the
    WP's tests, and finally `cargo run -p xtask -- ci --affected` from `engine/`.

## Handing a WP to a model

Paste this, with the id filled in:

```text
You are implementing work package <ID> in the Eucalyptus engine repository.

Read, in this order:
1. AGENTS.md and docs/game-engine/build/README.md ("Rules for every work package").
2. The build spec docs/game-engine/build/<group>/<module>.md: the "Where the code stands" section
   and work package <ID> in full.
3. Every file and spec section listed under <ID>'s "Read first".

Then:
- Create branch wp/<ID>-<short-slug> from main. In your first commit set <ID>'s Status to `doing`.
- Implement exactly what <ID> describes. The API names in the WP are binding.
- Write every test listed under Tests, plus any you need. Do not weaken an existing test.
- Run every command under "Done when", from engine/, and fix what fails. Last, run
  `cargo run -p xtask -- ci --affected`.
- Update the module spec's Implementation status and progress.md if the WP says so.
- Set <ID>'s Status to `review` and open a pull request titled "<ID> <title>". In its description,
  list what you built, the commands you ran with their results, anything you could not do, and
  anything outside scope you noticed.
Stop and ask instead of guessing if the WP contradicts the code or the module spec.
```

## Reviewing a WP

Claude reviews every WP PR with this list plus the WP's own **Review** items, and replies on the PR
with findings ranked by severity.

1. **Scope.** The diff does what the WP says and nothing else. Unrelated refactors are sent back.
2. **API.** Public names and signatures match the WP's **API** block. Anything extra public is
   justified or made private.
3. **Tests.** Every listed test exists, asserts what the WP says, and would fail without the change.
   Run them.
4. **Checks.** `cargo run -p xtask -- ci --affected` passes on the reviewer's machine, not only the
   implementer's.
5. **Rules.** The thirteen rules above, especially layers, settings, determinism and licences.
6. **Docs.** Implementation status, `progress.md` and the WP status are updated; nothing claims more
   than the code does.
7. **Hidden cost.** No allocation added to a per-tick or per-frame hot path the module spec marks
   allocation-free; no new dependency that pulls `wgpu`, `winit`, `cpal` or `gilrs` into a sim or
   server crate (`cargo run -p xtask -- check-server` after M0).
8. **Budgets.** A WP that adds, edits, renames or removes a row in a module's performance budget
   table commits the matching baseline change in the same change (`cargo run -p xtask -- budgets-sync --write`), so
   `budgets-sync --check` passes; `verify/baselines` is a protected path a person approves.

## Index

Prefixes, build specs and WP counts. `cargo run -p xtask -- plan` prints the live counts by status.

| Group | Module | Build spec | Prefix |
|---|---|---|---|
| Core | Runtime kernel | [core/runtime-kernel.md](core/runtime-kernel.md) | `KERN` |
| | Memory | [core/memory.md](core/memory.md) | `MEM` |
| | Math | [core/math.md](core/math.md) | `MATH` |
| | ECS | [core/ecs.md](core/ecs.md) | `ECS` |
| | Platform | [core/platform.md](core/platform.md) | `PLAT` |
| | Reflection | [core/reflection.md](core/reflection.md) | `REFL` |
| | Diagnostics | [core/diagnostics.md](core/diagnostics.md) | `DIAG` |
| Assets | Asset pipeline | [assets/asset-pipeline.md](assets/asset-pipeline.md) | `APIPE` |
| | IO and streaming | [assets/io-streaming.md](assets/io-streaming.md) | `IO` |
| | Asset database | [assets/asset-database.md](assets/asset-database.md) | `ADB` |
| World | World partition | [world/world-partition.md](world/world-partition.md) | `WPART` |
| | Terrain and foliage | [world/terrain-foliage.md](world/terrain-foliage.md) | `TERR` |
| | Procedural generation | [world/procedural-generation.md](world/procedural-generation.md) | `PROC` |
| | Time and weather | [world/time-weather.md](world/time-weather.md) | `WTHR` |
| | Tilemaps | [world/tilemap.md](world/tilemap.md) | `TILE` |
| Rendering | RHI | [rendering/rhi.md](rendering/rhi.md) | `RHI` |
| | Renderer | [rendering/renderer.md](rendering/renderer.md) | `REND` |
| | Geometry | [rendering/geometry.md](rendering/geometry.md) | `GEOM` |
| | Materials and shaders | [rendering/materials-shaders.md](rendering/materials-shaders.md) | `MAT` |
| | Character rendering | [rendering/character-rendering.md](rendering/character-rendering.md) | `CHAR` |
| | Lighting and GI | [rendering/lighting-gi.md](rendering/lighting-gi.md) | `LGT` |
| | Environment rendering | [rendering/environment.md](rendering/environment.md) | `ENV` |
| | Post and upscaling | [rendering/post-upscaling.md](rendering/post-upscaling.md) | `POST` |
| | VFX | [rendering/vfx.md](rendering/vfx.md) | `VFX` |
| | Voxel meshes | [rendering/voxel.md](rendering/voxel.md) | `VOX` |
| | Isometric pixel rendering | [rendering/iso.md](rendering/iso.md) | `ISO` |
| Simulation | Physics | [simulation/physics.md](simulation/physics.md) | `PHYS` |
| | Vehicles | [simulation/vehicles.md](simulation/vehicles.md) | `VEH` |
| | Destruction | [simulation/destruction.md](simulation/destruction.md) | `DEST` |
| | Animation | [simulation/animation.md](simulation/animation.md) | `ANIM` |
| Audio | Audio engine | [audio/audio-engine.md](audio/audio-engine.md) | `AUD` |
| Game AI | Navigation | [game-ai/navigation.md](game-ai/navigation.md) | `NAV` |
| | Behaviour | [game-ai/behavior.md](game-ai/behavior.md) | `BEH` |
| | Population | [game-ai/population.md](game-ai/population.md) | `POP` |
| Gameplay | Input | [gameplay/input.md](gameplay/input.md) | `INPUT` |
| | Gameplay framework | [gameplay/gameplay-framework.md](gameplay/gameplay-framework.md) | `GAME` |
| | Scripting | [gameplay/scripting.md](gameplay/scripting.md) | `SCRIPT` |
| | UI runtime | [gameplay/ui-runtime.md](gameplay/ui-runtime.md) | `UI` |
| | Player settings | [gameplay/player-settings.md](gameplay/player-settings.md) | `SET` |
| | Narrative and cinematics | [gameplay/narrative-cinematics.md](gameplay/narrative-cinematics.md) | `NARR` |
| Networking | Transport | [networking/transport.md](networking/transport.md) | `TRAN` |
| | Replication | [networking/replication.md](networking/replication.md) | `REPL` |
| | Prediction and lag compensation | [networking/prediction-lag-compensation.md](networking/prediction-lag-compensation.md) | `NETC` |
| | Anti-cheat | [networking/anti-cheat.md](networking/anti-cheat.md) | `ACHT` |
| | Online services | [networking/online-services.md](networking/online-services.md) | `ONLN` |
| AI tooling | Agent orchestration | [ai-tooling/agent-orchestration.md](ai-tooling/agent-orchestration.md) | `AGENT` |
| | Engine MCP | [ai-tooling/engine-mcp.md](ai-tooling/engine-mcp.md) | `MCP` |
| | Verification | [ai-tooling/verification.md](ai-tooling/verification.md) | `VER` |
| Build and ops | Build system | [build-ops/build-system.md](build-ops/build-system.md) | `BUILD` |
| | Packaging and deployment | [build-ops/packaging-deployment.md](build-ops/packaging-deployment.md) | `PKG` |
| | Telemetry and live ops | [build-ops/telemetry-liveops.md](build-ops/telemetry-liveops.md) | `TELE` |
