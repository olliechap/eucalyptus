# Eucalyptus

Eucalyptus is the engine in this repo. Crate names stay `mer_*`. The design notes in `docs/game-engine/` still say Meridian.

The first game is `engine/games/two-up`. The plugin loads and does nothing else. The game is not written yet: no rules, coins, art, kip, pot, or ring screens. Read `docs/game-engine/roadmap/phase-1-two-up.md` for the design. Phase 2 engine modules are in `docs/game-engine/roadmap/phase-2-sky-pool.md`. Sky Pool Drop is not written. `docs/game/` is open.

## Install

Rust comes from `engine/rust-toolchain.toml` (channel 1.99.0, with rustfmt and clippy). Running Cargo inside `engine/` selects that toolchain. Install [rustup](https://rustup.rs/) if Cargo is not already on the path.

On Linux, the studio window needs these packages:

- `pkg-config`, `libxkbcommon-dev`, and `libwayland-dev` to compile
- `libxkbcommon-x11-0` to open the window
- a Vulkan driver, such as `mesa-vulkan-drivers`

Without `libxkbcommon-x11-0` the window fails at startup. Without a Vulkan driver, `wgpu` cannot create a device. Windows and macOS need a Vulkan driver and the usual Rust linker.

## Run

From `engine/`:

```bash
cargo test
cargo build
cargo run -p xtask -- check-deps
cargo run -p mer_editor
```

`cargo test -p two_up` checks that the empty game plugin loads. Build artifacts go to `engine/target/`.

`cargo run -p mer_editor` opens the studio. The frame clears to a night color, then the shell draws on top.

- The left sidebar is Project, Log, and Problems. Ctrl+B or Cmd+B tucks it.
- The info button at the bottom of the sidebar opens the module map. Esc closes it.
- The middle pane is Ask or Task. The reply is recorded locally. It does not call a model and it does not use the network.
- The right pane is the result log. Ctrl+J tucks it.

## Agents

Claude Code drives the engine through its MCP server, which `.mcp.json` sets up. Build the server once with `cargo build --manifest-path engine/Cargo.toml -p mer_engine_mcp`, run `claude` from the repository root, and approve the `eucalyptus` server. [`docs/agents.md`](docs/agents.md) covers Codex CLI, Gemini CLI, Cursor, VS Code, the tools, and the task board.

## Licences, when a dependency is added

zstd, OpenUSD, and the DirectStorage SDK are not dependencies, so none of those licences is in force. Decide each one when that dependency is added. The expected choices are:

- zstd: BSD-3
- OpenUSD: keep glTF until a read of the OpenUSD licence passes
- DirectStorage: an optional Windows backend, with the portable path as the default

## More

`AGENTS.md` is the short list for Cursor and Claude Code. `engine/README.md` lists the crates in this tree.
