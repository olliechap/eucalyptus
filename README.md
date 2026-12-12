# Eucalyptus Engine

Eucalyptus is a modular game engine written in Rust, designed from the start to be built, extended
and driven by AI agents working beside people. Every module has a written spec that agents read as
context, a typed tool surface they can call, and automated checks that prove a change works. The
long-term targets are large streamed open worlds and responsive online sessions of up to 150
players; the engine gets there in milestones, each proven by a playable slice.

> **Status: early and unstable.** The core, asset, rendering, audio, input, physics, animation,
> UI, settings, transport and agent tooling modules have first versions. Networking above
> transport, world streaming, terrain, vehicles and population are not started. APIs change
> without notice. See [`progress.md`](progress.md) for where each module stands.

## Quick start

You need [rustup](https://rustup.rs/). The pinned toolchain (Rust 1.99 with rustfmt and clippy) is
picked up from `rust-toolchain.toml`. On Linux, install the system libraries first:

```bash
sudo apt-get install pkg-config libudev-dev libasound2-dev libxkbcommon-dev libwayland-dev \
  libxkbcommon-x11-0 mesa-vulkan-drivers
```

Then, from `engine/`:

```bash
cargo build
cargo test
cargo run -p xtask -- ci      # every check, in the order a change must pass them
```

Windows draws with DirectX 12 or Vulkan and macOS with Metal; both need only the usual Rust
linker. GPU tests fall back to a software Vulkan device (lavapipe on Linux) when no GPU is present.

## What is in this repository

```text
engine/
├── crates/<group>/<crate>/   one crate per module: core, assets, rendering, simulation, audio,
│                             world, game-ai, gameplay, networking, ai-tooling, build-ops
├── content/                  small engine sample content used by tests and tools
└── xtask/                    workspace checks: layers, server safety, settings, build plan, ci
docs/
├── game-engine/              the design: architecture, module specs, build plan
└── agents.md                 driving the engine from an agent harness over MCP
verify/                       verification gates and perf baselines
agents/                       who may approve what, and protected paths
```

[`engine/README.md`](engine/README.md) lists every crate and what it does today.

## Design and plan

- [`docs/game-engine/README.md`](docs/game-engine/README.md): vision, budgets, principles, the
  layered architecture, dependency rules and the index of every module spec.
- [`docs/game-engine/build/`](docs/game-engine/build/README.md): the build plan. Each module's
  remaining work is broken into work packages with a milestone, size and dependencies.
  `cargo run -p xtask -- plan --ready` lists what can start now.
- [`docs/game-engine/archive/roadmap/`](docs/game-engine/archive/roadmap/README.md): the earlier phase
  roadmap, archived. The build plan replaced it; its phase levels and gates are still cited.
- [`docs/game-engine/settings.md`](docs/game-engine/settings.md): how every module declares its
  settings in a `.settings.ron` file beside its spec.

## Working with agents

The engine never calls a model. An agent harness such as Claude Code, Codex CLI, Gemini CLI,
Cursor or VS Code runs the model and uses the engine's tools through `eucalyptus-mcp`, an MCP
server in `euc_engine_mcp`. This repository ships `.mcp.json`, so with Claude Code:

```bash
cargo build --manifest-path engine/Cargo.toml -p euc_engine_mcp
claude          # from the repository root; approve the `eucalyptus` server
```

Agents can read module specs and status, inspect and preview assets, run headless ECS sessions,
and share a task board with people. [`docs/agents.md`](docs/agents.md) covers the other harnesses,
every tool, and the task board. [`AGENTS.md`](AGENTS.md) is the short brief agents read first.

## Related projects

The studio (a desktop editor where people direct agents and review their work) and the games built
on the engine are developed in separate repositories. Each phase of the plan is proven by a game,
and those games are kept generic in the plan: each is chosen when its phase is built.
[`docs/games.md`](docs/games.md) says how a game in its own repository depends on the engine.
[`docs/what-to-use.md`](docs/what-to-use.md) maps what a game needs (noise, collision queries, saves,
small fonts, key repeat) to what the engine already has.

## Contributing

Contributions are welcome. Read [`CONTRIBUTING.md`](CONTRIBUTING.md) before opening a pull
request, and [`SECURITY.md`](SECURITY.md) to report a vulnerability.

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT)
at your option. Unless you explicitly state otherwise, any contribution intentionally submitted for
inclusion in this project by you, as defined in the Apache-2.0 licence, shall be dual licensed as
above, without any additional terms or conditions.

Third-party content keeps its own licence: the Ubuntu font in `engine/content/fonts/` is under the
Ubuntu Font Licence (`UFL.txt` beside it), the JetBrains Mono font there under the SIL Open Font
Licence 1.1 (`OFL.txt` beside it; `engine/licence_texts/jetbrains-mono.txt` ships it in packages), and the licence texts `euc_package` ships with packaged
games are in `engine/crates/build-ops/euc_package/licences/`.
