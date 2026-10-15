# Meridian engine (Milestone 1)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-14 |
| Updated by | Grok 4.7 Extra High |
| Review date | — |
| Reviewed by | — |
| Status | Milestone 1 skeleton |

The public name of this engine is Eucalyptus. This tree is the skeleton: foundation crates, a `wgpu` clear, and the studio window. Design notes in `docs/game-engine/` still say Meridian. Crate names stay `mer_*`. Games extend the engine through plugins, components, and editor panels. They do not fork these crates.

The Two-Up plugin is `games/two-up`. It loads and does nothing else. The game is not written yet: no ring, no coins, no art, and no rules. The design is `docs/game-engine/roadmap/phase-1-two-up.md`.

## Build and run

From this directory, with Rust 1.99 (see `rust-toolchain.toml`). Build artifacts go to `target/`:

```bash
cargo test
cargo build
cargo run -p mer_editor
cargo run -p xtask -- check-deps
```

`cargo run -p mer_editor` opens the studio. The frame clears to a night color, then draws the shell.

## What the window does

- Left sidebar: Project, Log, Problems. It tucks with the sidebar button area or with Ctrl+B / Cmd+B.
- An info button at the bottom of the sidebar opens the module map. Esc or the info button closes it.
- Middle intent pane: Ask or Task, a text field, and the latest stub reply (intake, recorded plan, sandbox note, approval line).
- Right results pane: a log of prompts and stub replies.
- The agent loop does not call a model and does not use the network.

## Crates

| Crate | Layer | In this tree |
|---|---|---|
| `mer_math` | L0 | Vectors, transforms, AABBs, world positions, PCG streams |
| `mer_memory` | L0 | Tags, bump arena, pool, budget report |
| `mer_platform` | L0 | Window description, keys, timer, dynamic library loader |
| `mer_reflect` | L0 | RON, cvars, a small JSON Schema export |
| `mer_kernel` | L0 | Job pool, 120 Hz tick clock, plugins, frame step |
| `mer_diagnostics` | L0 | Tracing init, counters, budget check, debug lines, crash note |
| `mer_ecs` | L0 | Generational entities, columns, resources, a schedule |
| `mer_asset_db` | L1 | `AssetId` assignment and lookup by path |
| `mer_io` | L1 | Synchronous `Vfs` reads |
| `mer_asset_pipeline` | L1 | PNG, WAV, and RON load |
| `mer_rhi` | L2 | `wgpu` device, swapchain clear, egui overlay, optional sprite pass |
| `mer_audio` | L2 | Mixer, buses, PCM playback into a buffer |
| `mer_input` | L2 | Actions, contexts, rebinding, event replay |
| `mer_renderer` | L3 | 2D camera and sprite batch |
| `mer_ui` | L4 | Text, buttons, vertical layout |
| `mer_agents` | L6 | Stub intake, planner record, sandbox note, approval line |
| `mer_editor` | L6 | Studio window |

Phase 1 and phase 2 add plugin-callable crates beside those: `mer_materials`, `mer_post`, `mer_vfx`, `mer_geometry`, `mer_char_render`, `mer_lighting`, `mer_env_render`, `mer_physics`, `mer_animation`, `mer_gameplay`, `mer_script`, `mer_narrative`, `mer_nav`, `mer_behavior`, `mer_engine_mcp`, `mer_knowledge`, `mer_verify`, `mer_genai`, `mer_telemetry`, `mer_build`, `mer_collab`, `mer_editor_world`, and `mer_editor_graph`. What each one actually does is the implementation status in its module doc. `mer_package` is not started. Three-OS signed archives and PC store packages are not built.

Each module doc under `docs/game-engine/modules/` has an implementation status. The ring, netcode, the crane, and the city are not started.
