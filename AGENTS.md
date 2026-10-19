# Eucalyptus

The Eucalyptus Engine lives in `engine/`. Its crates use the `euc_` prefix. The first game lives in `engine/games/two-up/`. That game is not written yet: no rules, coins, art, kip, pot, or ring screens. Read the design in `docs/game-engine/roadmap/phase-1-two-up.md`. Do not invent past it.

The shared engine install stays as released. Do not fork `euc_*` crates. Game code stays in `games/two-up/`. An engine change for this game would be a patch set in `.meridian/patches/`, named from `docs/game/10-technical.md`. Patches are not in use yet. Do not apply any.

The phase 2 game, Sky Pool Drop, lives in `engine/games/sky-pool-drop/`. Its design is in that folder's `docs/`, decided by Claude because Ollie handed it the game's decisions; later decisions go in its `docs/decisions.md`. Its content is CC0 or similar, with sources and licences recorded beside the files. Engine changes it needs are recorded in its `docs/engine-improvements.md`.

## Game docs

Read `docs/game/` in filename order before adding a feature.
Do not implement `docs/game/11-open.md`.
Do not mark an Open section Decided. The bible is not written yet.
Record a recommended engine change in `engine/games/two-up/docs/engine-improvements.md`. Do not invent a row.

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
cargo test -p two_up
cargo test -p sky_pool_drop
cargo run -p euc_editor
```

`cargo run -p euc_editor` opens the studio ([guide](docs/studio.md)). The studio does not call a model. It uses the network only for Git Sync, Push and LFS locks, when a person presses them.
