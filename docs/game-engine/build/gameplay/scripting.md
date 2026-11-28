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
- SCRIPT-02 (done): `src/migrate.rs` migrates reflected components on a swap (renames, added
  defaults, declared removals, `script.migration_policy`) and reports lossy ones.
- **Missing:** WASM, `#[script_api]` and bindgen, the Rust back end, the `HotReload` watcher and
  builder, the 2 s edit-to-running target on a game. Migration across a library build of the
  fixture game crate is SCRIPT-16 (review). Settings: 13 keys, 5 live.
- SCRIPT-03 (review): `DiagnosticSite` on every diagnostic, `script.graph.interpret_in_pie` read
  (`GraphBackend`), and engine-mcp's `script_compile`, `script_errors` and `script_reload`.
- SCRIPT-04 (done): `src/debug.rs`, breakpoints on nodes, pause and step on the tick boundary,
  pin values from `GraphProgram::pin_registers`, and the serde `DebugRequest`/`DebugResponse`
  protocol through `ScriptHost::debug`. No agent tool serves it yet.
- SCRIPT-18 (review): `src/reflected.rs`, `HostBindings::add_reflected` and `add_registry`:
  graphs call `#[script_api(call)]` functions through `FnInfo::call`, keyed by path.

## Work packages

### SCRIPT-01 Plugin ABI and fast full-swap reload

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** Game crates load as `GamePlugin`s through `register`/`unregister`, and a full swap
(fingerprint, snapshot by type path, unload, load, restore) takes under 2 s on a small game crate.

**Read first.** Module spec task slicing steps 2 and 3; `src/host.rs`.

**Tests.** The hot reload integration suite subset; a timing row (recorded, not a hard gate on
shared machines).

**Done when.** `cargo test -p euc_script`; `cargo run -p xtask -- ci`.

**Review.** A failed load keeps the old plugin running.

Fixed (the done sweep's code read, `reviews/done-sweep/batch3-ruling-a.md` A1): PR #521. A refused
first load and a failed rollback replace the world before the plugin's library drops, the
`load_plugin` doc no longer says "nothing changes", and the `late-panic` fixture is loaded first.
Tests: `a_first_load_that_registers_then_panics_leaves_no_code_behind`,
`a_first_register_that_panics_late_leaves_none_of_its_code_in_the_world` and
`a_rollback_whose_register_panics_leaves_no_plugin_and_none_of_its_code`. SCRIPT-13 carries the
plugin-loading hardening items and SCRIPT-14 the library lifetime guards the fix's review found
(`reviews/script01-pr521-review.md`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/script01-pr521-review.md` S1 to S12, which closes `reviews/done-sweep/batch3-ruling-a.md` A1, with SCRIPT-14 filed; record `reviews/done-sweep/SCRIPT-01.md`; merged in #521 (8ed6074f), with its logs `ci-logs/script01-pr521-ci-f61bde43.log`, `ci-logs/script01-pr521-dbg-f61bde43.log`, `ci-logs/script01-pr521-bite-f61bde43.log`, `ci-logs/script01-post521-targeted-8ed6074f.log` and main's full ci after it, `ci-logs/done-sweep/main-ci-adc5c164.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### SCRIPT-02 Migrations on reload

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | SCRIPT-01, REFL-02 | done |

**Goal.** Reload migrates component state across added, removed and renamed fields using reflection,
following `script.migration_policy`.

**Tests.** Add, remove and rename field tests on in-process fixture plugins (`ScoreGame`); a real game crate's library build is SCRIPT-16 (`reviews/done-sweep/batch17-ruling-b.md` B1).

**Done when.** `cargo test -p euc_script`; `cargo run -p xtask -- ci`.

**Review.** Lossy migrations are reported, never silent.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B1, with its doc fixes and SCRIPT-16 filed (P4m); record `reviews/done-sweep/SCRIPT-02.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### SCRIPT-03 Diagnostics, settings and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** Graph-level errors get their own diagnostic kind (no fake node), `script.graph.interpret_in_pie`
is read, and `script.*` tools compile a graph, list errors and reload.

**Tests.** `graph_level_error_has_no_node`; settings test; contract tests.

**Done when.** `cargo test -p euc_script -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Error messages name node and pin where there is one.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch3-ruling-a.md` A2; record `reviews/done-sweep/SCRIPT-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### SCRIPT-04 Graph debugger

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | SCRIPT-03 | done |

**Goal.** Breakpoints on nodes, stepping on the tick, and pin values over a protocol the studio's graph
view and agents use.

**Tests.** `breakpoint_pauses_at_node`, protocol round trip.

**Done when.** `cargo test -p euc_script`; `cargo run -p xtask -- ci`.

**Review.** Debugging never changes results (same hash with and without).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-a.md` A7; record `reviews/done-sweep/SCRIPT-04.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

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
| P3a | S | — | done |

**Scope.** The `script_*` tools live in `euc_engine_mcp/src/script.rs` today. Move them into `euc_script`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_script --features tools`; `cargo test -p euc_engine_mcp --test contract`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-a.md` A8, with the Done when line added; record `reviews/done-sweep/SCRIPT-12.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### SCRIPT-13 Plugin loading soundness hardening

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | SCRIPT-01 | done |

**Goal.** Close four soundness and fingerprint gaps in plugin loading. Off the P3b → P4 gate. Filed
by the SCRIPT-01 done ruling (`reviews/done-sweep/batch3-ruling-a.md` A1).
- (a) `euc_platform::DynLib::create_plugin` (`lib.rs`:330) is a safe `pub fn` whose doc puts two
  safety duties on its caller: "drop it before `self`" (:325) and "names one `T` per ABI version"
  (:329); the SAFETY comment at :354 leans on that doc. Return an owning type that drops the box
  before the library and make the `T` pairing unforgeable, or make it `unsafe fn` with a
  `# Safety` section.
- (b) `ScriptHost::plugin` (`euc_script/src/plugin.rs`:173) returns the plugin's `name()` as
  `&'static str`, and `World::snapshot_names` (`euc_ecs/src/lib.rs`:1875) returns names a plugin
  registered as `&'static str`; both point into the library and dangle after a swap. Tie them to
  `&self`, or return `String`.
- (c) `euc_script/build.rs`:41 hashes `CARGO_MANIFEST_DIR/../../../Cargo.lock`, which for a game that
  depends on the engine by git (`docs/games.md`:19) is the engine's lock at the `rev`, not the game's
  resolved lock, so a game that updates a shared dependency keeps the same fingerprint. Hash the
  building workspace's lock, or the resolved versions of the crates host and plugin share, as the
  spec asks ("`Cargo.lock` subset of host-shared crates", `scripting.md`:459).
- (d) `plugin.rs`:8 and `euc_platform/src/lib.rs`:280 say the header is "read before any of its code
  runs"; `dlopen` runs the library's initialisers first. Reword as "before the host calls into it".

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (native plugins and hot reload).

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_script -p euc_platform`; `cargo run -p xtask -- ci`.

**Built (review).** (a) `DynLib::create_plugin` takes the library by value and returns a `PluginInstance<T>`, which holds the box and the library in that field order, so the box always drops first; it also calls a third symbol, `fn() -> &'static str` (`PLUGIN_TYPE_NAME_SYMBOL`, exported by `export_plugin!`), and refuses a library whose `type_name::<T>()` differs from the host's, so a caller cannot pair a header with another `T`. `PLUGIN_ABI` is 2. `LoadedPlugin` is a `Static` box or a `Library` instance. (b) `ScriptHost::plugin` returns `(&str, u32)` borrowed from the host and `World::snapshot_names` yields `&str` borrowed from the world. (c) `build.rs` hashes the `Cargo.lock` of the workspace being built, found from `OUT_DIR` upward, falling back to the lock beside the checkout. (d) The docs say the header is read before the host calls into the library. Test: `library_with_wrong_fingerprint_is_refused_and_nothing_changes` gains a library whose header matches and whose type name does not; `tests/plugin_reload.rs` loads, swaps and refuses the real fixture library at ABI 2.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-b.md` B6 (a full read), with the Done when line added; record `reviews/done-sweep/SCRIPT-13.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### SCRIPT-14 Plugin library lifetime guards

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | SCRIPT-01 | review |

**Goal.** Make a plugin library's unload explicit, so no implicit drop can unmap code a world still
holds. Off the P3b → P4 gate: all of it is development hot reload, shipping links plugins
statically, and no current host breaks these rules. Filed by the review of the SCRIPT-01 fix
(`reviews/script01-pr521-review.md`, S11). Item 1 covers most of SCRIPT-13 (a)'s owning type; one
PR may do both WPs.
1. Unloading is explicit. `LoadedPlugin` gets an `unload(self)` that the paths which have just
   replaced the world call (the refused first load, the successful swap, the refused swap, the
   failed rollback and `unload_plugin` in `euc_script/src/plugin.rs`). Its `Drop` drops the box and
   leaks the library. An implicit drop then cannot unmap code a world may hold: a panic of either
   `std` unwinding out of a load, swap or unload (from the world setup, `migrate_snapshot` or a
   component's `Deserialize`), a host dropped before its world, or a future `?`. Tests: a world
   setup that panics during a refused load, caught, after which the world runs (static plugin), and
   the same with a real library.
2. Remove the caller's duty from the `load_plugin` doc ("call `unload_plugin`, or drop the world,
   before dropping the host") once item 1 makes it a leak and not undefined behaviour.
3. `unload_plugin` takes its snapshot before it takes the plugin. Today an `Err` from
   `snapshot_ron` would drop the library with the world untouched; `snapshot_ron` cannot fail
   today, so the hole is latent.
4. The library test asserts the `late-panic` library is unloaded after the refusal
   (`dlopen(path, RTLD_NOLOAD)`), on Linux and macOS, skipped with a printed reason where the
   loader pins the library. Without it the test passes vacuously on a machine whose loader keeps
   the library mapped.
5. Allocator identity. What a plugin allocates the host frees, which is sound only while both use
   the same allocator. The build fingerprint covers whether the host installs a global allocator,
   or `load_plugin` refuses when the host's allocator is not `System`. A shared-allocator design is
   a spec question for a person, not this WP.
6. `ScriptHost::unload(id)` on the native module's id (`host.rs`) unloads the plugin through
   `unload_plugin`, or refuses. Today it clears the module record and leaves the plugin running.
7. The `GamePlugin` doc says a plugin starts no thread that outlives `unregister`.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (native plugins and hot reload).

**Built (review).** (1) `euc_platform::PluginInstance` holds its box and library in `ManuallyDrop`: its `Drop` drops the box and leaks the library, and `unload(self)` drops the box and then unmaps the library. `LoadedPlugin::unload` calls it, and only the five paths that have just replaced the world call that: the refused first load, the swap (old library), the refused swap (new library), the failed rollback and `unload_plugin`. An unwind out of a load, swap or unload, or a host dropped before its world, now leaks the library. `PluginInstance::unload` is an `unsafe fn` whose `# Safety` section says to call it only once nothing the value made is alive, so no crate that may not hold `unsafe` can unmap a library (review N1). README §7.3 allows `unsafe` in `euc_script` at the host boundary, so the crate went from `forbid` to `deny(unsafe_code)` with one `#[allow(unsafe_code)]`, on `LoadedPlugin::unload`, whose `// SAFETY:` comment gives why its callers meet the contract; the library tests in `tests/plugin_reload.rs` exercise it. `#[doc(hidden)]` on a safe fn was the other choice; the rules allow the `unsafe fn`, which the compiler enforces. (2) The `load_plugin` doc no longer puts a duty on the caller; the module doc and the spec name the leak. (3) `unload_plugin` snapshots before it takes the plugin. (4) `DynLib::is_loaded(path)` (`dlopen` with `RTLD_NOLOAD`, Linux, Android and macOS, `None` elsewhere); the example host prints it after the refusal and `a_first_load_that_registers_then_panics_leaves_no_code_behind` asserts the late library is unmapped on Linux, and skips with a printed reason where the loader keeps it mapped or cannot say. (5) `load_plugin` and `swap_plugin` refuse every library when the process's global allocator is `euc_memory::EucAllocator` (one allocation on the calling thread moves its counters, which nothing else moves). Any other non-system global allocator cannot be detected; the module doc says such a host must not load libraries. (6) `ScriptHost::unload(id)` on the running plugin's module returns the new `ScriptError::PluginNeedsWorld` and leaves the plugin running; a module left by `load_game` is still removed. (7) The `GamePlugin` doc says a plugin starts no thread that outlives `unregister`. Tests: `a_world_setup_that_panics_during_a_refused_load_leaves_a_world_that_runs` (static), `an_unwinding_load_and_a_dropped_host_leak_the_library_and_the_world_runs` (the real `late-panic` and v1 libraries: both stay mapped and their worlds run), `unload_by_module_id_refuses_the_running_plugin`, `a_host_on_the_engine_allocator_refuses_plugin_libraries` (`tests/plugin_allocator.rs`, a test binary on `EucAllocator`) and `euc_platform`'s `is_loaded_sees_a_mapped_library_without_loading_one`. Bite runs: with `PluginInstance`'s `Drop` unmapping the library the unwinding test fails; with the refused first load dropping instead of unloading the library, the first-load test fails on its `RTLD_NOLOAD` line.

### SCRIPT-15 Names that outlive a plugin library

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | SCRIPT-13 | done |

**Goal.** Filed by the review of PR #559 (`reviews/p3b-batch1-pr559-review.md` P4). SCRIPT-13 made
`LoadedPlugin::plugin()` and `snapshot_names` borrow, but `GamePlugin::name` and the `World`
accessors `component_name`, `reflected_names`, `system_names`, `system_timings` and `conflicts`
still return `&'static str`, which for a library plugin points into its mapped code. A caller that
keeps one past an unload reads unmapped memory. Return borrowed or owned names, or copy each
library name into the host when it is registered.

**Tests.** A name taken from a library plugin's world is still readable after the library is
unloaded.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (native plugins).

**Built (review).** The world copies each name into the heap when it is registered, and the five accessors keep their `&'static str`: `euc_ecs`'s private `intern` keeps one leaked copy per distinct text, in a `Mutex<BTreeSet>`, and the registry, reflected-component, reflected-resource, snapshot-codec and system entries store that copy (`register_component`, `register_reflected`, `register_reflect`, `register_reflect_resource`, `push_system` and `add_system_between`). A library calls its own copy of `euc_ecs`, so its copies come from its own set, but they live on the heap, which an unload does not unmap; each library load adds at most one copy per name. Copying was chosen over borrowed or owned returns because those accessors, `reflected_path`, `reflected_resource_path` and `last_plan` hand names to about 25 callers across nine crates, some of which keep them, and a borrowed name would have changed every signature while the copies are bounded and paid once per name. `GamePlugin::name` now returns `&str`, borrowed from the plugin (an implementation may still return `&'static str`); this change went in with SCRIPT-14's commit. Tests: `names_taken_from_a_library_plugins_world_outlive_the_library` (`tests/plugin_reload.rs`: the example host takes the system name, its timing name and every component name from v1's world, unloads v1, checks it is unmapped on Linux, then prints them; it fails with the copy disabled) and `euc_ecs`'s `registered_names_are_the_worlds_own_copies`. Not covered, being outside the five accessors: `reflected_info` and `reflected_resource_info` return the library's `&'static TypeInfo`, `SystemDesc::reads`/`writes` and the system anchors stay library slices, and query access names come from `type_name` in the library.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #12; record `reviews/done-sweep/SCRIPT-15.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### SCRIPT-16 Migrations across a dylib fixture crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | SCRIPT-02 | review |

**Goal.** Off the P3b → P4 gate. Filed by the SCRIPT-02 done ruling (`reviews/done-sweep/batch17-ruling-b.md` B1). It owns the build
spec's Missing item "migration across a real game crate's library build". The fixture game crate
gains a reflected component whose field is renamed, added and removed between builds, and
`full_swap` asserts the `PluginReport::migrations` entry and the migrated values.

**Tests.** As the Goal.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (hot reload).

**Built (review).** The fixture game crate (`fixtures/plugin`, a `cdylib` that `tests/plugin_reload.rs` builds beside the example host with `EUC_FIXTURE_VERSION`) gains a reflected `Lap` pinned to the path `script_fixture_plugin::Lap`. Builds other than `2` register `{ count: i64, label: String }` and seed `count` 1, 2 and 3 with `label` "lap"; build `2` registers `{ laps: i64 (renamed_from "count"), best: i32 (default) }` with `label` declared removed. The example host prints each entity's `Lap` through `World::get_value` before and after the swap, and each `PluginReport::migrations` entry. `full_swap_keeps_state_and_refuses_a_bad_library` asserts the swap restores two columns (`Score` and `Lap`), the single migration `script_fixture_plugin::Lap renamed=count>laps added=best removed=label lossy=true`, and the migrated values `laps=1 best=0`, `laps=2 best=0`, `laps=3 best=0`. `names_taken_from_a_library_plugins_world_outlive_the_library` (SCRIPT-15) also reads `reflected_names` after the unload now that the fixture has a reflected type.

### SCRIPT-17 Type info and system access that outlive a plugin library

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | SCRIPT-15 | todo |

**Goal.** Filed by the delegated review of PR #695 (`reviews/p4m-b5-pr695-review-a.md` N2). SCRIPT-15 copies registered names into the world, but `reflected_info` and `reflected_resource_info` still return the library's `&'static TypeInfo`, `SystemDesc::reads`/`writes` and the anchors still point into the library, and query `type_name`s come from it too. UI bindings and tools could keep a `TypeInfo` across a swap and read unmapped memory. Copy or intern them at registration, or return owned or borrowed views, as SCRIPT-15 did for names.

**Tests.** A `TypeInfo` and a system's access names taken from a library plugin's world are still readable after the library is unloaded.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (native plugins).

### SCRIPT-18 Graph host calls through reflected functions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-17 | review |

**Goal.** A game adds a function it marked `#[script_api(call)]` to its `HostBindings` in one
call, and graphs call it through `host.call` with no hand-written `HostFn` closure: the node's
pins come from the function's `FnInfo`, the compiler's type check reads them, and the
interpreter runs `FnInfo::call` with the host context lent as `ContextSlot`s. A graph keys the
node by the function's stable path, so it loads across rebuilds and registration orders. With
that, `script.graph.interpret_in_pie` reaches every callable script API function whose
parameters a graph can carry. Filed by REFL-17.

**Read first.** Module spec "Visual scripting" and "API surface"; this build spec's SCRIPT-03
and SCRIPT-04. Reflection build spec REFL-07 and REFL-17 (Built paragraphs);
`euc_reflect/src/function.rs` (`FnInfo`, `ParamInfo`, `Pass`, `Receiver`, `FnId`, `path`),
`euc_reflect/src/call.rs` (`CallFrame`, `ContextSlot`, `CallError`, `FnInfo::call`),
`euc_reflect/src/registry.rs` (`TypeRegistry::functions`, path order), and the primitive and
`Option` `Reflect` impls in `euc_reflect/src/lib.rs`; `Entity`'s in `euc_ecs/src/lib.rs`.
`euc_script/src/api.rs` (`ScriptApi`, `ApiItem`, `HostBindings`, `Binding`),
`src/nodes.rs` (the `host.call` shape), `src/compile.rs` (`host_call`, the source map),
`src/interp.rs` (`IrOp::HostCall`, `Scratch`, `item_error`).

**Change.** `euc_script` only: new `src/reflected.rs` (the type mapping, the converters, the
bound function), `Binding::Reflected` and the `add_reflected*` calls in `src/api.rs`, the call
path and node location of op errors in `src/interp.rs`, the exports in `src/lib.rs`, and
`tests/reflected_calls.rs` and `tests/reflected_alloc.rs` (its own binary: it installs a counting
allocator). No reflection crate changes: everything goes through `euc_reflect`'s public API.
The agent tool is SCRIPT-19.

**API.**

```rust
/// The one map from a reflected type to a pin type; `None` is a type no graph can carry.
pub fn reflected_pin_type(info: &TypeInfo) -> Option<PinType>;

/// Lends the host's values to one reflected call: calls `call` once with the slots.
pub type LendContext<C> = fn(&mut C, &mut dyn FnMut(&mut [ContextSlot<'_>]));

impl ApiItem {
    /// The catalogue entry of a reflected function, named by its path; refused as below.
    pub fn from_reflected(info: &'static FnInfo) -> Result<ApiItem, ScriptError>;
}

impl<C> HostBindings<C> {
    /// Adds a `#[script_api(call)]` function, lending `C` itself as the one context slot.
    pub fn add_reflected(&mut self, info: &'static FnInfo) -> Result<(), ScriptError>
    where C: 'static;
    /// The same, with the host's own lender (a world, resources, `C`'s parts).
    pub fn add_reflected_with(&mut self, info: &'static FnInfo, lend: LendContext<C>)
        -> Result<(), ScriptError>;
    /// Every callable function in `registry`, in path order; returns the refused ones.
    pub fn add_registry(&mut self, registry: &TypeRegistry, lend: LendContext<C>)
        -> Vec<(String, ScriptError)>;
}
pub fn lend_self<C: Any>(ctx: &mut C, call: &mut dyn FnMut(&mut [ContextSlot<'_>]));
```

**Steps.**
1. Pin types, in one place (`reflected_pin_type`): `bool` is `Bool`; `i32`, `i64`, `u8`,
   `u16`, `u32` are `Int`; `f32`, `f64` are `Float`; `Entity` and `Option<Entity>` are
   `Entity`. Every other type (text, lists, structs, enums, `Vec3`, which is not reflected) is
   refused. Each parameter and the return get a converter chosen once, when the function is
   added, so a call does no lookups.
2. Adding refuses, with `ScriptError::Binding` naming the function and the reason: a function
   not marked `call`; a method with `self` (a graph has no pin for a receiver); a `&mut T`
   parameter (no pin writes back); a parameter or return of an unmapped type; a parameter
   named `in` (the exec pin). Nothing is added on a refusal.
3. The catalogue item: named by `FnInfo::path` (the stable name; `FnId` is its hash), stability
   from the `stability` attr, docs from the doc comment, a pure node (no exec pins) when the
   function carries `attr(pure)`. Replacing an item of the same name works as for `function`.
4. The call: the interpreter's `HostCall` converts each argument into the reused scratch
   buffer of reflection values, has the binding's lender lend the slots, builds a `CallFrame`
   over them and calls `FnInfo::call`, then converts the result to the node's pin type. An
   `Int` that does not fit an `i32`, `u8`, `u16` or `u32`, and no entity for an `Entity`
   parameter, are errors before the function runs; a `CallError` becomes the error's text
   (for `Failed`, the function's own message). Both go through the fault policy like a
   `HostFn`'s `Err`, never a panic.
5. Node location: an op that fails reports `node <id>:` first, from the program's source map,
   for every op (a reflected call, a closure, a property).
6. `add_registry` walks `TypeRegistry::functions` (a `BTreeMap` by path), so the catalogue's
   order follows the registry's path order and does not depend on registration order.
   Functions not marked `call` are skipped silently (they are listed, not callable); every
   other refusal is returned.

**Tests.** `tests/reflected_calls.rs` over generic fixtures: `a_reflected_function_runs_in_a_graph`,
`pins_come_from_the_fn_info`, `a_pure_reflected_function_has_no_exec_pins`,
`the_type_check_refuses_a_wrong_pin`, `unsupported_functions_are_refused_when_added`,
`a_failed_call_faults_with_the_node`, `an_int_out_of_range_faults_before_the_call`,
`context_is_lent_by_the_host`, `entities_cross_the_call`,
`a_saved_graph_loads_across_registration_orders` (RON round trip, bindings built in another
order with other functions around), `the_registry_adds_in_path_order`.
`tests/reflected_alloc.rs`: `a_reflected_call_with_numbers_allocates_nothing` (steady-state
ticks of a graph that calls one).

**Settings.** None. `script.graph.interpret_in_pie` is unchanged.

**Done when.** `cargo test -p euc_script`; `cargo run -p xtask -- ci`.

**Review.** No per-call allocation for number arguments; refusals at add time, not at call
time; the graph names the function by path; no panic on any call failure; nothing in a
reflection crate.

**Built (review).** `src/reflected.rs` holds the one type map (`reflected_pin_type`) and a
converter per parameter and return, chosen when the function is added; `HostBindings` gains
`add_reflected` (lends `C` itself through `lend_self`), `add_reflected_with` (the host's own
`LendContext<C>`, a plain `fn` that calls the frame's closure once with the slots it lends, so a
host lends a world, resources or parts of `C` without allocating) and `add_registry` (every
`call` function of a `TypeRegistry`, in its path order, returning the refused ones);
`ApiItem::from_reflected` builds the catalogue item alone, for tools that check graphs without
bindings. The item is named by `FnInfo::path`, so a graph's `host.call` node stores the stable
path (`FnId` is its hash) and nothing positional: the binding index is resolved by name when a
module loads, as for closures. Choices: (1) the functions go on `HostBindings`, not
`ScriptApi`, because the call needs the bound thunk and lender, and `ScriptApi` stays the
serializable catalogue; (2) refused at add time: not `call`, a method with `self`, a `&mut`
parameter, a parameter named `in`, a type no pin carries, and `attr(pure)` with no return;
(3) `attr(pure)` marks a pure node, since `#[script_api]` has no `pure` argument and adding one
would touch the reflection crates; (4) `u8`, `u16`, `u32` and `i32` ride on `Int` and an
out-of-range value faults before the function runs, rather than being refused, since games use
them for counts and ids; (5) every op error now starts `node <id>: ` from the source map,
closures and properties included, so a reflected call's `CallError` reaches the fault policy
with its location; `CallError::Failed` contributes only the function's own message. Tests:
`tests/reflected_calls.rs` (11, as listed) and `tests/reflected_alloc.rs` (100 ticks with a
reflected call taking an `Int`, a `Float` and a `&mut` context allocate nothing). No micro-bench:
the allocation test covers the per-call cost that matters.

Provisional on: REFL-17 (review).

Still open:
- `Vec3` has no `Reflect` impl, so a reflected function cannot take or return one yet; text,
  lists and structs have no pin type at all. Either grows the map in `reflected.rs` only.
  (REFL-19, review, adds `Vec3`; rotation and transform pins are SCRIPT-20.)
- Methods with `self` and `&mut` parameters are refused: a receiver pin type and write-back
  output pins are follow-ups if games need them.
- An `Entity` argument allocates its text id on each call (that is how reflection carries one).
- `ScriptApi::check_compat` compares reflected items like any other; it does not yet read
  `FnInfo::signature` or `since`.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) "Visual scripting"; reflection
build spec REFL-17.

### SCRIPT-19 An agent tool that calls a script API function

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REFL-17 | todo |

**Scope.** Filed by REFL-17. A `script_call` tool in `euc_script`'s agent surface (beside the
`script_*` tools SCRIPT-12 moved there) calls a function registered in a headless session's
`TypeRegistry` by path or id, with JSON arguments built into `Value`s by each parameter's
`TypeInfo`, the session's world and resources lent as context, and returns the result's `Value`
as JSON or the `CallError`. Write access (`world.write`); only functions marked `call`, and only
`Stable` or `Experimental` ones unless the session allows `Internal`.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) agent surface;
[engine-mcp](../../modules/ai-tooling/engine-mcp.md) "Where module surfaces live"; reflection
build spec REFL-17.

### SCRIPT-20 Rotation and transform pins

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-19 | todo |

**Scope.** Filed by REFL-19. Graphs have one vector pin (`Vec3`) and no rotation or transform
pin, so a reflected function that takes or returns an `euc_math::Quat` or `Transform` is refused
when added, though both now reflect. Decide which pins the graph gains (a `Quat` pin, a
`Transform` pin, `Vec2`/`Vec4`, and whether a `WorldPos` in `f64` ever reaches a graph or stays
host-side), then build each: `PinType`, `Value`, `Literal` (a RON tuple, `(x, y, z, w)` for a
quaternion, as the math spec's text form says), conversions, the debugger's `DebugValue`, core
nodes to make, break and combine them (compose, rotate a vector, from axis and angle, from Euler
degrees), and the entries in `reflected_pin_type`, with the zero-allocation call path REFL-19
set up. Graph files written before it load unchanged.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) "Visual scripting" and What to
build item 14; [math.md](../../modules/core/math.md) Data formats; reflection build spec
REFL-19.

## Module rules for implementers

1. A failed reload or compile keeps the last good program running.
2. Scripts reach the engine only through declared bindings.
3. Deterministic mode uses fuel, never time.
