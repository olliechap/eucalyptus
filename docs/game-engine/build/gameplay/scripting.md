# Scripting build spec (`euc_script`)

| | |
|---|---|
| Module spec | [gameplay/scripting.md](../../modules/gameplay/scripting.md) |
| Crates | `euc_script` (L4); `euc_script_hot`, `euc_script_wasm`, `euc_script_graph` and `euc_script_bindgen` are specified, not built |
| Level now | v1 partial: visual-script graphs with an interpreter, cdylib reload |
| Next level | plugin ABI, reload and migrations (M1), debugger (P3a), bindgen and the Rust back end (P4), WASM sandbox and mods (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 6,007 lines, 27 tests: `ScriptGraph` RON assets, `GraphCompiler` to `GraphProgram`, `ScriptHost`
  with an op budget per tick, the node set (events, flow, variables, maths, host get/set/call),
  `world.wind`, reload keeping matching variables, fault policies, the cdylib reload with an ECS
  RON snapshot.
- `host.rs` reads `Instant::now` three times to time programs (BUILD-04 routes it through an
  injected clock or diagnostics scope).
- SCRIPT-01 (review): the `GamePlugin` ABI with `export_plugin!`, a build fingerprint and header
  check before any plugin code runs, and the full swap (load first, snapshot by name, fresh
  world, register, restore; rollback on a panicking `register`), tested on a fixture crate.
- SCRIPT-02 (review): `src/migrate.rs` migrates reflected components on a swap (renames, added
  defaults, declared removals, `script.migration_policy`) and reports lossy ones.
- **Missing:** WASM, `#[script_api]` and bindgen, the Rust back end, the `HotReload` watcher and
  builder, migration across a real game crate's library build, the 2 s edit-to-running target on a
  game. Settings: 13 keys, 5 live.
- SCRIPT-03 (review): `DiagnosticSite` on every diagnostic, `script.graph.interpret_in_pie` read
  (`GraphBackend`), and engine-mcp's `script_compile`, `script_errors` and `script_reload`.
- SCRIPT-04 (review): `src/debug.rs`, breakpoints on nodes, pause and step on the tick boundary,
  pin values from `GraphProgram::pin_registers`, and the serde `DebugRequest`/`DebugResponse`
  protocol through `ScriptHost::debug`. No agent tool serves it yet.

## Work packages

### SCRIPT-01 Plugin ABI and fast full-swap reload

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

**Goal.** Game crates load as `GamePlugin`s through `register`/`unregister`, and a full swap
(fingerprint, snapshot by type path, unload, load, restore) takes under 2 s on a small game crate.

**Read first.** Module spec task slicing steps 2 and 3; `src/host.rs`.

**Tests.** The hot reload integration suite subset; a timing row (recorded, not a hard gate on
shared machines).

**Done when.** `cargo test -p euc_script`; `cargo run -p xtask -- ci`.

**Review.** A failed load keeps the old plugin running.

### SCRIPT-02 Migrations on reload

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | SCRIPT-01, REFL-02 | review |

**Goal.** Reload migrates component state across added, removed and renamed fields using reflection,
following `script.migration_policy`.

**Tests.** Add, remove and rename field tests on a fixture crate.

**Done when.** `cargo test -p euc_script`; `cargo run -p xtask -- ci`.

**Review.** Lossy migrations are reported, never silent.

### SCRIPT-03 Diagnostics, settings and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** Graph-level errors get their own diagnostic kind (no fake node), `script.graph.interpret_in_pie`
is read, and `script.*` tools compile a graph, list errors and reload.

**Tests.** `graph_level_error_has_no_node`; settings test; contract tests.

**Done when.** `cargo test -p euc_script -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Error messages name node and pin where there is one.

### SCRIPT-04 Graph debugger

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | SCRIPT-03 | review |

**Goal.** Breakpoints on nodes, stepping on the tick, and pin values over a protocol the studio's graph
view and agents use.

**Tests.** `breakpoint_pauses_at_node`, protocol round trip.

**Done when.** `cargo test -p euc_script`; `cargo run -p xtask -- ci`.

**Review.** Debugging never changes results (same hash with and without).

### SCRIPT-05 `#[script_api]` and bindgen

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | REFL-07 | todo |

**Scope.** `euc_script_bindgen`: schemas and docs, then WIT, then node descriptors from `#[script_api]`.
Gate: goldens.

**Spec.** Task slicing step 5.

### SCRIPT-06 Rust back end for graphs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | SCRIPT-05 | todo |

**Scope.** `emit_rust` so shipped graphs compile to Rust. Gate: graph equivalence corpus.

**Spec.** Task slicing step 10.

### SCRIPT-07 WASM sandbox

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | SCRIPT-05 | todo |

**Scope.** `euc_script_wasm` with link-time capabilities, limits, fuel and deterministic mode. Gate:
the sandbox security suite and determinism test.

**Spec.** Task slicing steps 6 and 8.

### SCRIPT-08 Batched query views

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | SCRIPT-07 | todo |

**Scope.** Batched ECS views for WASM modules (an `unsafe` boundary with a person's review). Gate: Miri
where possible, robustness tests, perf.

**Spec.** Task slicing step 7.

### SCRIPT-09 WASM back end, mod loader and trial pipeline

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | SCRIPT-07, SCRIPT-06 | todo |

**Scope.** Graphs to WASM, the mod loader, the trial-then-promote pipeline for agent-written code.

**Spec.** Task slicing step 11.

### SCRIPT-10 Function-level patching

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | SCRIPT-01 | todo |

**Scope.** Body-only reload in under 0.5 s.

**Spec.** Task slicing step 12.

### SCRIPT-11 v3: console AOT and signed UGC

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | SCRIPT-09 | blocked: decision (needs a devkit and NDA) |

**Scope.** AOT for consoles, signed UGC distribution, load-order resolution, an external security
audit.

**Spec.** Task slicing step 13; Evolution path v3.

### SCRIPT-12 Move the `script_*` agent surface into `euc_script`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | review |

**Scope.** The `script_*` tools live in `euc_engine_mcp/src/script.rs` today. Move them into `euc_script`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

## Module rules for implementers

1. A failed reload or compile keeps the last good program running.
2. Scripts reach the engine only through declared bindings.
3. Deterministic mode uses fuel, never time.
