# Eucalyptus

The Eucalyptus Engine lives in `engine/`. Its crates use the `euc_` prefix. This repository holds the engine only: the studio (the desktop editor) and the games built on the engine live in their own repositories. A game is a plugin crate that never forks `euc_*` crates; it records the engine changes it needs in its `docs/engine-improvements.md`. No game's content, text or assets go into this repository. `docs/games.md` says how a game's repository depends on the engine.

## What to work on

The plan is `docs/game-engine/build/`: every module has a build spec that breaks its remaining work into work packages (WPs) with a milestone, size, dependencies and status. `cargo run -p xtask -- plan --ready` lists what can start. Follow "Rules for every work package" in `docs/game-engine/build/README.md`. An implementer sets a WP to `review`; a person marks it `done`. `progress.md` is the matrix of where every module stands, and the module specs in `docs/game-engine/modules/` are the source of truth for design.

## Docs

Read a module's spec and build spec before changing it. Do not mark an Open section of any doc Decided; a person does that. When a WP changes what a module has built, update the spec's **Implementation status** and the module's row in `progress.md` in the same change.

## Licences

The engine is licensed under MIT OR Apache-2.0. New third-party crates need a licence `engine/deny.toml` allows. zstd is decided: BSD-3-Clause, the BSD option of libzstd's dual licence, through the `zstd` crate at the exact versions pinned in `engine/Cargo.toml`, used only through `euc_compress`. OpenUSD and the DirectStorage SDK are not dependencies yet; decide each one when it is added. The expected choices are glTF until an OpenUSD licence read passes, and DirectStorage as an optional Windows backend with the portable path as the default.

Opus is decided: libopus (BSD-3-Clause) through the `opus` and `opusic-sys` crates at the exact versions pinned in `engine/Cargo.toml`, used only through `euc_audio_codec`; building it needs cmake. MPL-2.0 crates are allowed unmodified; `symphonia` is used only by the asset pipeline's importers.

## Engine tools

The engine's MCP server is `eucalyptus` in `.mcp.json`. Use it to read engine status and module specs, inspect and preview assets, and run headless sessions. When you work on a task from the board, set it to `in_progress`, add notes, and set it to `review` when you finish. A person marks it done. Setup and tools: `docs/agents.md`.

## Settings

Every module declares its settings in `<module>.settings.ron` beside its spec. The engine tools read those files. Add or change a setting there, never in a page or constant of its own. Format and rules: `docs/game-engine/settings.md`. A setting the engine does not read yet stays without `live: true`.

## Secrets

Do not add secrets, tokens, or keys.

## Checks

From `engine/`, with Rust 1.99 (`engine/rust-toolchain.toml`):

```bash
cargo run -p xtask -- ci
```

It runs format, clippy, every test, the determinism double run, and the layer, server, settings and build plan checks, then cargo-deny when it is installed. GitHub Actions is off for this repository, so this is the check before anything merges. `CONTRIBUTING.md` lists the system packages Linux needs, and the cmake every platform needs for libopus.
