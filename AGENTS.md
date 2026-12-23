# Eucalyptus

The Eucalyptus Engine lives in `engine/`. Its crates use the `euc_` prefix. This repository holds the engine only: the studio (the desktop editor) and the games built on the engine live in their own repositories. A game is a plugin crate that never forks `euc_*` crates; it records the engine changes it needs in its `docs/engine-improvements.md`. No game's content, text or assets go into this repository. `docs/games.md` says how a game's repository depends on the engine. `docs/guide/` is the game developer guide (one "how do I…" page per task), and the `make-a-game` skill (`.claude/skills/make-a-game/`) is its order of work; keep both right when a WP changes what they describe.

## What to work on

The plan is `docs/game-engine/build/`: every module has a build spec that breaks its remaining work into work packages (WPs) with a milestone, size, dependencies and status. `cargo run -p xtask -- plan --ready` lists what can start. Follow "Rules for every work package" in `docs/game-engine/build/README.md`. An implementer sets a WP to `review`; a person marks it `done`. `progress.md` is the matrix of where every module stands, and the module specs in `docs/game-engine/modules/` are the source of truth for design.

## Docs

Read a module's spec and build spec before changing it. Do not mark an Open section of any doc Decided; a person does that. When a WP changes what a module has built, update the spec's **Implementation status** and the module's row in `progress.md` in the same change.

## Licences

The engine is licensed under MIT OR Apache-2.0. New third-party crates need a licence `engine/deny.toml` allows. zstd is decided: BSD-3-Clause, the BSD option of libzstd's dual licence, through the `zstd` crate at the exact versions pinned in `engine/Cargo.toml`, used only through `euc_compress`. OpenUSD and the DirectStorage SDK are not dependencies yet; decide each one when it is added. The expected choices are glTF until an OpenUSD licence read passes, and DirectStorage as an optional Windows backend with the portable path as the default.

Opus is decided: libopus (BSD-3-Clause) through the `opus` and `opusic-sys` crates at the exact versions pinned in `engine/Cargo.toml`, used only through `euc_audio_codec`; building it needs cmake. MPL-2.0 crates are allowed unmodified; `symphonia` is used only by the asset pipeline's importers.

Every third-party crate version is recorded in the cargo-vet store, `engine/supply-chain/`, and `xtask ci` fails on one that is not. An exemption records that nobody audited the version; never describe it as an audit or a review. A crate's line is its major and minor version; for `0.0.z` every version is its own line.

| Change | Who may admit it | Record |
|---|---|---|
| Patch bump within a recorded line, same criteria | An agent, in the PR that makes the bump; the PR gives each version's publish date, at least 7 days old unless it fixes a published advisory | Exemption, `notes = "patch: <reason>"` |
| New major or minor line of a recorded crate, or stronger criteria for a recorded version | A person, or a delegated ruling | Exemption, `notes = "line: reviews/<file>.md"` |
| New crate, direct or transitive | A delegated ruling, or a person | Exemption, `notes = "new: reviews/<file>.md"`, or that person's audit in `audits.toml` |

Any version change to `ml-kem`, `module-lattice` or `keccak` still needs a person's review. Only the person who did an audit records it. Agents may run `cargo vet` `check` (always `--locked`), `suggest`, `inspect`, `diff`, `explain-audit`, `add-exemption`, `prune` and `fmt`, and never `certify`, `trust`, `import`, `regenerate`, `renew`, `record-violation` or a second `init`. `baseline.txt` never changes. Ruling: reviews/build48-ruling.md; how to record a bump: `CONTRIBUTING.md`.

WebTransport is decided: wtransport (MIT OR Apache-2.0) with the ring provider, used only through the gateway `service` crate; quinn only under it. Ruling: reviews/tran35-crate-ruling.md.

TLS is decided: `rustls` with the `ring` provider, used only through `euc_tls`, with `rustls-platform-verifier` for certificate checks and `rcgen` for self-signed server and test certificates; `aws-lc-rs` is banned, and `webpki-root-certs` (CDLA-Permissive-2.0, wasm32 only) has a licence exception. Post-quantum key exchange is decided: `euc_tls` offers X25519MLKEM768 (RFC 10024) first, built on the ring provider with its ML-KEM-768 half from RustCrypto `ml-kem` (Apache-2.0 OR MIT), features `zeroize` and `hazmat` only, used only through `euc_tls` and only inside the hybrid; `ml-kem` has never been independently audited, so a change to its locked version is a crypto change for a person's review, and it is revisited when ring or rustls' ring provider gains ML-KEM, an independent audit is published, or a RustSec advisory names it. aws-lc-rs and `rustls-post-quantum` stay banned. Ruling: reviews/tran48-ruling.md. Protobuf is decided: `prost` in `euc_online` and `euc_online_svc`, with generated code checked in and regenerated by `cargo run -p xtask -- proto` (no `protoc`). No crate a game client or dedicated server links may link an async runtime (`tokio`, `async-std`, `smol`, `async-executor`, `async-io`, `zruntime`); `xtask check-server` enforces it. The one exception is AccessKit's Linux adapter (`accesskit_unix`, `async-executor`/`async-io`), in clients only (Ollie, 2026-12-23); `xtask check-server` refuses any other path. New crates are pinned to a minor line in `engine/Cargo.toml` and `Cargo.lock` holds the exact versions; `=` pins are kept for crates whose output bytes are goldens (zstd, opus, parry3d, font8x8, wasmi). Ruling: reviews/p3b-crates-tran04-decision.md.

Desktop gamepads are decided: SDL3 (Zlib), joystick, HIDAPI and sensor subsystems only, built from source by `sdl3-sys` (cmake), used only through `euc_platform`'s `gamepads` feature; `gilrs` is a macOS-only dependency (`gamepads-gilrs`) until PLAT-13 runs SDL there; Linux and Windows link none (PLAT-11).

Clipboard is decided: arboard 3.7 (MIT OR Apache-2.0), default features off, only through `euc_platform`'s `window` feature; never in a server. Ruling: reviews/plat07-ruling.md.

The system's language is decided: sys-locale 0.3 (MIT OR Apache-2.0), default features off, only through `euc_platform`'s `window` feature; never in a server; a browser build reads `navigator.languages` through `web-sys` instead. Ruling: reviews/p5/parallel-batching-ruling.md.

Screen readers are decided: AccessKit (`accesskit` MIT OR Apache-2.0, `accesskit_winit` Apache-2.0), used only through `euc_platform`'s `accessibility` feature, with the Windows, macOS and Linux adapters only (`accesskit_unix` with `async-io`, never `tokio`); no server links it. An AccessKit release that moves to zbus's `zruntime` needs a new answer from Ollie. Rulings: reviews/ui12-ruling.md, reviews/ui28-ruling.md.

Localisation is decided: ICU4X (`icu_plurals`, `icu_decimal`, `icu_locale`, 2.4 line, Unicode-3.0, already allowed) with compiled CLDR data, only through `euc_ui_core`; messages are MessageFormat 2 with an in-house parser; Fluent is not used. Ruling: reviews/ui11-ruling.md.

The WASM sandbox is decided: `wasmi` (MIT OR Apache-2.0), an interpreter, at the exact version pinned in `engine/Cargo.toml`, used only through `euc_script_wasm` with `portable-dispatch` and without SIMD; `wasmparser` checks every module first. RustSec does not list `wasmi`'s fixes, so its changelog is read at each release. `wit-parser`, `wit-component` and `wat` are test-only. Wasmtime is not a dependency: its licence (Apache-2.0 WITH LLVM-exception) needs Ollie's approval (SCRIPT-35). Ruling: reviews/script07-ruling.md.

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

It runs format, clippy, every test, the determinism double run, and the layer, server, settings, build plan and budgets checks, then cargo-deny 0.20 or newer, the vet store check and cargo-vet 0.10.5; both cargo tools must be installed (`--allow-missing deny` or `--allow-missing vet` skips one and the last line says so). GitHub Actions is off for this repository, so these runs are the only checks. Ollie's rule (2026-12-23): before a merge, run `cargo run -p xtask -- ci --affected --test-jobs 4` after `git fetch origin main`, which runs every step but limits the main test step to the crates the change can reach; the full `cargo run -p xtask -- ci --test-jobs 4` runs once a day on main, and what it finds broken is fixed or reverted within the day. A test that fails with `--test-jobs` is a failure: run it alone at the same commit, and if it passes there, file it and fix it (`reviews/build51-ruling.md`). `CONTRIBUTING.md` lists the system packages Linux needs, and the cmake every platform needs for libopus, and how to run the gate in a cloud container. `docs/agents.md` ("Several agents at once") says how parallel agents split and merge work.
