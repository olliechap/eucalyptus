# Eucalyptus Engine: an AI-built Rust engine for GTA-scale worlds and responsive 150-participant sessions

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

Eucalyptus is the design for a modular game engine written in Rust, planned for a future (~10
years out) in which AI agents write almost all of the engine and game code. Humans set direction,
review, approve, and play. This document is the top-level plan: vision, targets, principles,
architecture, crate layout, dependency rules, cross-cutting concerns, and an index of every
module spec. What to build next, and in what order, is the [build plan](build/README.md); the
earlier phase [roadmap](archive/roadmap/README.md) is archived.

Status: **Design**. Each module doc has an implementation status that says what this repo has built and what is still to do.

## Contents

1. [Vision](#1-vision)
2. [Target specs and budgets](#2-target-specs-and-budgets)
3. [Principles](#3-principles)
4. [How AI builds and extends the engine](#4-how-ai-builds-and-extends-the-engine)
5. [Layered architecture](#5-layered-architecture)
6. [Cargo workspace and crate layout](#6-cargo-workspace-and-crate-layout)
7. [Dependency rules](#7-dependency-rules)
8. [Runtime model: ticks, frames and threads](#8-runtime-model-ticks-frames-and-threads)
9. [Cross-cutting concerns](#9-cross-cutting-concerns)
10. [Module index](#10-module-index)
11. [Roadmap](#11-roadmap)
12. [Decision log](#12-decision-log)
13. [Glossary](#13-glossary)

The studio, the desktop app where people direct agents and review their work, is developed in its own
repository (`eucalyptus-studio`). Its modules are the [Editor (L6)](#editor-l6) rows of the module index;
this repository keeps the pieces it builds on (the agent surface, the task board, the engine MCP server
and its studio link, the Play protocol and the settings files).

## 1. Vision

Build one engine that can ship:

- **A GTA 6-scale single-player open world**: a dense, living city plus countryside, 200+ km² of
  playable space, seamless interiors, thousands of simulated pedestrians and vehicles, cinematic
  storytelling, no loading screens after boot.
- **A shared online session**: 150 participants on the streamed city, a 60 Hz
  server tick rising to 128 Hz in the densest sessions (flagship, P7) and in small sessions, client prediction, lag-compensated hit registration, and input-to-photon latency
  that feels instant.
- **Both from the same codebase and content**, authored in a user-friendly editor where humans and
  AI agents work side by side.

What makes Eucalyptus different from engines built today:

1. **AI-native by construction.** Every module exposes a typed, documented, testable machine
   interface (its *agent surface*). Agents can discover what the engine can do, change it, run it
   headless, and prove their change works against automated gates.
2. **Specs are the source of truth.** Each module has a design doc (the files indexed below) that
   agents consume as context. Code that drifts from its spec fails freshness checks.
3. **Small crates, hard boundaries.** One crate per module keeps each unit small enough for an
   agent to hold in context and lets hundreds of agents build in parallel without stepping on
   each other.
4. **Data-oriented and parallel by default.** An archetype ECS on a work-stealing job system,
   GPU-driven rendering, and streaming everywhere.
5. **Bootstrap with open source, then outgrow it.** Every module names the crates we start on
   and the plan for improving or replacing them when they hit our scale.

## 2. Target specs and budgets

These are the engine-wide targets for the P7 flagship. Module docs break these down into
per-module budgets; the verification gates (`euc_verify`) enforce them.

### 2.1 Hardware targets (10-year horizon)

| Tier | Representative hardware | Target |
|---|---|---|
| Console baseline | Next-next-gen console (≈ 2× current high-end PC GPU, 16+ cores, 32 GB unified memory, NVMe 10+ GB/s with hardware decompression) | 4K output, 60 fps single-player, 120 fps competitive mode |
| PC min | Mid-range PC of the era (8 cores, 16 GB RAM, RT-capable GPU with 8 GB) | 1080p internal, 60 fps with upscaling |
| PC high | Enthusiast PC | 4K, 120–240 fps competitive, full path-traced lighting option |
| Dedicated server | Cloud VM, 16–32 vCPU, 32–64 GB | 150 participants at 60 Hz (128 Hz in the densest sessions by P7) or one server of a persistent-world mesh |

### 2.2 World scale

| Metric | Target |
|---|---|
| Playable area | 200+ km² (engine flagship budget). The world frame the phase plans use is 11 km east–west by 11 km north–south |
| World coordinates | `f64` positions, precision ≤ 0.1 mm anywhere in a 100 km × 100 km world |
| Placed objects | 50M+ authored instances, 10M+ procedural instances |
| Streaming | Drive at 300 km/h or fly at 500 km/h without visible pop-in or hitches |
| Living city | P7 (v3): 2,000 active pedestrians and 800 active vehicles near the player; 100k+ virtual agents simulated at low fidelity. P5 (v2): 1,000 active pedestrians and 400 active vehicles |
| Interiors | Thousands of enterable interiors, streamed seamlessly |

### 2.3 Frame and latency budgets

| Budget | Single-player (60 fps) | Competitive (120 fps) |
|---|---|---|
| Frame time | 16.6 ms | 8.3 ms |
| Game simulation (CPU, critical path) | ≤ 5 ms | ≤ 3 ms |
| Render submission (CPU) | ≤ 4 ms | ≤ 2.5 ms |
| GPU frame | ≤ 16 ms | ≤ 8 ms |
| Input-to-photon latency | ≤ 50 ms | ≤ 25 ms (Reflex-class pipeline, no frame generation by default) |
| Hitch threshold | No frame > 2× budget during 1-hour soak, excluding boot | Same |
| Memory (console) | ≤ 24 GB game, ≥ 2 GB headroom | Same |

The game simulation budget is wall time on the critical path. Module specs also give worker-time
budgets, which add up across the job pool's workers and may total more than 5 ms. Each module's
share of the critical path is fixed here, including its ECS and kernel overhead. There is no
reserve: a module that needs more moves work into parallel jobs or takes time from another row,
and this table changes first.

| Critical-path share (60 fps, P7 city load) | Wall time |
|---|---|
| Physics | 1.5 ms |
| Game AI: navigation, behaviour and population together | 0.85 ms |
| Animation | 0.8 ms |
| Gameplay framework, scripting, input, time and weather | 0.8 ms |
| World partition (planner and sync-point activation) | 0.75 ms |
| Vehicles (pre-physics) | 0.3 ms |
| **Total** | **5.0 ms** |

At 120 fps each share scales by 0.6, to the 3 ms total.

### 2.4 Network budgets (150-participant sessions)

Final (P7, v3) targets unless a row says otherwise. Tick rate and server CPU are phased:

| Phase | Mode | Tick | Server CPU per tick |
|---|---|---|---|
| P3b (networking v1) | 16 clients on the P3 mission | 60 Hz | ≤ 3 ms |
| P6 (networking v2) | 150-participant city session | 60 Hz | ≤ 12 ms |
| P6 (networking v2) | Small sessions (≤ 48 participants) | 128 Hz | ≤ 6 ms |
| P7 (networking v3) | 150-participant city session | 60 Hz, switching to 128 Hz in the densest pockets | ≤ 12 ms at 60 Hz; ≤ 6 ms at 128 Hz with 150 participants connected |
| Budget | Target |
|---|---|
| Server tick | See phase table above; 150 players at 128 Hz is a P7 (v3) requirement only |
| Server CPU per tick | See phase table above (≤ 6 ms at 128 Hz leaves headroom on a 7.8 ms tick) |
| Downstream per client | ≤ 64 KB/s average, ≤ 128 KB/s peak |
| Upstream per client | ≤ 16 KB/s of game traffic: inputs and hit claims ≤ 11, replication ≤ 5 (hard limits) |
| Voice per client | Outside the game budgets: ≤ 4 KB/s up, ≤ 32 KB/s down (Opus 24 kbps and its headers, without transport's: at most 8 speakers and one with a floor). In a match it is relayed by the game server on the game's own connection, whose send budget it shares (ONLN-33); a party's voice outside a match is on its own SFU connection |
| Lag compensation window | ≤ 250 ms rewind |
| Hit registration | Server verdict agrees with the client claim for ≥ 99% of shots at ≤ 150 ms RTT |
| Misprediction correction | Imperceptible for ≥ 99% of corrections (< 5 cm visual snap) |

### 2.5 Production budgets

| Budget | Target |
|---|---|
| Incremental engine build (single crate change) | < 10 s to running editor |
| Asset hot reload | < 1 s for textures/materials, < 3 s for meshes |
| Code hot reload (gameplay) | < 2 s with ECS state preserved |
| Agent change cycle (task → gated PR) | Fully automated for scoped tasks; human review on flagged areas |
| Full world cook (flagship) | < 1 hour on the cook farm with a warm derived-data cache |

## 3. Principles

1. **Measure before and after.** Every budget has a metric, a test, and a CI gate. No
   performance claim without a trace.
2. **Data-oriented design.** Plain data in ECS components, systems as functions over queries,
   cache-friendly layouts, no deep object hierarchies.
3. **Parallel by default, deterministic when needed.** All work runs as kernel jobs. Simulation
   can run in deterministic mode for netcode, replays and tests.
4. **Fixed tick, variable frame.** Simulation runs at a fixed rate and rendering interpolates.
   This keeps netcode, physics and AI stable and reproducible.
5. **Stream everything.** No level loads. Every asset type supports partial residency and
   priority-driven streaming with deadlines.
6. **Server authority for anything competitive.** Clients predict; servers decide.
7. **Hard module boundaries.** One crate per module, layered dependencies, public APIs kept small
   and documented. Communicate upward via ECS data, events, or traits registered at startup.
8. **Everything reflectable.** Every component, asset, setting and command is described by
   `euc_reflect` metadata, which drives serialisation, the editor inspector, networking, undo,
   and the agent surface from one definition.
9. **Safe Rust first.** `unsafe` only where profiling proves it necessary, isolated in a few
   crates (§7.3), each block justified and tested under Miri or loom.
10. **Humans stay in control.** AI agents can propose and implement anything, but merges to
    protected areas, licence decisions, and shipping builds require human approval.
11. **Usable by non-programmers.** The editor must let designers and artists build complete
    games through GUI tools and natural-language requests, without touching Rust.

## 4. How AI builds and extends the engine

Eucalyptus assumes agents do the typing. The engine is designed so that agent work is safe,
checkable, and cheap to review.

### 4.1 The loop

```mermaid
flowchart LR
    H[Human intent<br/>issue, roadmap item, task filed in the studio] --> B[Task board<br/>euc_agents]
    B -->|task + acceptance tests| I[Agent in the developer's harness<br/>git worktree]
    I -->|spec and symbol search, drive engine headless| M[Engine MCP<br/>agent surfaces, module catalogue]
    I --> V[Verification gates<br/>tests, goldens, perf, bots]
    V -->|findings| I
    V -->|pass| R[Task in review<br/>a person marks it done]
    R -->|merge| C[Main branch]
    C --> T[Telemetry and playtests]
    T -->|regressions become tasks| B
```

1. **Intent** comes from a human (a roadmap item, an issue, or a task filed in the studio) or from telemetry (an automatically filed regression).
2. **Planning**: a person, or an agent in their harness, splits it into agent-sized tasks on the
   `euc_agents` task board. Each task names the crate(s) it may touch, the spec sections it
   implements, and the acceptance tests that define "done".
3. **Context**: the agent reads the module spec, public APIs of dependencies, relevant invariants,
   examples and recent changes through `euc_engine_mcp` spec, symbol and decision search (the
   `euc_knowledge` catalogue). The harness decides how much to load.
4. **Implementation** happens in a git-worktree workspace. Agents run the engine headless through
   `eucalyptus-mcp`, inspect state, capture frames and read metrics.
5. **Verification**: `euc_verify` runs unit/property tests, golden tests, determinism checks,
   perf gates against budgets, and playtest bots. Failures come back as structured findings.
6. **Review**: the task moves to `review`, and a person marks it done. §4.3 says where that
   review is required and where it is a spot check.
7. **Feedback**: telemetry and bot playtests continuously generate new tasks.

### 4.2 What makes the engine agent-friendly

- **Specs as context.** Each module doc in this folder is written to be fed directly to agents.
  Specs follow one template so agents always know where to look.
- **Agent surface per module.** Every crate implements `AgentSurface` (from
  `euc_agent_surface`, which sits at L0 by §7.1 rule 6, served by [`euc_engine_mcp`](modules/ai-tooling/engine-mcp.md)) to
  register commands, queries, schemas and invariants. Example: `physics_raycast`,
  `world_load_region`, `render_capture_frame`.
- **Any harness.** The engine runs no model. Claude Code, Codex CLI, Gemini CLI, Cursor, VS Code or
  any other MCP client drives the same tools ([setup](../agents.md)).
- **Reflection everywhere.** `euc_reflect` generates JSON Schemas for every component, asset and
  setting, so agents can construct valid data without guessing.
- **Headless, deterministic runs.** Any scenario can be replayed bit-identically from a seed and
  an input recording, which makes agent-reported bugs reproducible.
- **Small crates with narrow APIs.** Most changes touch one crate; the blast radius is visible.
- **Gates, not trust.** Nothing merges on an agent's word. Merges require passing gates whose
  thresholds come from these specs.
- **Provenance.** Every change and generated asset records which agent, model, prompt/task and
  human approver produced it (`ChangeProvenance`, `Provenance`).

### 4.3 Human-in-the-loop rules

| Area | Agent autonomy | Human gate |
|---|---|---|
| Gameplay code, content, tools, tests | Full, if gates pass | Spot-check sampling |
| Public API changes of any crate | Propose and implement | Required (architect role) |
| `unsafe` code, allocators, RHI backends | Propose and implement | Required, plus Miri/loom proof |
| Networking protocol, anti-cheat, security | Propose and implement | Required |
| Dependency additions | Propose | Not required: a delegated ruling approves each new crate (`reviews/build48-ruling.md`, Addendum) |
| Licences outside `deny.toml` | Propose | Required |
| Budget changes (relaxing a gate) | Propose | Required |
| Shipping builds and live config | Prepare | Required |

### 4.4 Extending the engine

New capability = new crate or new plugin, following the same rules: write the spec first using
the module template, register its agent surface, add gates, then let agents implement it. Games
extend the engine through `EnginePlugin`, ECS components/systems, scripting (`euc_script`), and
editor panels (`Panel` trait), never by forking engine crates.

## 5. Layered architecture

Seven layers. Each layer may depend only on layers below it (and on named peers in its own layer).

```mermaid
flowchart TB
    L6["L6 Tooling<br/>editor/*, ai-tooling/*"]
    L5["L5 Product and services<br/>networking/online-services, build-ops/*"]
    L4["L4 Gameplay<br/>gameplay-framework, scripting, ui-runtime, narrative-cinematics, player-settings, anti-cheat"]
    L3["L3 World and systems<br/>world/*, rendering (above RHI), simulation (above physics), game-ai/*, replication, netcode"]
    L2["L2 Engine services<br/>rhi, physics, audio-engine, transport, input"]
    L1["L1 Data<br/>asset-pipeline, io-streaming, asset-database"]
    L0["L0 Foundation<br/>kernel, memory, math, ecs, platform, reflection, diagnostics"]
    L6 --> L5 --> L4 --> L3 --> L2 --> L1 --> L0
```

| Layer | Purpose | Modules |
|---|---|---|
| L0 Foundation | Run code fast and safely on any platform; describe data | core/* |
| L1 Data | Turn source content into runtime data and get it into memory on time | assets/* |
| L2 Engine services | Hardware-facing services each subsystem builds on | rendering/rhi, simulation/physics, audio/audio-engine, networking/transport, gameplay/input |
| L3 World and systems | Simulate and present the world | world/*, rendering/* (except rhi), simulation/* (except physics), game-ai/*, networking/replication, networking/prediction-lag-compensation |
| L4 Gameplay | Rules, characters, UI, story; what makes it a game | gameplay/* (except input), networking/anti-cheat |
| L5 Product and services | Online backend, builds, packaging, live ops | networking/online-services, build-ops/* |
| L6 Tooling | Editor GUI and AI-native development tools; never linked into shipping runtime | editor/*, ai-tooling/* |

L0 also holds leaf crates owned by higher modules (formats and codecs, the cookers that write them, the derived-data cache, TLS and the agent surface), each depending on no `euc_*` crate except named L0 peers, so the L1 cook can write data that L2+ runtimes read and any layer can use them. `engine/layers.ron` lists them with their owning specs; for example `euc_compress` (io-streaming), `euc_audio_codec` (audio), and `euc_physics_format` and `euc_physics_cook` (physics).

Runtime configurations are assembled from these crates:

| Binary | Includes | Excludes |
|---|---|---|
| `euc_editor` (the studio) | All layers | — |
| `game-client` (each game's program, on `euc_client`) | L0–L4, client parts of L5 (the game client, the package's warm-up, online SDK, telemetry) | L6, server-only code |
| `game-server` (dedicated, on `euc_server`) | L0–L4 without rendering, audio and UI (feature `server`), server parts of L5 (the dedicated-server host `euc_server`, telemetry) | L6, client-only code |
| `eucalyptus-mcp` (in `euc_engine_mcp`) | L0–L4 headless + `euc_engine_mcp` (feature `tools`) | Window, audio output |
| Backend services | `euc_online`, `euc_telemetry` service crates | Engine runtime |

## 6. Cargo workspace and crate layout

One workspace, one crate per module (D2), plus the sub-crates each module spec names. Folder names
match module groups so docs and code line up one to one. A crate that is not yet in
`engine/Cargo.toml` is specified, not built; each module's Implementation status says which.

```text
engine/
├── Cargo.toml                  # [workspace] members, shared [workspace.dependencies], lints
├── rust-toolchain.toml         # pinned toolchain (Rust 1.99)
├── deny.toml                   # cargo-deny: licences, advisories, bans
├── xtask/                      # cargo xtask: check-deps (layer map in ../layers.ron), gates, codegen
├── crates/
│   ├── core/
│   │   ├── euc_kernel/         # core/runtime-kernel; + euc_kernel_macros
│   │   ├── euc_client/         # core/runtime-kernel's game client (L5): window, features, frame loop
│   │   ├── euc_server/         # core/runtime-kernel's dedicated-server host (L5, side server; KERN-38)
│   │   ├── euc_memory/
│   │   ├── euc_math/
│   │   ├── euc_ecs/            # + euc_ecs_macros
│   │   ├── euc_platform/       # + euc_platform_crash
│   │   ├── euc_reflect/        # + euc_reflect_macros
│   │   └── euc_diagnostics/    # + euc_diagnostics_macros
│   ├── assets/   (euc_asset_pipeline + euc_asset_import, euc_ddc; euc_io;
│   │              euc_asset_db + euc_asset_db_index)
│   ├── world/    (euc_world + euc_world_cook + euc_world_physics, euc_terrain + euc_terrain_cook,
│   │              euc_procgen + euc_procgen_nodes_offline, euc_weather)
│   ├── rendering/(euc_rhi, euc_rhi_wgpu, euc_rhi_vulkan, euc_rhi_d3d12, euc_rhi_metal,
│   │              euc_renderer + euc_renderer_vt, euc_geometry + euc_geometry_build,
│   │              euc_materials + euc_shader_compiler, euc_char_render,
│   │              euc_lighting + euc_lighting_bake,
│   │              euc_env_render + euc_env_water, euc_env_render_cook,
│   │              euc_post + euc_post_ml, euc_vfx + euc_vfx_graph)
│   ├── simulation/(euc_physics + euc_physics_format + euc_physics_cook, euc_vehicles,
│   │              euc_destruction + euc_destruction_cook, euc_animation)
│   ├── audio/    (euc_audio, euc_audio_types, euc_audio_world)
│   ├── game-ai/  (euc_nav + euc_nav_build, euc_behavior + euc_behavior_intent,
│   │              euc_inference (planned, L2), euc_population)
│   ├── gameplay/ (euc_input, euc_gameplay + euc_gameplay_abilities, euc_gameplay_weapons,
│   │              euc_gameplay_save, euc_gameplay_camera, euc_gameplay_replay, euc_script + euc_script_hot,
│   │              euc_script_wasm, euc_script_graph, euc_script_bindgen, euc_ui_core, euc_ui,
│   │              euc_loc_tools, euc_narrative, euc_settings)
│   ├── networking/(euc_transport + euc_transport_quic, euc_net_sim,
│   │              euc_replication + euc_replication_macros, euc_replication_mesh,
│   │              euc_netcode + euc_netcode_macros, euc_anticheat + euc_anticheat_integrity,
│   │              euc_anticheat_server, euc_online + euc_online_svc)
│   ├── editor/   (in the studio's repository: euc_editor + euc_editor_macros, euc_editor_world + euc_editor_world_tools,
│   │              euc_editor_graph + euc_editor_graph_domains, euc_collab + euc_collab_server,
│   │              euc_collab_vcs)
│   ├── ai-tooling/(euc_agent_surface (L0) + euc_agent_surface_macros, euc_agents, euc_engine_mcp + euc_knowledge,
│   │              euc_engine_mcp_client, euc_verify + euc_verify_harness, euc_verify_bots,
│   │              euc_verify_scenes)
│   └── build-ops/(euc_build, euc_package + euc_keycopy, euc_telemetry + euc_telemetry_svc)
├── content/                    # engine sample content (meshes/box.gltf)
├── games/                      # games made by games_create with in_workspace, for the engine's own tests; none are kept here
├── services/                   # planned: backend deployables (matchmaker, fleet, telemetry ingest)
└── shaders/                    # planned: shared shader library (Slang/WGSL)
```

There is no `apps/` folder. The studio binary is `euc_editor` (in the studio's repository), and the MCP server binary
`eucalyptus-mcp` lives in `euc_engine_mcp`. These specs live in `docs/game-engine/` at the
repository root, outside `engine/`.

Conventions:

- Crate names are `euc_<name>`; proc-macro crates are `<crate>_macros`.
- Each crate has `src/lib.rs`, `tests/`, `benches/`, `examples/`, `AGENT.md` (a short pointer to
  its spec and invariants, generated from the spec), and an `agent_surface.rs` module.
- Shared versions live in `[workspace.dependencies]`; crates never pin third-party versions themselves.
- Cargo features: `client`, `server`, `editor`, `tools`. Shipping builds exclude `editor` and `tools`.

## 7. Dependency rules

### 7.1 Layer rules

1. A crate may depend on crates in lower layers.
2. A crate may depend on a same-layer peer only if both module specs list that edge; `PEERS` in
   `engine/layers.ron` records it once code uses it. No cycles, ever.
3. Upward communication uses ECS components/events, or traits defined in the lower crate and
   implemented in the higher one (e.g. input's `AimAssist` trait, implemented by
   gameplay-framework).
4. L6 tooling may depend on anything; nothing in L0–L5 may depend on L6.
5. Server builds must compile without `euc_renderer`, `euc_audio` and `euc_ui`; code that needs
   them is behind the `client` feature.
6. `euc_agent_surface` sits at L0 so any crate can implement `AgentSurface` (EMCP-D1); an L0
   crate that implements it lists a peer edge, optional under `tools`;
   `euc_verify_harness` is a dev-dependency `check-deps` ignores (VER-D1). No other exemptions.

`xtask check-deps` checks rules 1, 2 and 4 in CI. It reads each crate's `[dependencies]` (not
dev-dependencies) against the layer map in `engine/layers.ron`. It also checks that shipping and
server builds carry no agent code: a crate below L6 may depend on `euc_agent_surface` only as an
optional dependency that its `tools` feature alone turns on (MCP-16). Rule 5 is build-system's
`server-ship` profile check.

### 7.2 Third-party dependency rules

- Licences: MIT, Apache-2.0, BSD, zlib, ISC, BSL-1.0, MPL-2.0 (file-level) allowed; GPL/AGPL forbidden in
  runtime crates; anything else needs human approval.
- Every third-party crate is wrapped behind a Eucalyptus API in exactly one crate, so it can be
  replaced without touching consumers (this is what makes the "start with open source, replace
  later" plan workable).
- Exception: plain functions over bytes whose types never cross a crate's public API may be used
  directly where needed. Today that is `blake3` (content hashes in `euc_asset_db`, `euc_gameplay`
  saves and `euc_package` manifests; decided 2026-10-16 while merging phase 2) and `zeroize` (wiping key and token buffers in `euc_online`, `euc_online_svc` and `euc_tls`; signed off as qa-lead and security, `reviews/p4-batch957-965-security.md` §1), alongside helpers such as
  `bytemuck`. Every such crate is still declared once in `[workspace.dependencies]`.
- On-device ML inference goes through one crate, `euc_inference` (planned, L2, owned by
  [behaviour](modules/game-ai/behavior.md)), which wraps the ONNX runtime. `euc_behavior_intent`,
  `euc_post_ml` and verification's learned bots use it; none wraps `ort` itself. D13 limits when a
  shipped feature may use it.
- Each module doc's "Open-source starting points" table records Tier 0 (use as-is), Tier 1
  (fork/wrap and improve), or Tier 2 (replace in-house) and the trigger for moving tiers.
- `cargo-deny`, `cargo-audit` and `cargo-vet` run on every PR.

### 7.3 `unsafe` policy

Allowed in: `euc_memory`, `euc_ecs`, `euc_kernel`, `euc_platform`, `euc_rhi*`, `euc_io`,
`euc_audio` (real-time thread), `euc_script` (host boundary).
Everywhere else `#![forbid(unsafe_code)]`. Each `unsafe` block needs a `// SAFETY:` comment and a
Miri or loom test.

## 8. Runtime model: ticks, frames and threads

### 8.1 Frame pipeline

Simulation runs at a fixed tick (60 Hz default client, 60 or 128 Hz server). Rendering runs at the
display rate and interpolates between the last two ticks. Work is pipelined across frames so the
CPU prepares frame N+1 while the GPU renders frame N, but input is sampled as late as possible.

```text
 time ─────────────────────────────────────────────────────────────────────────►
 Main/game  | input N | tick(s) N | extract N | input N+1 | tick(s) N+1 | extract N+1 |
 Render CPU |         |           | record N (render graph)| submit N   | record N+1 ...
 GPU        |                                  | render N              | present N |
 Streaming  | continuous low-priority IO + decompression jobs, deadline-aware ───────
 Audio RT   | dedicated real-time thread, 5.3 ms buffer (256 frames @ 48 kHz) ─────
 Network    | receive → before tick ; send → after tick (server) ──────────────────
```

- **Input latency path**: platform raw input → `euc_input` (timestamped `InputFrame`) → prediction
  tick → late camera update just before render extraction → low-latency present mode.
  Competitive mode caps pipelining at one frame in flight.
- **Extract phase**: render, audio and UI read a read-only snapshot of ECS data they need into
  their own structures, so simulation of the next tick can start immediately.
- **Server tick**: receive inputs → simulate (with lag compensation for hit checks) →
  replicate (relevancy, delta, send) → record replay. Targets by phase are in §2.4 (final, P7/v3:
  ≤ 12 ms at 60 Hz, ≤ 6 ms at 128 Hz with 150 players).

### 8.2 Threads

| Thread | Owner | Notes |
|---|---|---|
| Main | `euc_kernel` | OS event pump, frame orchestration |
| Workers (N = cores − 2) | `euc_kernel` | Work-stealing job pool; all systems, culling, physics, animation |
| IO threads | `euc_io` | Completions of platform `PlatformFs::submit_reads`, decompression dispatch |
| Audio RT | `euc_audio` | Real-time priority, lock-free queues only |
| GPU submit | `euc_renderer` (via kernel) | Optional dedicated submission thread |
| Network IO (server) | `euc_transport` | Batched datagrams through platform `NetSubmit` (PLAT-D8) |
| Crash watchdog | `euc_platform` | Hang detection from the main thread's heartbeat (`Watchdog`, PLAT-03) |
| Speech | `euc_platform` | Only while menu narration is on, on Windows and Linux; blocked otherwise (UI-31) |
| Screen reader (three) | AccessKit, through `euc_platform` | Linux clients only, while `ui.screen_reader` is on: AccessKit's own thread, `async-io`'s reactor and a `blocking` pool thread (the pool can grow). They talk D-Bus and sleep while no screen reader is in use; no engine code runs on them but the bridge's flags and request queue (UI-28) |

### 8.3 Worlds

The ECS supports multiple `World`s in one process: `ClientWorld`, `ServerWorld` (listen server or
PIE), `EditorWorld`, and preview worlds (asset thumbnails, material previews). Netcode keeps a
rollback copy of predicted components rather than a second world.

## 9. Cross-cutting concerns

Each concern has one owning module; every other module follows the rules below.

| Concern | Owner | Rule for all modules |
|---|---|---|
| Scheduling and threading | [runtime-kernel](modules/core/runtime-kernel.md) | All parallel work is kernel jobs; no ad-hoc threads (§8.2 exceptions only) |
| Memory budgets | [memory](modules/core/memory.md) | Allocate through tagged allocators; hot paths allocate from frame arenas or pools; declare a budget |
| Data description | [reflection](modules/core/reflection.md) | Every component, asset type, setting and command derives `Reflect`; tunables are cvars |
| Logging, profiling, metrics | [diagnostics](modules/core/diagnostics.md) | `tracing` spans `euc.<module>.<system>`; each budget has a metric and a `BudgetMonitor` |
| Large-world coordinates | [math](modules/core/math.md) | `WorldPos` (`f64`) for storage and networking; camera-relative `f32` for rendering and physics islands |
| Determinism | [runtime-kernel](modules/core/runtime-kernel.md) + [math](modules/core/math.md) | Simulation code uses `Rng` streams, fixed tick, ordered iteration in deterministic mode; no wall-clock reads |
| Streaming | [io-streaming](modules/assets/io-streaming.md) + [world-partition](modules/world/world-partition.md) | Every asset type supports partial residency and async load; nothing blocks the main thread on IO |
| Networking awareness | [replication](modules/networking/replication.md) | Gameplay state declares replication with attributes; client-only/server-only code behind features |
| Security | [anti-cheat](modules/networking/anti-cheat.md) + [transport](modules/networking/transport.md) + [scripting](modules/gameplay/scripting.md) | Never trust client data; validate all network and mod input; WASM sandbox for untrusted code |
| Error handling | Each crate | `thiserror` enums at crate boundaries; no panics on content or network input |
| Hot reload | [scripting](modules/gameplay/scripting.md) + [asset-pipeline](modules/assets/asset-pipeline.md) | Code and assets reload without restarting; systems must tolerate component re-registration |
| Scalability tiers | [reflection](modules/core/reflection.md) cvars + [diagnostics](modules/core/diagnostics.md) budgets | Every expensive feature exposes Low/Medium/High/Ultra settings and a dynamic-quality hook. [Player settings](modules/gameplay/player-settings.md) writes those cvars. It does not scale on its own |
| Localisation and accessibility | [ui-runtime](modules/gameplay/ui-runtime.md) (strings, palettes, subtitles, captions, screen reader), [input](modules/gameplay/input.md) (remapping, timing aids), [post-upscaling](modules/rendering/post-upscaling.md) (colour filters, flash limiter), [player settings](modules/gameplay/player-settings.md) (saved choices) | No hard-coded user-facing strings; use `LocKey` (defined in [reflection](modules/core/reflection.md)). Remapping, subtitles and colour-blind palettes are saved on the profile, not inside a difficulty preset |
| Saves and persistence | [gameplay-framework](modules/gameplay/gameplay-framework.md), [reflection](modules/core/reflection.md), [online-services](modules/networking/online-services.md) | Saved data is reflected, versioned and covered by a migration corpus; writes go through [platform](modules/core/platform.md) |
| Replays and capture | [replication](modules/networking/replication.md) (recording), [gameplay-framework](modules/gameplay/gameplay-framework.md) (viewer, photo mode) | One player-facing recording format (`ReplayLog`); `InputRecorder` is for tests, bots and repro |
| Player configuration | [player settings](modules/gameplay/player-settings.md) | Machine document stays on the computer. Profile document may roam from P3. Menus commit a document, then write cvars |
| Testing | [verification](modules/ai-tooling/verification.md) | Every module ships unit, integration and perf tests; budgets are CI gates |
| Agent surface | [engine-mcp](modules/ai-tooling/engine-mcp.md) | Every crate implements `AgentSurface` and keeps it in sync with its public API |
| Provenance and licensing | [asset-database](modules/assets/asset-database.md) + [agent-orchestration](modules/ai-tooling/agent-orchestration.md) + [build-system](modules/build-ops/build-system.md) + [packaging-deployment](modules/build-ops/packaging-deployment.md) | Record origin, model and licence for generated code and content; every package ships a notices file |
| Privacy | [telemetry-liveops](modules/build-ops/telemetry-liveops.md) + [online-services](modules/networking/online-services.md) | Consent-gated telemetry, no PII in logs, regional data rules; account data export and deletion |
| Platform abstraction | [platform](modules/core/platform.md) + [rhi](modules/rendering/rhi.md) | No direct OS or graphics API calls outside these crates |

### 9.1 Scalability strategy at a glance

How we reach GTA scale and competitive responsiveness at the same time:

- **World scale**: hierarchical world partition with predictive streaming, HLOD, virtualised
  geometry, virtual textures and GPU-driven culling keep cost proportional to what is visible,
  not to world size.
- **City life**: population simulation tiers (full brains near the player, cheap brains in the
  mid-range, virtual agents off-screen) with strict per-tier budgets.
- **Responsiveness**: late input sampling, fixed-tick prediction, low-latency present, one frame
  in flight in competitive mode, and server-side lag compensation.
- **Server scale**: interest management and delta compression to fit 150 players in the
  bandwidth budget; spatial sharding (server meshing) for persistent online worlds.
- **Production scale**: hundreds of agents working in parallel on small crates, gated by
  automated verification and a shared derived-data cache.

## 10. Module index

52 modules in 12 groups. Every module has one spec at `modules/<group>/<module>.md` that follows
the shared template (purpose, what to build, how it works, API sketch, data formats, integration,
budgets, open-source starting points, operational checklist, tests, AI implementation plan, agent
surface, evolution, risks, decisions). [`core/ecs`](modules/core/ecs.md) is the reference example
the other specs match.

### Core (L0)

| Module | Crate | One-line summary |
|---|---|---|
| [Runtime kernel](modules/core/runtime-kernel.md) | `euc_kernel`, `euc_client` (L5), `euc_server` (L5) | Job system, frame/tick loop, plugins, time; the game client every game's window runs on |
| [Memory](modules/core/memory.md) | `euc_memory` | Allocators, arenas, pools, tagged budgets |
| [Math](modules/core/math.md) | `euc_math` | SIMD math, `f64` world coordinates, bounds, RNG, noise, quantisation |
| [ECS](modules/core/ecs.md) | `euc_ecs` | Archetype entity-component-system, schedules, change detection |
| [Platform](modules/core/platform.md) | `euc_platform` | OS, windows, raw input, files, dynamic libraries, crash hooks |
| [Reflection](modules/core/reflection.md) | `euc_reflect` | Runtime type info, serialisation, schemas, cvars, patches |
| [Diagnostics](modules/core/diagnostics.md) | `euc_diagnostics` | Logging, profiling, metrics, budget monitors, debug draw |

### Assets (L1)

| Module | Crate | One-line summary |
|---|---|---|
| [Asset pipeline](modules/assets/asset-pipeline.md) | `euc_asset_pipeline` | Import, process, cook, derived-data cache, hot reload |
| [IO and streaming](modules/assets/io-streaming.md) | `euc_io` | Async IO, packages, compression, residency, priorities |
| [Asset database](modules/assets/asset-database.md) | `euc_asset_db` | Asset identity, metadata, dependencies, search, provenance |

### World (L3)

| Module | Crate | One-line summary |
|---|---|---|
| [World partition](modules/world/world-partition.md) | `euc_world` | Cells, streaming sources, HLOD, origin shifting, interiors |
| [Terrain and foliage](modules/world/terrain-foliage.md) | `euc_terrain` | Heightfield terrain, layers, roads, GPU scatter |
| [Procedural generation](modules/world/procedural-generation.md) | `euc_procgen` | Node-graph generators for terrain, cities, buildings, dressing |
| [Time and weather](modules/world/time-weather.md) | `euc_weather` | World clock, weather fronts, wind, wetness |
| [Tilemaps](modules/world/tilemap.md) | `euc_tilemap`, `euc_tilemap_cook` | 2D tilesets with flags and animations, metatile blocks, layers, border patterns |

### Rendering (L2–L3)

| Module | Crate | One-line summary |
|---|---|---|
| [RHI](modules/rendering/rhi.md) | `euc_rhi` | Explicit GPU abstraction, bindless, ray tracing, low-latency present |
| [Renderer](modules/rendering/renderer.md) | `euc_renderer` | Render graph, views, GPU scene, virtual texturing |
| [Geometry](modules/rendering/geometry.md) | `euc_geometry` | Virtualised geometry, GPU-driven culling, instancing |
| [Materials and shaders](modules/rendering/materials-shaders.md) | `euc_materials` | Shader toolchain, material graphs, PSO caching |
| [Character rendering](modules/rendering/character-rendering.md) | `euc_char_render` | Skin, hair, eyes, crowds |
| [Lighting and GI](modules/rendering/lighting-gi.md) | `euc_lighting` | Many lights, virtual shadow maps, real-time GI, reflections |
| [Environment rendering](modules/rendering/environment.md) | `euc_env_render` | Sky, clouds, fog, water |
| [Post-processing and upscaling](modules/rendering/post-upscaling.md) | `euc_post` | TAA, upscalers, frame generation, HDR, dynamic resolution |
| [VFX](modules/rendering/vfx.md) | `euc_vfx`, `euc_vfx_graph` | GPU particles, decals, impacts, explosions |
| [Voxel meshes](modules/rendering/voxel.md) | `euc_voxel`, `euc_voxel_data` | Pixel art as merged voxel meshes, oblique boxes, extruded sprite figures, the pixel material |
| [Isometric pixel rendering](modules/rendering/iso.md) | `euc_iso` | Projected 2D views on the pixel canvas: projection and picking, depth-tested primitives, ramps, dither, shadows, edges, figures, chunk baking and a GPU path (ISO-01 to ISO-07e), reveal anchors, flutter, decals, a ground pass, cut-away, x-ray and pose blends (ISO-08 to ISO-12) |

### Simulation (L2–L3)

| Module | Crate | One-line summary |
|---|---|---|
| [Physics](modules/simulation/physics.md) | `euc_physics` | Rigid bodies, queries, CCD, cloth, determinism, rewind |
| [Vehicles](modules/simulation/vehicles.md) | `euc_vehicles` | Cars, bikes, boats, aircraft, damage |
| [Destruction](modules/simulation/destruction.md) | `euc_destruction` | Fracture, structural collapse, networked destruction |
| [Animation](modules/simulation/animation.md) | `euc_animation` | Animation graphs, motion matching, IK, physical animation |

### Audio (L2–L3)

| Module | Crate | One-line summary |
|---|---|---|
| [Audio engine](modules/audio/audio-engine.md) | `euc_audio` | Mixer, spatial audio, acoustics, adaptive music |

### Game AI (L3)

| Module | Crate | One-line summary |
|---|---|---|
| [Navigation](modules/game-ai/navigation.md) | `euc_nav` | Navmesh, pathfinding, crowds, lane graphs |
| [Behaviour](modules/game-ai/behavior.md) | `euc_behavior` | NPC brains, perception, tactics, optional on-device intent (`euc_inference`) |
| [Population](modules/game-ai/population.md) | `euc_population` | Living city: pedestrians, traffic, services, schedules |

### Gameplay (L2, L4)

| Module | Crate | One-line summary |
|---|---|---|
| [Input](modules/gameplay/input.md) | `euc_input` | Action mapping, timestamped input frames, aim assist, replay |
| [Gameplay framework](modules/gameplay/gameplay-framework.md) | `euc_gameplay` | Game modes, characters, abilities, weapons, inventory, saves |
| [Scripting](modules/gameplay/scripting.md) | `euc_script` | Rust hot reload, WASM sandbox, visual scripting runtime |
| [UI runtime](modules/gameplay/ui-runtime.md) | `euc_ui` | In-game UI, HUD, localisation, accessibility |
| [Player settings](modules/gameplay/player-settings.md) | `euc_settings` | Saved display, graphics, audio, controls and accessibility; machine file stays local |
| [Narrative and cinematics](modules/gameplay/narrative-cinematics.md) | `euc_narrative` | Missions, dialogue, sequencer |

### Networking (L2–L5)

| Module | Crate | One-line summary |
|---|---|---|
| [Transport](modules/networking/transport.md) | `euc_transport` | UDP/QUIC channels, encryption, bit packing, conditioner |
| [Replication](modules/networking/replication.md) | `euc_replication` | ECS replication, interest management, deltas, server meshing |
| [Prediction and lag compensation](modules/networking/prediction-lag-compensation.md) | `euc_netcode` | Prediction, reconciliation, interpolation, server rewind |
| [Anti-cheat](modules/networking/anti-cheat.md) | `euc_anticheat` | Server validation, detection, integrity, information hiding |
| [Online services](modules/networking/online-services.md) | `euc_online` | Fleet, matchmaking, accounts, voice, persistence |

### Editor (L6)

These modules are specified and built in the studio's repository (`eucalyptus-studio`), on top of this
engine.

| Module | Crate | One-line summary |
|---|---|---|
| Editor shell | `euc_editor` | The studio: task board and review, inspector, undo, docking, PIE |
| World editor | `euc_editor_world` | Viewports, gizmos, outliner, terrain and placement tools |
| Graph tools | `euc_editor_graph` | Shared node-graph editor for all graph assets |
| Collaboration | `euc_collab` | Multi-user editing, version control, human and AI participants |

### AI tooling (L6)

| Module | Crate | One-line summary |
|---|---|---|
| [Agent orchestration](modules/ai-tooling/agent-orchestration.md) | `euc_agents` | Task board, plans, approval gates, merge queue, provenance, git-worktree workspaces |
| [Engine MCP](modules/ai-tooling/engine-mcp.md) | `euc_engine_mcp` | Machine interface to every module's agent surface; module catalogue and spec, symbol and decision search |
| [Verification](modules/ai-tooling/verification.md) | `euc_verify` | Gates: goldens, determinism, perf, fuzzing, playtest bots, doc freshness |

### Build and operations (L5)

| Module | Crate | One-line summary |
|---|---|---|
| [Build system](modules/build-ops/build-system.md) | `euc_build` | Workspace, CI, distributed builds, dependency policy |
| [Packaging and deployment](modules/build-ops/packaging-deployment.md) | `euc_package` | Platform packages, patching, DLC, mods, server images |
| [Telemetry and live ops](modules/build-ops/telemetry-liveops.md) | `euc_telemetry` | Crash reports, perf and gameplay telemetry, remote config |

## 11. Roadmap

**The order of work is the build plan, [build/README.md](build/README.md):** milestones M0 and M1, then
P3a, P3c (2D games, before P3b finishes), P3b, P4, P4m (P3b's non-blocking multiplayer follow-ups), P4w (web play, [web-play.md](web-play.md)) and P5 to P7, each broken into work packages per module. The phases below come from the
earlier roadmap, now archived in [archive/roadmap/](archive/roadmap/README.md); the build plan's
milestones still use their module levels and gates. Each phase is proven by a playable game that
pulls a defined set of modules to a defined maturity. The games are generic: each plan says what its
game must exercise, and the game itself is chosen when the phase is built.

| Phase | Phase game | Plan | Main modules exercised |
|---|---|---|---|
| P1 | A small 2D game | [phase-1-2d-game.md](archive/roadmap/phase-1-2d-game.md) | Core, platform, basic RHI, input, audio, agent loop end to end |
| P2 | A 3D traversal game | [phase-2-traversal.md](archive/roadmap/phase-2-traversal.md) | Asset pipeline, renderer, physics, animation, UI, editor shell v1 |
| P3a | A third-person 3D action slice, single player | [phase-3-action-slice.md](archive/roadmap/phase-3-action-slice.md#p3a-and-p3b) | Weapons and damage, navigation and combat bots, character rendering v1, impacts and tracers |
| P3b | The same slice online, 2 to 16 players (16-client netcode gate) | [phase-3-action-slice.md](archive/roadmap/phase-3-action-slice.md#p3a-and-p3b) | Transport, replication, prediction and lag compensation, anti-cheat v1, online services v1 |
| P4 | A streamed open world with vehicles | [phase-4-open-world.md](archive/roadmap/phase-4-open-world.md) | World partition, streaming, terrain, vehicles, time and weather |
| P5 | A single-player open city | [phase-5-open-city.md](archive/roadmap/phase-5-open-city.md) | Narrative, behaviour, population (1,000 pedestrians / 400 vehicles), character rendering, GI, destruction |
| P6 | That city shared: sessions at scale (150-participant gate at 60 Hz; 128 Hz for sessions of 48 or fewer) | [phase-6-sessions.md](archive/roadmap/phase-6-sessions.md) | Netcode at scale, online services, anti-cheat, telemetry |
| P7 | That city persistent online | [phase-7-persistent-online.md](archive/roadmap/phase-7-persistent-online.md) | Everything at full maturity, server meshing, 150 participants at 128 Hz in the densest pockets, 2,000 pedestrians / 800 vehicles |

## 12. Decision log

Engine-wide decisions. Module-local decisions live in each module's "Design decisions" section.

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| D1 | The product is the Eucalyptus Engine, crate prefix `euc_`. (The codename was Meridian with the `mer_` prefix; renamed in October 2026.) | Short, unique, greppable | — |
| D2 | One Cargo workspace, one crate per module | Ownership, parallel builds, small agent context | Monolithic crate (slow builds, huge context); multi-repo (version skew) |
| D3 | Archetype ECS on a work-stealing job system | Cache-friendly at million-entity scale; natural parallelism | Actor/object model (pointer chasing); sparse-set only ECS (slower iteration) |
| D4 | Seven layers, downward-only dependencies | No cycles; testable crates | Free-form graph |
| D5 | Own RHI over `wgpu` first, native backends later | Ship early; remove abstraction cost where profiling shows it | Native-only from day one (slow start); `wgpu` forever (limits on bindless, RT, work graphs, consoles) |
| D6 | Server-authoritative netcode with prediction and lag compensation | Competitive integrity at 150 players | Lockstep (does not scale to 150); client authority (cheating) |
| D7 | Rust hot reload for first-party code, WASM sandbox for mods and untrusted code | Iteration speed plus safety | Embedded Lua/JS (second language, weaker typing) |
| D8 | Editor built on the engine's renderer and UI; `egui` bootstrap | Dogfooding; one rendering path | Separate web/Qt editor (two stacks) |
| D9 | Every module exposes an agent surface via `euc_engine_mcp` | Agents must drive and verify every module | Agents edit code only, no runtime access (blind changes) |
| D10 | Fixed simulation tick decoupled from render rate | Determinism for netcode, replays, tests | Variable-step simulation |
| D11 | `f64` world positions, camera-relative `f32` for GPU and physics islands | Precision across 100+ km | `f32` with origin shifting only (breaks networking and persistence) |
| D12 | Player graphics stay on the machine; bindings and accessibility may roam | A desktop Ultra file is a bad laptop boot. See [player settings](modules/gameplay/player-settings.md) SET-D1 | One cloud file for display and graphics |
| D13 | Agents reach the engine through one harness-neutral tool surface, served over MCP; the engine does not run models. No engine or tooling crate calls, routes or hosts a model; the harness does. A shipped game feature may run on-device inference (the ML upscaler, NPC intent) only through `euc_inference`, only when a person approves that feature, and never in deterministic or competitive modes. | New models and harnesses work without engine changes; developers keep the harness they already use | A built-in model loop (ties the engine to providers); one adapter per harness |

## 13. Glossary

| Term | Meaning |
|---|---|
| Agent | An AI developer that writes, tests or reviews code or content. Not an in-game character. |
| NPC brain | In-game AI controlling a character. |
| Agent surface | Typed commands, queries, schemas and invariants a module exposes to agents through `euc_engine_mcp`. |
| Archetype | The set of component types an entity has; entities with the same set share storage. |
| Cell | A world-partition streaming unit (default 128 m, hierarchical). |
| Tick / Frame | Tick = one fixed simulation step. Frame = one rendered image. |
| Job / System | Job = unit of work on the kernel thread pool. System = ECS function scheduled as jobs. |
| Budget | A hard limit (time, memory, bandwidth, count) enforced by tests or telemetry gates. |
| HLOD | Hierarchical level of detail for distant groups of objects. |
| Prediction / Reconciliation / Lag compensation | Client simulates ahead / client corrects to server truth / server rewinds targets to the shooter's view time. |
| Deterministic | Same inputs and seed give bit-identical results on the same build and platform. |
| PIE | Play-in-editor. |
| Machine settings | Display, graphics, HDR calibration, audio device. Stored on this computer. Not uploaded. |
| Profile settings | Bindings, look, volumes, accessibility, language, HUD. May roam with the account from P3. |
| Golden test | Comparison against an approved stored output (image, audio, state hash). |
| Tier 0/1/2 crate | Use as-is temporarily / fork or wrap and improve / replace with in-house code. |
