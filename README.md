# Eucalyptus

This is the Eucalyptus Engine. Its crates use the `euc_` prefix (they were `mer_`, from the old codename Meridian, until October 2026).

The first game is `engine/games/two-up`. The plugin loads and does nothing else. The game is not written yet: no rules, coins, art, kip, pot, or ring screens. Read `docs/game-engine/roadmap/phase-1-two-up.md` for the design. Phase 2 engine modules are in `docs/game-engine/roadmap/phase-2-sky-pool.md`. The phase 2 game, Sky Pool Drop, is `engine/games/sky-pool-drop`: climb a crane, walk the jib in the wind and jump for a rooftop pool. Its README says how to build, run and play it. `engine/games/pokered` is a side game outside the phases: the pret/pokered disassembly reimplemented on the engine, reading a data pack each player makes from their own clone and keeps out of this repo (its README says how). `docs/game/` is open.

## Install

Rust comes from `rust-toolchain.toml` (channel 1.99.0, with rustfmt and clippy). The repository root and `engine/` hold the same file, so Cargo selects that toolchain in either folder; agent harnesses start the engine's server from the root. Install [rustup](https://rustup.rs/) if Cargo is not already on the path.

On Linux, the studio window needs these packages:

- `pkg-config`, `libxkbcommon-dev`, and `libwayland-dev` to compile
- `libxkbcommon-x11-0` to open the window
- a Vulkan driver, such as `mesa-vulkan-drivers`

Without `libxkbcommon-x11-0` the window fails at startup. Without a Vulkan driver, `wgpu` cannot create a device. Windows draws with DirectX 12 or Vulkan and macOS with Metal; both need only the usual Rust linker.

## Run

From `engine/`:

```bash
cargo test
cargo build
cargo run -p xtask -- check-deps
cargo run -p euc_editor
```

`cargo run -p xtask -- ci` runs the same checks as the engine workflow (format, clippy, tests, the layer and settings checks, and cargo-deny when it is installed). `cargo test -p two_up` checks that the empty game plugin loads. `cargo run --release -p sky_pool_drop` plays Sky Pool Drop, and `cargo test -p sky_pool_drop` has its traversal bot land every round. Build artifacts go to `engine/target/`.

`cargo run -p euc_editor` opens the studio: describe work on Home, press Run to open a terminal with Claude Code working on it, and review the result on Tasks and Changes. World previews meshes, Content browses assets, Agents shows every tool call, and Engine maps the modules. The studio does not call a model; the agent in the terminal does. It uses the network only for Git Sync, Push and LFS locks, when you press them. [`docs/studio.md`](docs/studio.md) is the guide.

## Agents

Claude Code drives the engine through its MCP server, which `.mcp.json` sets up. Press Run on a task in the studio, or build the server once with `cargo build --manifest-path engine/Cargo.toml -p euc_engine_mcp`, run `claude` from the repository root, and approve the `eucalyptus` server. [`docs/agents.md`](docs/agents.md) covers Codex CLI, Gemini CLI, Cursor, VS Code, the tools, and the task board.

## Licences, when a dependency is added

zstd, OpenUSD, and the DirectStorage SDK are not dependencies, so none of those licences is in force. Decide each one when that dependency is added. The expected choices are:

- zstd: BSD-3
- OpenUSD: keep glTF until a read of the OpenUSD licence passes
- DirectStorage: an optional Windows backend, with the portable path as the default

## More

`AGENTS.md` is the short list for Cursor and Claude Code. `engine/README.md` lists the crates in this tree.
