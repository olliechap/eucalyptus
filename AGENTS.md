# Eucalyptus

The Eucalyptus Engine lives in `engine/`. Its crates use the `euc_` prefix. Games live in `engine/games/<game>/` as plugin crates and never fork `euc_*` crates; a game records the engine changes it needs in its `docs/engine-improvements.md`. The phase 1 and 2 games (*Two-Up* and *Sky Pool Drop*) were removed in October 2026; the roadmap's phase plans in `docs/game-engine/roadmap/` still describe the module levels each phase brings.

The game in the repo is `engine/games/pokered/`: a reimplementation of the pret/pokered disassembly. Its content belongs to its owners and is never committed: each player makes a data pack from their own pokered clone with `pokered-import` and keeps it outside the repo. Never add files from a pokered clone or a pack, and write the game's own messages in our own words or read them from the pack by label.

Where the work stands, what is half-built and what to pick up next is in `HANDOFF.md`.

## Game docs

Read a game's `docs/` before adding a feature to it. Do not mark an Open section Decided; a person does that. `docs/game/` (the Aus Vegas bible) is open: do not implement `docs/game/11-open.md`. Record a recommended engine change in the game's `docs/engine-improvements.md`. Do not invent a row.

## Licences

zstd, OpenUSD, and the DirectStorage SDK are not dependencies yet. Decide each one when that dependency is added. The expected choices are BSD-3 for zstd, glTF until an OpenUSD licence read passes, and DirectStorage as an optional Windows backend with the portable path as the default.

## Engine tools

The engine's MCP server is `eucalyptus` in `.mcp.json`. Use it to read engine status and module specs, inspect and preview assets, and run headless sessions. When you work on a task from the board, set it to `in_progress`, add notes, and set it to `review` when you finish. A person marks it done. Setup and tools: `docs/agents.md`.

## Settings

Every module declares its settings in `<module>.settings.ron` beside its spec. The studio's Settings page and the engine tools read those files. Add or change a setting there, never in a page of its own. Format and rules: `docs/game-engine/settings.md`. A setting the engine does not read yet stays without `live: true`.

## Secrets

Do not add secrets, tokens, or keys.

## Checks

From `engine/`, with Rust 1.99 (`engine/rust-toolchain.toml`):

```bash
cargo test
cargo run -p xtask -- check-deps
cargo run -p xtask -- check-settings
cargo test -p pokered
```

`cargo run -p euc_editor` opens the studio ([guide](docs/studio.md)). The studio does not call a model. It uses the network only for Git Sync, Push and LFS locks, when a person presses them.
