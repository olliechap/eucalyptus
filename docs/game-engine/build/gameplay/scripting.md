# Scripting build spec (`euc_script`)

| | |
|---|---|
| Module spec | [gameplay/scripting.md](../../modules/gameplay/scripting.md) |
| Crates | `euc_script`, `euc_script_bindgen` and `euc_script_wasm` (L4), `euc_script_engine_api` (L5, tool); `euc_script_hot` and `euc_script_graph` are specified, not built |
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
- **Missing:** WASM events, text, lists and batched queries, a guest SDK, more engine adopters of `#[script_api]`, the `HotReload` watcher and
  builder, the 2 s edit-to-running target on a game. Migration across a library build of the
  fixture game crate is SCRIPT-16 (done). Settings: 14 keys, 10 live.
- SCRIPT-03 (review): `DiagnosticSite` on every diagnostic, `script.graph.interpret_in_pie` read
  (`GraphBackend`), and engine-mcp's `script_compile`, `script_errors` and `script_reload`.
- SCRIPT-04 (done): `src/debug.rs`, breakpoints on nodes, pause and step on the tick boundary,
  pin values from `GraphProgram::pin_registers`, and the serde `DebugRequest`/`DebugResponse`
  protocol through `ScriptHost::debug`. No agent tool serves it yet.
- SCRIPT-18 (done): `src/reflected.rs`, `HostBindings::add_reflected` and `add_registry`:
  graphs call `#[script_api(call)]` functions through `FnInfo::call`, keyed by path.
- SCRIPT-05 (done): `euc_script_bindgen` writes the schema export, a Markdown reference and
  `host.call` node descriptors from a registry; a game's test keeps its checked-in copy fresh.
- SCRIPT-22 (review): `euc_weather` and `euc_gameplay` mark their first `#[script_api]` items;
  `euc_script_engine_api` assembles the engine registry and keeps its bindgen output checked in.
- SCRIPT-21 (review): bindgen writes the WIT package `euc:game` (types, one interface per
  capability group, a `mod` world) and `check_wit` validates WIT without WASM tooling.
- SCRIPT-06 (review): `GraphCompiler::emit_rust` writes a program as Rust over the runtime the
  interpreter shares (`compiled::Frame`, `rt`); the host runs it in place of the interpreter
  when the back end asks and the fingerprint matches; `RustGraphs` keeps a game's compiled
  graphs fresh; a 200-graph equivalence corpus gates it.
- SCRIPT-24 (done): graph sets (`graphs.ron` beside the graphs), each module emitted by the
  cached cook step `euc.script.emit_rust`, `graphs.lock` and the shipping check (`xtask
  check-graphs`, run by shipping builds and `package --game`); `script_emit_rust` behind
  `ScriptSurface::with_emit_tool` (served by SCRIPT-26).
- SCRIPT-25 (review): the interpreter behind the default, dev-only `interpreter` feature; graphs
  loaded from their compiled code alone (`load_compiled`, `GraphLayout`); registers no other
  block reads kept in Rust locals, `WriteBack::All` as the development switch; the
  compiled-against-interpreted bench.
- SCRIPT-27 (review): back end version 3: the budget charged once per group of quiet ops,
  variable and host reads as typed locals, frame reads once per block, a path's blocks in one
  call; cheaper host bookkeeping; op-bound logic graphs beside the corpus. 1.3× on the corpus
  (host-bound) and 5.3 to 5.5× on op-bound graphs; SCRIPT-28 is filed for the rest.
- SCRIPT-07 (review): `euc_script_wasm` runs core WASM modules built from bindgen's WIT on
  `wasmi`: link-time capabilities, fuel, memory, table and stack limits, fault policies, one
  checked guest-memory range, no `unsafe`; a security suite, fuzz targets and a determinism
  golden. `euc_script::wit` holds the names host and bindgen share. Not cleared for strangers' mods.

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
| P4 | L | REFL-07 | done |

**Goal.** A game, or the engine, turns everything it marked `#[script_api]` and registered in a
`TypeRegistry` into checked-in, reviewable files with one library call: the JSON Schemas of the
script API's types and functions, a Markdown reference for people and agents, and the node
descriptors graph-tools lists in its palette, each the same bytes on every build, link and
registration order. A test in the game's own workspace fails when the checked-in files are not
what its code gives, and `EUC_BLESS=1` rewrites them, so a change to a `Stable` item is a
reviewed diff. The node descriptors are the pins `HostBindings::add_registry` gives a
`host.call` node (SCRIPT-18), so what the palette shows is what the type checker accepts.

Re-scoped from the outline. Schemas already exist: REFL-18's `SchemaExport` writes them, so
bindgen ships that document unchanged rather than writing a second schema writer. Rust host
shims (module spec item 2 (c)) are REFL-17's `call` thunks, generated by `#[script_api(call)]`
in the item's own crate, so bindgen writes none. WIT (item 2 (a)) moves to SCRIPT-21: it needs
the capability groups that split interfaces (`ecs-read`, `events`, ...), which no item records
yet, and a validator from the WASM tooling the module spec has not decided. The engine's own
adopters and its checked-in API move to SCRIPT-22.

**Read first.** Module spec "What to build" item 2, "One API, three execution paths", "Visual
scripting" (nodes from descriptors), "Data formats and schemas" (WIT), "Testing and acceptance
criteria" (Golden), "Task slicing" step 5, invariant 8 (generated code is never hand-edited).
Reflection build spec REFL-07, REFL-16, REFL-17 and REFL-18 (Built paragraphs):
`euc_reflect/src/function.rs` (`FnInfo`, `signature`, `signature_type`, `Stability`),
`src/script_type.rs` (`ScriptTypeInfo`), `src/schema.rs` (`SchemaExport`, the canonical
writer), `src/registry.rs` (`TypeRegistry::functions`, `script_types`, path order). This spec's
SCRIPT-18: `euc_script/src/reflected.rs` (`reflected_pin_type`, `plan`), `src/api.rs`
(`ApiItem::from_reflected`, `HostBindings::add_registry`), `src/nodes.rs` (`node_signature`,
the `host.call` shape). `docs/games.md` (a game's own workspace). `xtask/src/proto.rs` and
`euc_telemetry/tests/net_events.rs` (checked-in generated output and `EUC_BLESS`).

**Change.** A new crate `crates/gameplay/euc_script_bindgen` (layer 4, a `peers` edge to
`euc_script`, side `tool`, not shipped): `src/lib.rs` (`Bindgen`, `Generated`, `Stale`),
`src/nodes.rs` (descriptors), `src/docs.rs` (the Markdown reference), `src/json.rs` (the
canonical writer), `tests/bindgen.rs` with generic fixtures, and goldens in `tests/goldens/`.
Its rows in `engine/Cargo.toml` and `engine/layers.ron`. Dependencies: `euc_reflect`,
`euc_script`, `serde_json`; no new third-party crate. No change to `euc_script` or the
reflection crates. Outline WPs SCRIPT-21 (WIT) and SCRIPT-22 (engine adopters) in this spec.

**API.**

```rust
/// Bindgen over one registry: what it marked `#[script_api]`, at one API version.
pub struct Bindgen<'r> { /* registry, version, title */ }
impl<'r> Bindgen<'r> {
    pub fn new(registry: &'r TypeRegistry, version: ApiVersion) -> Self;
    /// The docs' heading; "Script API" by default.
    pub fn with_title(self, title: &str) -> Self;
    /// The graph catalogue: every function a graph can call, as `add_registry` adds it.
    pub fn script_api(&self) -> ScriptApi;
    /// Every function in the registry a graph cannot call, with the reason, in path order.
    pub fn refused(&self) -> Vec<Refusal>;
    pub fn schemas(&self) -> String;  // REFL-18's document, unchanged
    pub fn docs(&self) -> String;     // Markdown
    pub fn nodes(&self) -> String;    // canonical JSON, `euc.script.node_descriptors` v1
    pub fn generate(&self) -> Generated;
}
pub struct Refusal { pub path: String, pub id: String, pub reason: String }
pub struct Generated { /* files in name order */ }
impl Generated {
    pub const SCHEMAS: &'static str = "script_api.schema.json";
    pub const DOCS: &'static str = "script_api.md";
    pub const NODES: &'static str = "script_api.nodes.json";
    pub fn files(&self) -> &[(&'static str, String)];
    pub fn file(&self, name: &str) -> Option<&str>;
    pub fn write(&self, dir: &Path) -> io::Result<()>;
    /// Missing or differing files, by name; files bindgen does not write are ignored.
    pub fn check(&self, dir: &Path) -> Result<(), Stale>;
    /// `write` when `EUC_BLESS` is exactly `1`, else `check`: the call a game's test makes.
    pub fn sync(&self, dir: &Path) -> Result<(), Stale>;
}
pub struct Stale { pub dir: PathBuf, pub files: Vec<StaleFile> }  // Display: each file, then the fix
pub struct StaleFile { pub name: &'static str, pub why: StaleWhy }
pub enum StaleWhy { Missing, Differs { line: usize }, Unreadable(String) }
```

**Steps.**
1. Schemas: `schemas()` is `registry.schema_export().to_json()`, byte for byte, so the agent
   catalogue (MCP-35) and the checked-in file are one document.
2. The graph catalogue: `script_api()` walks `TypeRegistry::functions` in path order and adds
   `ApiItem::from_reflected` for each function marked `call` that it accepts; `refused()` lists
   every other function with `from_reflected`'s reason, or "not marked `call`" for one that is
   only listed. This is `add_registry`'s rule exactly, without a context type.
3. Node descriptors: one per catalogue item, in path order. Each is the `host.call` node a graph
   stores (`kind`, `params.item` = the path) with its pins from `node_signature` over a node
   built that way against `script_api()`, so the pins are the type checker's, never a second
   map. A descriptor also carries the id (`FnId`, hex), the name, a category (the owner's path
   for a method, the path without its last segment otherwise), `pure`, stability, since, doc
   and deprecation. Refused functions are listed under `refused` with their reason, so a tool
   can say why a function is missing from the palette. Pin types are `PinType::name`.
4. Docs: a Markdown reference with a generated-file banner, the API version and counts, then
   script types (kind, stability and since, deprecation, doc, the fields of a struct or the
   variants of an enum with their types and docs), then functions (the canonical signature,
   stability and since, deprecation, doc, parameters with type and passing, the return, context
   parameters, and either the graph node's pins or the reason no graph can call it). Text from
   doc comments is written as given; table cells escape `|` and newlines.
5. Canonical text everywhere: JSON with sorted keys and two-space indents (the same rules as
   REFL-18), LF line endings, one trailing newline, nothing from the clock, the host or the
   registration order.
6. Freshness: `check` compares each file with the one in `dir` and reports the first differing
   line; `sync` reads `EUC_BLESS`. `Stale`'s text names the directory, every stale file and the
   command that rewrites them. This is how a game's workspace runs bindgen: a `#[test]` in its
   own crate fills a registry with its own registration code and calls `sync` on a directory it
   checks in. There is no xtask command: the registry is filled by running the game's code
   (registration is explicit, REFL-07), which neither a build script nor the engine's xtask can
   do for a game.

**Tests.** `tests/bindgen.rs` over generic fixtures (a struct component, a resource, an event
enum, a value type; free functions over `bool`, `i32`, `i64`, `u8`, `f32`, `f64`, `Entity` and
`Option<Entity>`, a pure one, one with a context parameter, a fallible one, a deprecated one, an
internal one; refused ones: a method, a `&mut` parameter, a `String` parameter, one not marked
`call`): `the_goldens_match` (the three files under `tests/goldens/` through `sync`),
`schemas_are_the_reflection_export`, `output_does_not_depend_on_registration_order`,
`the_catalogue_is_what_add_registry_adds` (items and refusals equal `HostBindings::add_registry`
on the same registry), `descriptor_pins_are_the_type_checkers`,
`a_graph_built_from_descriptors_compiles`, `refused_functions_say_why`,
`ids_are_the_fn_ids`, `an_empty_registry_generates_empty_documents`,
`check_reports_missing_and_differing_files`, `write_then_check_is_clean`,
`files_bindgen_does_not_write_are_ignored`. Unit tests for the canonical writer and the
Markdown cell escaping.

**Settings.** None. Bindgen is a library a test calls; it reads no setting.

**Done when.** `cargo test -p euc_script_bindgen`; `cargo run -p xtask -- check-deps`,
`check-server`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.** Pins come from `node_signature`, not a copy of SCRIPT-18's map; output is the same
for any registration order; schemas are REFL-18's bytes; no new third-party crate and no change
to `euc_script` or a reflection crate; the goldens hold no game content; a game can run it from
its own workspace with no engine checkout.

**Built (review).** As above: `crates/gameplay/euc_script_bindgen` with `Bindgen`, `Refusal`,
`Generated`, `Stale`, `StaleFile`, `StaleWhy` and the `BANNER`, `NODES_FORMAT` and
`NODES_VERSION` constants; `src/nodes.rs`, `src/docs.rs`, `src/json.rs`; the twelve tests in
`tests/bindgen.rs` named under Tests and three unit tests (canonical JSON, cell escaping, the
differing line); goldens `tests/goldens/script_api.{md,nodes.json,schema.json}`. Rows in
`engine/Cargo.toml` and `engine/layers.ron` (layer 4, peer edge to `euc_script`); side `tool`,
`ships = false`. No change to `euc_script` or a reflection crate, no new third-party crate (only
`serde_json`, already in the workspace). Provisional on: REFL-16, REFL-17, REFL-18 and SCRIPT-18
(review); REFL-07 is `done`.

Choices and why:
- **A library a game's test calls, not an xtask command or a build script.** Registration is
  explicit (REFL-07: no `inventory`, nothing before `main`), so the registry exists only when
  the game's own code runs. A build script cannot run its crate's code and the engine's xtask
  cannot link a game, but a `#[test]` in the game's workspace can, with no engine checkout.
  `Generated::sync` is the freshness check (it fails on a stale file and names the line) and
  `EUC_BLESS=1` rewrites, the convention the engine's other checked-in outputs use. An
  `xtask codegen` that wraps it for the engine's own registry can come with SCRIPT-22.
- **Schemas are REFL-18's document, byte for byte.** One writer, so the agent catalogue
  (MCP-35) and the checked-in file cannot drift; bindgen adds no schema of its own.
- **Node pins come from the type checker.** Each descriptor is `node_signature` over the stored
  `host.call` node against the catalogue `ApiItem::from_reflected` builds, with
  `add_registry`'s rule for what is in it, so the palette shows exactly what compiles; a new pin
  type (vector pins) reaches descriptors with no change here. A test rebuilds every node from
  its descriptor alone and compares, and another compiles a graph wired from them.
- **Refused functions are listed, with SCRIPT-18's reason**, in the descriptors and the docs,
  so a game sees why a function is missing from the palette instead of guessing.
- **No host shims.** Module spec item 2 (c) is met by REFL-17's `call` thunks, generated in the
  item's own crate by `#[script_api(call)]`.
- **Three fixed file names** (`script_api.schema.json`, `script_api.md`,
  `script_api.nodes.json`) in a directory the caller chooses; other files there are left alone.
- **Layer 4 with a peer edge**, beside `euc_script` in the module that specifies it, rather
  than layer 5; side `tool`, since only tests and tools link it.
- **Canonical text everywhere** (REFL-18's JSON rules, LF, one trailing newline); the docs'
  table cells escape `|` and line breaks, so a doc comment cannot break a table.

Still open:
- WIT: SCRIPT-21 (capability groups per item, and a WIT validator decision).
- The engine's own adopters, its checked-in API and any `xtask codegen`: SCRIPT-22.
- Script types reach the docs and schemas but not the palette: an `event` script type could
  become an event node, and a `component` one get/set nodes, once graphs carry structs.
- `ScriptApi::check_compat` still compares catalogue items, not `FnInfo::signature` or
  `since`; a compat gate over the checked-in schema export would read them.
- Reflection (found here, not changed): `#[script_api(call)]` on a `#[deprecated]` function
  emits a call thunk that names it, which warns under `-D warnings`; the fixture allows
  `deprecated` for it. `#[derive(Reflect)]` already allows it on its impls (REFL-16).
- Person check (delegated, Decision Maker, 2026-11-28): met, the architect sign-off below, reviews/done-sweep/batch30-ruling.md Q7. `engine/layers.ron` (protected): the new crate at layer 4 and the peer edge
  `("euc_script_bindgen", "euc_script")`.
- Person check (delegated, Decision Maker, 2026-11-28): accepted, reviews/done-sweep/batch30-ruling.md P5. The public API of `euc_script_bindgen` and the node descriptors document at
  `euc.script.node_descriptors` version 1 (keys, pin type names from `PinType::name`, hex ids).
- Person check (delegated, Decision Maker, 2026-11-28): accepted, reviews/done-sweep/batch30-ruling.md P5. The new goldens under `euc_script_bindgen/tests/goldens/`.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

Architect sign-off (delegated, Decision Maker, 2026-11-28, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `engine/layers.ron` `"euc_script_bindgen": 4` and `("euc_script_bindgen", "euc_script")` (8aa6a63e), approved, reviews/done-sweep/retro-b30-prs.md SCRIPT-05.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 7; the public API, `euc.script.node_descriptors` version 1 and the goldens accepted (P5); record `reviews/done-sweep/SCRIPT-05.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### SCRIPT-06 Rust back end for graphs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | SCRIPT-05 | done |

**Goal.** A game turns its graph assets into Rust that it compiles into its own crate, and the
host runs that code wherever it would have interpreted the graph, with the same results bit for
bit: the same variables, node state and registers after every tick, the same host calls with
the same arguments in the same order, the same events, the same faults with the same messages
under the same fault policy, and the same op counts. A graph equivalence corpus proves it over
many seeded inputs and ticks, with and without strict math, and names the graph, the seed and
the first diverging node when it fails. Emitted code is readable, formatted, deterministic (the
same program gives the same text) and has no `unsafe`; it calls a reflected host function
through its Rust path directly, not through `FnInfo::call`, and allocates nothing per call
where the interpreter allocates nothing. A test in the game's own workspace keeps the checked-in
code fresh (`EUC_BLESS=1` rewrites it), as SCRIPT-05's bindgen output is kept.

**Read first.** Module spec "Visual scripting" (the Rust back end, source maps), What to build
item 16, "Testing and acceptance criteria" (Graph equivalence), "Task slicing" step 10,
invariants 6 and 8, SCRIPT-D7. This build spec's SCRIPT-03 (`GraphBackend`), SCRIPT-04
(breakpoints at block ends), SCRIPT-05 (the `sync` freshness check), SCRIPT-18 (`reflected.rs`:
`Conv`, `plan`, `ReflectedFn::call`, the fault messages), SCRIPT-20 (math pins, `rotation.rs`)
and SCRIPT-22 (the engine's functions, all with a `World` context). `euc_script`: `ir.rs`,
`interp.rs` (`Run`, the terminators, `op`), `host.rs` (`GraphModule`, `tick`, `fault`),
`compile.rs` (registers: one type each for the program's life; pure nodes evaluated again in
every block), `api.rs` (`HostBindings`); `euc_reflect/src/function.rs` (`FnInfo::module`,
`name`, `params`, `context`, `fallible`); `euc_script_bindgen/src/lib.rs` (`Generated::sync`);
`docs/games.md`.

**Change.**
- `euc_script`: new `src/compiled.rs` (the runtime emitted code calls: `CompiledGraph`, `Frame`,
  `Lend`, `rt`, `prelude`), new `src/emit_rust.rs` (the emitter), `ir.rs`
  (`GraphProgram::fingerprint`), `interp.rs` (`Run` becomes the public `Frame`; its terminators,
  host reads, writes and calls, and the ops' arithmetic move into methods and `rt` functions
  that both back ends call), `host.rs` (a module runs its compiled code when the back end asks
  for it and the bindings hold code with its fingerprint), `api.rs`
  (`HostBindings::add_compiled`), `lib.rs` (exports, `GraphBackend` and `graph_backend` docs),
  `compile.rs` (the `GraphCompiler` doc). Unit tests for the fingerprint and literal printing.
- `euc_script_bindgen`: new `src/graphs.rs` (`RustGraphs`, `GeneratedGraphs`, `StaleGraphs`),
  the equivalence corpus `tests/graph_equivalence.rs` and `tests/graph_equivalence_strict.rs`
  with shared modules under `tests/graph_equivalence/` and the checked-in emitted code under
  `tests/graph_equivalence/compiled/`, and a strict-mode hash golden.
- `euc_script_engine_api`: `tests/graphs.rs` with its emitted code checked in under
  `tests/graphs/`: graphs over every engine function, called directly, equal to the interpreter.
- `euc_reflect`: `ContextInfo::position` (and its `at` builder), set by `#[script_api]`, so
  generated code passes a context parameter in its place among the function's parameters;
  `FnInfo` recorded context parameters apart from the others and lost their order.
- No new crate, no new third-party dependency, no `layers.ron` change, no math crate change.
  Outline WPs for what is left (below).

**Design.**
- **One runtime, two back ends.** The interpreter's `Run` becomes `compiled::Frame`, the one
  value both back ends run a block against: typed register reads with the interpreter's
  defaults, writes, variables, host get, set and call through the bindings, the per-op budget,
  wind and time, emitting events, the gate, do-once and delay terminators, and the breakpoint
  check at a block's end. The arithmetic whose rules are the engine's (a float result that is
  NaN reads as 0, division by 0 gives 0, clamp with swapped bounds, floor and round to `Int`,
  wrapping `Int` maths, `quat.make`'s normalising, Euler degrees) lives once in `compiled::rt`,
  which the interpreter calls too. The emitted code is the interpreter's dispatch unrolled:
  each block a function, each op its typed Rust, so drift is what the corpus catches, not what
  two copies of the rules invite.
- **Registers stay in `GraphState`.** Emitted code reads an operand from a typed local when the
  block computed it, inlines a constant register as a Rust literal (bit-exact: `f64::from_bits`
  for non-finite values), and reads any other register through the frame; it writes every
  result back. So a module's `GraphState` is the same under both back ends after every tick:
  a module switches back end between ticks with its state, hot reload's state carry
  (`carry_state`) and the debugger's pin values work on compiled code, and the corpus compares
  whole states. Eliding the write-back of block-local registers is SCRIPT-25.
- **Same budget, same faults.** Emitted code charges the op budget before every op and the
  terminator, as the interpreter does, so a graph that runs out does so at the same op with the
  same effects before it. Every op error is prefixed `node <id>: ` from the source map, written
  into the code; host errors carry the interpreter's text (`host item <name> failed: ...`).
- **Direct calls.** For a host item the emitter is given a `&'static FnInfo` for, a free
  function marked `call` that `plan` accepts, the call is the function's Rust path
  (`FnInfo::module` and `name`, `crate::` for the local crate, or a path the game gives). The
  arguments go through `rt::arg_*` with `ReflectedFn::call`'s checks and messages (an `Int`
  that does not fit an `i32`, `u8`, `u16` or `u32`; no entity where one is needed), all before
  the call; a fallible function's error is its `Display` text, as `CallError::Failed` carries.
  Context parameters are lent by the `Lend<T>` trait on the host context type (`impl<T> Lend<T>
  for T` covers a host whose context is the parameter's type, as `lend_self` does); the type is
  inferred from the callee, so the emitter never names it. A function with more than one context
  parameter, one of them `&mut`, an associated function, and any item without a `FnInfo` (a
  closure) are called through the bindings, as the interpreter calls them.
- **Code finds its program by fingerprint.** `GraphProgram::fingerprint` is FNV-1a 64 over a
  canonical encoding of everything the code depends on (registers and their bits, blocks, ops,
  terminators, entries, state layout, host item and event names, the source map, the API
  version), not the asset id or the debugger's pin table. Emitted code records it and
  `compiled::EMIT_VERSION`; `HostBindings::add_compiled` holds the code, and a module runs it
  only when the back end asks for compiled graphs (`script.graph.interpret_in_pie` off, or
  outside Play) and the fingerprint and version match. Otherwise it interprets, and
  `ScriptHost::graph_backend` and `module_backend` say what runs.
- **Specialised to the host's context type.** The emitted code names the game's context type
  (`RustEmit::new(name, "crate::GameCtx")`), so the host stores no generic code: a
  `CompiledGraph<C>` is a name, a fingerprint, the version and one `fn` pointer, held in the
  game's `HostBindings<C>`.
- **How a game uses it.** A `#[test]` in the game's workspace fills its bindings and registry
  with its own registration code, compiles its graph assets, and calls
  `RustGraphs::generate().sync(dir)` on a directory inside its crate: one `<name>.rs` per graph
  and a `mod.rs` with `add_all(&mut HostBindings<C>)`. The test fails on stale code and names
  the first differing line; `EUC_BLESS=1` rewrites it and removes generated files of graphs
  that are gone. No xtask: as with bindgen, the registry exists only when the game's code runs.

**API.**

```rust
// euc_script::compiled
pub const EMIT_VERSION: u32 = 1;
pub type BlockFn<C> = fn(&mut Frame<'_, C>, BlockId) -> Result<Option<BlockId>, String>;
pub struct CompiledGraph<C> { /* name, fingerprint, version, run */ }
impl<C> CompiledGraph<C> {
    pub const fn new(name: &'static str, fingerprint: u64, version: u32, run: BlockFn<C>) -> Self;
    pub fn name(&self) -> &'static str;
    pub fn fingerprint(&self) -> u64;
    pub fn version(&self) -> u32;
}
pub trait Lend<T: ?Sized> { fn lend(&self) -> &T; fn lend_mut(&mut self) -> &mut T; }
impl<T> Lend<T> for T { /* itself */ }
pub struct Frame<'r, C> { /* the interpreter's run state */ }
impl<C> Frame<'_, C> {
    pub fn charge(&mut self) -> Result<(), String>;
    pub fn get(&self, reg: Reg) -> Value;
    pub fn float(&self, reg: Reg) -> f64;   // and int, boolean, vec2, vec3, vec4, quat,
    pub fn set(&mut self, reg: Reg, value: Value); // transform, entity
    pub fn load_var(&mut self, var: u32, dst: Reg) -> Result<(), String>;
    pub fn store_var(&mut self, var: u32, value: Value) -> Result<(), String>;
    pub fn host_get(&mut self, item: u32, dst: Reg) -> Result<(), String>;
    pub fn host_set(&mut self, item: u32, value: Value) -> Result<(), String>;
    pub fn host_call(&mut self, item: u32, args: &[Value], dst: Option<Reg>) -> Result<(), String>;
    pub fn direct_call(&mut self) -> &mut C;   // counts the host call, then lends the context
    pub fn wind(&self, position: Vec3, altitude: f32) -> (Vec3, f64, f64);
    pub fn game_seconds(&self) -> f64;
    pub fn tick(&self) -> i64;
    pub fn emit(&mut self, event: u32) -> Result<(), String>;
    pub fn end_block(&mut self, block: BlockId);
    pub fn sequence(&mut self, targets: &[Option<BlockId>]) -> Option<BlockId>;
    pub fn gate(&mut self, slot: u32, action: GateAction, exit: Option<BlockId>) -> Result<Option<BlockId>, String>;
    pub fn do_once(&mut self, slot: u32, reset: bool, completed: Option<BlockId>) -> Result<Option<BlockId>, String>;
    pub fn delay(&mut self, slot: u32, ticks: i64, completed: Option<BlockId>) -> Result<Option<BlockId>, String>;
}
pub mod rt { /* nan0, float_div, float_min, float_max, float_clamp, float_lerp, floor_to_int,
    round_to_int, int_div, int_rem, quat_make, quat_from_euler, quat_to_euler,
    quat_from_axis_angle, arg_i32, arg_u8, arg_u16, arg_u32, arg_entity, at_node, failed,
    lend, lend_mut, missing_block */ }
pub mod prelude { /* what emitted code uses: the above, Reg, BlockId, Value, Entity and the
    euc_math types, so a game's crate needs no other import */ }

// euc_script::emit_rust
pub struct RustEmit { /* graph name, context type path, functions, paths, local crate */ }
impl RustEmit {
    pub fn new(name: &str, context: &str) -> Self;
    pub fn with_function(self, info: &'static FnInfo) -> Self;
    pub fn with_registry(self, registry: &TypeRegistry) -> Self;   // every `call` function
    pub fn with_rust_path(self, item: &str, path: &str) -> Self;
    pub fn with_local_crate(self, name: &str) -> Self;             // `name::` becomes `crate::`
    pub fn direct_items(&self, program: &GraphProgram) -> Vec<String>; // which items call directly
}
impl GraphCompiler { pub fn emit_rust(program: &GraphProgram, options: &RustEmit) -> String; }
impl GraphProgram { pub fn fingerprint(&self) -> u64; }
impl<C> HostBindings<C> {
    pub fn add_compiled(&mut self, code: CompiledGraph<C>);   // replaces one with its fingerprint
    pub fn compiled_graphs(&self) -> &[CompiledGraph<C>];
}
impl ScriptHost { pub fn module_backend(&self, id: ScriptModuleId) -> Option<GraphBackend>; }

// euc_script_bindgen::graphs
pub struct RustGraphs { /* context, functions, paths, local crate, graphs by name */ }
impl RustGraphs {
    pub fn new(context: &str) -> Self;
    pub fn with_registry(self, registry: &TypeRegistry) -> Self;
    pub fn with_function(self, info: &'static FnInfo) -> Self;
    pub fn with_rust_path(self, item: &str, path: &str) -> Self;
    pub fn with_local_crate(self, name: &str) -> Self;
    pub fn add(&mut self, name: &str, program: &GraphProgram) -> Result<(), String>; // a Rust identifier, once
    pub fn generate(&self) -> GeneratedGraphs;
}
pub struct GeneratedGraphs { /* (file name, text) in name order */ }
impl GeneratedGraphs {
    pub const MOD: &'static str = "mod.rs";
    pub fn files(&self) -> &[(String, String)];
    pub fn write(&self, dir: &Path) -> io::Result<()>;   // also removes generated files no graph makes
    pub fn check(&self, dir: &Path) -> Result<(), StaleGraphs>;
    pub fn sync(&self, dir: &Path) -> Result<(), StaleGraphs>;  // write when EUC_BLESS=1, then check
}
pub struct StaleGraphs { pub dir: PathBuf, pub files: Vec<StaleGraphFile> }
pub struct StaleGraphFile { pub name: String, pub why: StaleGraphWhy }
pub enum StaleGraphWhy { Missing, Differs { line: usize }, Unreadable(String), Unexpected }
```

**Steps.**
1. `rt` and `Frame`: move the interpreter's arithmetic rules into `rt` and its run state, reads,
   host access and terminators into `Frame` methods, with no change to what the interpreter
   does (the existing tests, the strict rotation hash among them, pass unchanged).
2. `GraphProgram::fingerprint` over the canonical encoding above.
3. The emitter: a header (banner, graph, fingerprint, version), `#![forbid(unsafe_code)]`, the
   `GRAPH` constant, a `run` dispatch over block ids and one function per block, each op
   preceded by `f.charge()?` and a `// node <id>: <op>` source-map comment, the block's
   `f.end_block`, then the terminator. Literals print the shortest text that reads back to the
   same bits (`f64::from_bits` for a NaN). Text is laid out as `rustfmt` lays out code, and
   the generated `mod.rs` declares each graph module `#[rustfmt::skip]`, so a game's
   `cargo fmt` never rewrites it (nor can a newer `rustfmt` make it stale); the same program
   and options give the same bytes.
4. Direct calls (above), with `rt::arg_*` and the interpreter's messages.
5. The host: a module looks up compiled code by fingerprint when it resolves its host items, and
   again when the back end or the bindings change; `run_block` runs the code's blocks through
   the same loop and `Frame` as the interpreter.
6. `RustGraphs` and its freshness check in `euc_script_bindgen`.
7. The corpus and its gate; the engine API's graphs.
8. Outline WPs for the rest.

**Tests.**
- `euc_script_bindgen/tests/graph_equivalence.rs`, over 200 graphs: hand-built fixtures that
  between them use every core node kind, every pin type, every terminator and every fault path
  (a failing closure, a failing fallible reflected function, an `Int` that does not fit, no
  entity where one is needed, an exhausted op budget, an event loop); and generated, seeded,
  well-typed random graphs (events, flow, latent nodes, variables, maths over every pin type,
  host get, set and call through closures and through reflected functions called directly).
  `compiled_code_is_fresh` (the checked-in code is what `RustGraphs` gives; `EUC_BLESS=1`
  rewrites it), `every_graph_runs_the_same_on_both_back_ends` (each graph over seeds × ticks of
  random events, host values and variable writes, under each fault policy: `GraphState` bits,
  the host's call log, events, faults and their messages, module status and op counts, compared
  after every tick; a failure names the graph, the seed, the tick and the first diverging node),
  `the_corpus_covers_every_node_kind`, `compiled_code_runs_only_when_asked_and_matching`
  (interpreter in Play while `interpret_in_pie` is on; a changed program falls back to the
  interpreter; `graph_backend` and `module_backend` report it), `switching_back_end_keeps_state`,
  `breakpoints_hit_in_compiled_code`, `emitting_twice_gives_the_same_text`,
  `emitted_code_has_no_unsafe`, `direct_calls_allocate_nothing` (100 ticks of directly called
  math and context functions, counted by a counting allocator),
  `closures_and_overlapping_contexts_go_through_the_bindings`. Every run also hot-reloads the
  program half way, so state carries into compiled code and `reload_last_good` rolls back to it.
- `euc_script_bindgen/tests/graph_equivalence_strict.rs` (its own binary: strict mode is
  process-wide): the corpus with `det` strict on, equal on both back ends, and a hash of every
  graph's final state pinned in a golden.
- `euc_script_engine_api/tests/graphs.rs`: `engine_graphs_are_fresh`,
  `engine_functions_run_the_same_compiled` (wind, time, damage and attribute functions called
  directly with the `World` lent as itself, over positions, altitudes, clocks and entities).
- Unit tests: `program_fingerprint_follows_behaviour_only` (any op, register bit, name, source
  map entry or API version changes it; the asset id and the debugger's table do not),
  `literals_read_back_bit_for_bit` (NaN payloads, infinities, -0.0, subnormals) and
  `module_names_are_checked` (`RustGraphs` refuses a name that is not a module name, or one
  given twice).

**Settings.** None new. `script.graph.interpret_in_pie` (already live) now chooses compiled code
where a game provides it.

**Done when.** `cargo test -p euc_script -p euc_script_bindgen -p euc_script_engine_api`;
`cargo run -p xtask -- check-deps`, `check-server`, `check-plan`, `check-settings`;
`cargo run -p xtask -- ci`.

**Review.** Equivalence is whole-state, per tick, under every fault policy and in strict mode;
the interpreter's behaviour is unchanged (its existing tests pass untouched); emitted code has no
`unsafe`, is formatted, and is the same text twice; reflected functions are called by Rust path
with the interpreter's checks and messages; no allocation per direct call; the corpus holds no
game content; a game runs it from its own workspace with no engine checkout.

**Built.** As above. `euc_script`: `src/compiled.rs` (`Frame` re-exported, `CompiledGraph`,
`BlockFn`, `Step`, `Lend`, `EMIT_VERSION`, `rt`, `prelude`), `src/emit_rust.rs` (`RustEmit`,
`GraphCompiler::emit_rust`), `GraphProgram::fingerprint`, `GraphState::registers`,
`HostBindings::add_compiled` and `compiled_graphs`, `ScriptHost::module_backend`; the
interpreter's `Run` is now `Frame`, and its rules, reads, host access and terminators are the
methods and `rt` functions compiled code calls. `euc_script_bindgen`: `src/graphs.rs`
(`RustGraphs`, `GeneratedGraphs`, `StaleGraphs`, `StaleGraphFile`, `StaleGraphWhy`,
`GRAPHS_BANNER`); the corpus in `tests/graph_equivalence.rs` (10 tests) and
`tests/graph_equivalence_strict.rs`, its harness under `tests/graph_equivalence/` (`probe.rs`,
`corpus.rs`, `run.rs`), the compiled corpus under `tests/graph_equivalence/compiled/` (201
files, about 38,000 lines) and `tests/goldens/graph_equivalence_strict.txt`.
`euc_script_engine_api`: `tests/graphs.rs` and `tests/graphs/`. `euc_reflect`:
`ContextInfo::position`. Dev-dependencies of `euc_script_bindgen`: `euc_math`, `euc_memory`,
`euc_weather` (all already in the workspace). The corpus passes: 200 graphs × 2 seeds × 3 fault
policies × 2 budgets × 40 ticks, wind on one seed, a hot reload half way, and the strict run; a
one-op change to one compiled file fails it with `graph rand_028 seed 0 (SkipThisTick, budget
100000, wind false) tick 1: first diverging node 29 pin b (register 29)`.

Provisional on: SCRIPT-20, SCRIPT-21, SCRIPT-22 and MATH-15 (done); SCRIPT-05, SCRIPT-18,
REFL-17 and REFL-19 are `done`.

Choices and why:
- **One runtime for both back ends**, rather than an emitter that restates the interpreter's
  rules: generated code calls the frame and `rt` the interpreter calls, so a rule (a NaN float
  result reading as 0, division by 0, the clamp's bounds either way round, saturating floor,
  Euler order) has one home, and the corpus checks the rest (operand order, types, budgets,
  faults). The interpreter's existing tests, the strict rotation hash among them, pass unchanged.
- **Registers written back**, so `GraphState` is the same under both back ends after every
  tick: back ends switch between ticks with state intact, hot reload's carry, breakpoints and pin
  values work on compiled code unchanged, and the corpus compares whole states. Locals still
  carry values within a block and constants are literals. The cost (a store per result) is
  SCRIPT-25's to remove where a shipping build does not need it.
- **The op budget charged per op**, so a graph that runs out does so at the same op with the
  same effects before it; a decrement per op is cheap beside a dispatch.
- **Code found by program fingerprint and back end version**, in the game's `HostBindings<C>`:
  the host stays non-generic, an edited graph falls back to the interpreter until it is emitted
  again (never runs stale code), and two graphs with one program share code. The asset id,
  capabilities, `max_args` and the debugger's table are left out of the fingerprint since they
  change no result.
- **Specialised to the host's context type** (`RustEmit::new(name, "crate::GameCtx")`), with
  context parameters lent through `Lend<T>`, whose type is inferred from the callee, so the
  emitter never names a context type `FnInfo` records only as written text.
- **Direct calls by Rust path**, `module_path!()` and the name (`crate::` for the local crate),
  or a path the game gives with `with_rust_path` where the module is private (the engine's
  weather functions and `revive` are re-exported). Calls through the bindings remain for
  closures, associated functions, and two context parameters with a `&mut` or of one type,
  which `FnInfo::call` refuses with `ContextOverlap` on every call; the bindings path keeps that
  fault.
- **`ContextInfo::position`** (an additive field on a `#[non_exhaustive]` struct, set by the
  attribute): `FnInfo` kept context parameters apart from the others and lost where they sit,
  which a call needs.
- **`#[rustfmt::skip]` on each graph module** in the generated `mod.rs`, and a blanket allow of
  clippy's groups in each file: generated code is laid out as `rustfmt` lays it out, but a
  game's `cargo fmt` or a newer clippy cannot make checked-in code stale or fail its lint gate.
  `#![forbid(unsafe_code)]` stays.
- **The writer in `euc_script_bindgen`**, beside bindgen's script API files: the crate a game's
  codegen test already uses, with the same `sync` and `EUC_BLESS=1` convention, and no new crate
  or layer edge. No xtask, for SCRIPT-05's reason: the bindings exist only when the game's code
  runs.
- **The corpus**: eleven fixtures for every fault path (a failing closure, a wrong return type,
  a failing fallible function, an `Int` that fits no `i32`, `u8` or `u32`, no entity, overlapping
  contexts, an event loop, an exec loop, a long block a tight budget cuts), latent flow, the
  world, entities, every variable type and direct calls; and 189 seeded random graphs built from
  `node_signature` over every core node, host property and function, which a test checks cover
  every node kind, host item, terminator and pin type.
- **`float.clamp` with a bound that is not a number** now leaves the value unclamped where
  `f64::clamp` panicked (found here: a zero scale's inverse reaches a clamp as NaN in random
  graphs). No other result changes.

Still open:
- Cook-time emission, re-emitting only changed graphs, a shipping build that fails on stale code,
  and the `script.emit_rust` agent tool: SCRIPT-24.
- A shipping build with no interpreter path, write-back elided for block-local registers, and a
  compiled-against-interpreted bench: SCRIPT-25.
- Profiler spans per node: the source map is in comments only.
- A game whose `Lend<T>` impls lend other values than its `LendContext` lender would see the
  two back ends differ; the corpus checks the engine's and the fixtures' only.
- Calling a function whose module is private needs `with_rust_path`; a `rust_path` the attribute
  records (reflection's call) would remove that.
- The WASM back end is SCRIPT-09.

Person check:
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B5. `euc_reflect`'s new `ContextInfo::position` and `at`, and `PartialEq` comparing it (reflection
  owner).
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B5. The public API of `euc_script::compiled` and `euc_script::emit_rust`, and of
  `euc_script_bindgen`'s graph writer, including `EMIT_VERSION` 1 and the generated file layout.
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B5. Registers written back and the budget charged per op (equivalence first; speed is SCRIPT-25).
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B5. `#[rustfmt::skip]` and the blanket clippy allow in generated code.
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B5. The `float.clamp` change for a NaN bound.
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B5. The checked-in compiled corpus (about 1.6 MB of test code) and the strict hash golden.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Spec.** Task slicing step 10.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-b.md` B5; record `reviews/done-sweep/SCRIPT-06.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; retro-read in B5; `graph_equivalence.rs` at L12517, strict at L12543). Every dependency is `done`.

### SCRIPT-07 WASM sandbox core

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | SCRIPT-05, SCRIPT-21 | review |

**Goal.** `euc_script_wasm` loads a guest built from `euc:game`'s WIT, links only what its manifest
asks for and its grant allows, and runs it on the fixed tick under fuel and memory limits. A hostile
guest cannot harm the host, and the same guest gives the same results on every run. Ruling:
`reviews/script07-ruling.md`; its points 1, 2 and 4 to 13 are the design, API, tests and docs.

**Read first.** That ruling; module spec "WASM sandbox" and invariants 1 to 3; SCRIPT-18, SCRIPT-21
and SCRIPT-32a; `euc_script/src/reflected.rs`, `euc_script_bindgen/src/wit.rs`,
`euc_reflect/src/call.rs`, `euc_verify_harness/src/fuzz.rs`.

**Tests.** Ruling point 11. **Done when.** Ruling point 14. **Review.** Ruling points 14 and 15.

**Built.** `euc_script_wasm`: `manifest.rs` (`ModManifest`, `CapabilityGrant`), `load.rs` (every check
of ruling point 5, in order, then the instance), `abi.rs` (layouts, lifting and lowering, and
`guest_range`, the one check of a guest's pointer), `bindings.rs` (host functions by group, with code
pins, and one call through the boundary), `host.rs` (the modules, the tick, the context swap and the
fault policies), `error.rs`, `settings.rs`. `euc_script::wit` has the group names, `wit_name` and the
`ecs-read` rule, which bindgen re-exports; the `mod` world exports `run-system` and `check_wit` reads
functions a world exports. Tests: `security.rs`, `host.rs`, `determinism.rs` (golden in debug and
release), `fuzz.rs`, and `wasm_abi.rs` in `euc_script_engine_api`, which holds the ABI to `wit-parser`
over the engine API and over a fixture with every type the host carries.

What the code does that the ruling does not say, or says otherwise:
- **A host function's panic is caught inside the host function too**, not only around the guest's
  call: on x86-64 `wasmi`'s instruction handlers have a C ABI, so a panic that reaches them aborts
  the process. It becomes `WasmFault::Panic` there, and the outcome is as ruled. A panic that starts
  inside those handlers still aborts; none is known for a module `wasmparser` accepts.
- `WasmHost::set_content_hash` is how a caller gives the hash `WasmModuleInfo` reports, since the
  ruled `load` has no argument for it. `WasmBindings::signature` and `abi`'s layouts are public for the
  `wit-parser` tests; no runtime type is in them.
- A `reload` whose manifest has another `id` is refused. A rollback never goes back to code linked
  with a group the reload's grant took away. A reload enables a disabled module, as a graph's does.
- `u64` parameters and returns are refused: reflection's `Value` has no form for them.
- The first bytes checked are for a component, before the validator, so its error can name it.
- A section that says it holds more items than it has bytes, and any group of types, are refused
  before the validator: it makes room for the stated number first, so 40 bytes could ask for tens
  of megabytes. The fuzz targets found this.

Still open: SCRIPT-08, SCRIPT-33 to SCRIPT-37. A panicking host function also makes the platform's
crash hook write a report, since the hook runs before a panic is caught.

Person check:
- A security read of the boundary: `abi.rs`, `load.rs`'s linking, `bindings.rs`'s call, and the swap
  and fault path in `host.rs`.
- `engine/layers.ron` (row and peer edge), the `engine/ci/code-pins/allow.ron` rows and
  `engine/deny.toml`, against the ruling.
- The determinism golden and the two regenerated WIT packages.

**Spec.** Task slicing steps 6 and 8.

### SCRIPT-08 Batched query views

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | SCRIPT-07 | todo |

**Scope.** Batched ECS views for WASM modules (a guest-memory boundary with a person's review; probably
all safe Rust, since `wasmi` lends guest memory as ordinary slices). Grants for single component sets
come with it. Gate: Miri where possible, robustness tests, perf.

**Spec.** Task slicing step 7.

### SCRIPT-09 WASM back end, mod loader and trial pipeline

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | SCRIPT-07, SCRIPT-06, SCRIPT-33, SCRIPT-34 | todo |

**Scope.** Graphs to WASM, the mod loader, the trial-then-promote pipeline for agent-written code.
The loader checks a mod's own signature, then passes `Vfs::mount_mod` the ids the mod asks for that
the game also permits, never the mod's list alone: those ids may stand in front of a verified
package (IO-37).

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
| P4m | S | SCRIPT-01 | done |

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

**Built.** (1) `euc_platform::PluginInstance` holds its box and library in `ManuallyDrop`: its `Drop` drops the box and leaks the library, and `unload(self)` drops the box and then unmaps the library. `LoadedPlugin::unload` calls it, and only the five paths that have just replaced the world call that: the refused first load, the swap (old library), the refused swap (new library), the failed rollback and `unload_plugin`. An unwind out of a load, swap or unload, or a host dropped before its world, now leaks the library. `PluginInstance::unload` is an `unsafe fn` whose `# Safety` section says to call it only once nothing the value made is alive, so no crate that may not hold `unsafe` can unmap a library (review N1). README §7.3 allows `unsafe` in `euc_script` at the host boundary, so the crate went from `forbid` to `deny(unsafe_code)` with one `#[allow(unsafe_code)]`, on `LoadedPlugin::unload`, whose `// SAFETY:` comment gives why its callers meet the contract; the library tests in `tests/plugin_reload.rs` exercise it. `#[doc(hidden)]` on a safe fn was the other choice; the rules allow the `unsafe fn`, which the compiler enforces. (2) The `load_plugin` doc no longer puts a duty on the caller; the module doc and the spec name the leak. (3) `unload_plugin` snapshots before it takes the plugin. (4) `DynLib::is_loaded(path)` (`dlopen` with `RTLD_NOLOAD`, Linux, Android and macOS, `None` elsewhere); the example host prints it after the refusal and `a_first_load_that_registers_then_panics_leaves_no_code_behind` asserts the late library is unmapped on Linux, and skips with a printed reason where the loader keeps it mapped or cannot say. (5) `load_plugin` and `swap_plugin` refuse every library when the process's global allocator is `euc_memory::EucAllocator` (one allocation on the calling thread moves its counters, which nothing else moves). Any other non-system global allocator cannot be detected; the module doc says such a host must not load libraries. (6) `ScriptHost::unload(id)` on the running plugin's module returns the new `ScriptError::PluginNeedsWorld` and leaves the plugin running; a module left by `load_game` is still removed. (7) The `GamePlugin` doc says a plugin starts no thread that outlives `unregister`. Tests: `a_world_setup_that_panics_during_a_refused_load_leaves_a_world_that_runs` (static), `an_unwinding_load_and_a_dropped_host_leak_the_library_and_the_world_runs` (the real `late-panic` and v1 libraries: both stay mapped and their worlds run), `unload_by_module_id_refuses_the_running_plugin`, `a_host_on_the_engine_allocator_refuses_plugin_libraries` (`tests/plugin_allocator.rs`, a test binary on `EucAllocator`) and `euc_platform`'s `is_loaded_sees_a_mapped_library_without_loading_one`. Bite runs: with `PluginInstance`'s `Drop` unmapping the library the unwinding test fails; with the refused first load dropping instead of unloading the library, the first-load test fails on its `RTLD_NOLOAD` line.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row SCRIPT-14; record `reviews/done-sweep/SCRIPT-14.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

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
| P4m | S | SCRIPT-02 | done |

**Goal.** Off the P3b → P4 gate. Filed by the SCRIPT-02 done ruling (`reviews/done-sweep/batch17-ruling-b.md` B1). It owns the build
spec's Missing item "migration across a real game crate's library build". The fixture game crate
gains a reflected component whose field is renamed, added and removed between builds, and
`full_swap` asserts the `PluginReport::migrations` entry and the migrated values.

**Tests.** As the Goal.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (hot reload).

**Built.** The fixture game crate (`fixtures/plugin`, a `cdylib` that `tests/plugin_reload.rs` builds beside the example host with `EUC_FIXTURE_VERSION`) gains a reflected `Lap` pinned to the path `script_fixture_plugin::Lap`. Builds other than `2` register `{ count: i64, label: String }` and seed `count` 1, 2 and 3 with `label` "lap"; build `2` registers `{ laps: i64 (renamed_from "count"), best: i32 (default) }` with `label` declared removed. The example host prints each entity's `Lap` through `World::get_value` before and after the swap, and each `PluginReport::migrations` entry. `full_swap_keeps_state_and_refuses_a_bad_library` asserts the swap restores two columns (`Score` and `Lap`), the single migration `script_fixture_plugin::Lap renamed=count>laps added=best removed=label lossy=true`, and the migrated values `laps=1 best=0`, `laps=2 best=0`, `laps=3 best=0`. `names_taken_from_a_library_plugins_world_outlive_the_library` (SCRIPT-15) also reads `reflected_names` after the unload now that the fixture has a reflected type.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row SCRIPT-16; record `reviews/done-sweep/SCRIPT-16.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### SCRIPT-17 Type info and system access that outlive a plugin library

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | SCRIPT-15 | done |

**Goal.** Filed by the delegated review of PR #695 (`reviews/p4m-b5-pr695-review-a.md` N2). SCRIPT-15 copies registered names into the world, but `reflected_info` and `reflected_resource_info` still return the library's `&'static TypeInfo`, `SystemDesc::reads`/`writes` and the anchors still point into the library, and query `type_name`s come from it too. UI bindings and tools could keep a `TypeInfo` across a swap and read unmapped memory. Copy or intern them at registration, or return owned or borrowed views, as SCRIPT-15 did for names.

**Tests.** A `TypeInfo` and a system's access names taken from a library plugin's world are still readable after the library is unloaded.

**Built (review).** Copied at registration, as SCRIPT-15 did for names.
- **Type info.** `euc_reflect::detached(info)` copies a description and every type it reaches through fields, variant fields and its element, with each name, attribute, hint and doc on the heap. A type that holds itself through a container names its own copy. A field's type and a container's element were `fn() -> &'static TypeInfo`, which can only name code; they are now `euc_reflect::TypeRef` (a function, as the derive and `with_type_info`/`with_element` record it, or a copy). `field_type` and `element_type` read them as before; replication's two direct reads now call `field_type`. The world's `register_reflect` and `register_reflect_resource` store the copy, so `reflected_info` and `reflected_resource_info` never call into a library. Copies are kept until the process exits, one per distinct description (keyed by every type's `Debug` and how they nest). A library carries its own copy of that set, so each library load adds one more.
- **What a reload leaks** (review S1; `plugin_host --leak N`, `each_reload_leaks_only_the_copies_of_one_load`). The fixture's copies (one struct of two fields, three component names, one system's access) are 774 bytes per load, the same every load. The process's resident memory grows 17.9 KB per reload over 2,000 reloads; on main before SCRIPT-17 the same load, run and unload cycle grows it 15.1 KB, so SCRIPT-17 adds about 2.7 KB per reload, the copies with the allocator's overhead for their many small blocks. Hot reload is a development path, so the cost is filed, not fixed: SCRIPT-23 makes the sets the host's and looks into the 15.1 KB that was there before.
- **Layout and allocator.** The library's compiled `euc_reflect` builds the copies and the host's reads them, which relies on the same compiler and identical layouts, the assumption SCRIPT-14 already makes for `World`. The copies come from the library's global allocator, the system allocator, and survive its unload; a plugin library must not install its own `#[global_allocator]`, which could release them with it (SCRIPT-14's rule, `tests/plugin_allocator.rs`).
- **System access.** `SystemDesc::reads` and `writes` are interned on registration (one copy per distinct list), and so are a system's `before`/`after` anchors and its query access's type names. `World::system_desc(name)` returns a system's description, those copies, for tools.
- **Not changed:** `ReflectReg`'s `get`, `set` and `stamp` and a system's body are still the library's code; the host replaces the world before it unloads a library (SCRIPT-14), so nothing calls them after.
- **Tests.**
  - `euc_script` `tests/plugin_reload.rs` `type_info_and_access_taken_from_a_library_plugins_world_outlive_the_library`, through `plugin_host --type-info`. It takes `Lap`'s `TypeInfo`, the nested `String` type of its `label` field and `fixture.play`'s access (the fixture now declares `reads [script_fixture_plugin::Lap] writes [Score, Spin]`). It unloads the library, checks it is unmapped, and reads all three. Then it loads and unloads the library again and reads them once more. With the world storing `T::type_info` instead of a copy, the host dies on signal 11.
  - `euc_reflect` `tests/detached.rs`: no name, slice or nested type of a copy is the original's memory, and the copy reads the same; a self-holding `Tree` copies once, its list's element is its own copy, and the same description gives the same copy.
- **Miri.** The unload test cannot run under Miri: it spawns the host process and the host loads a library with `dlopen`, and Miri models neither. `euc_reflect` forbids `unsafe`, so its test cannot free an original to show a use after free; it checks pointer identity instead. `tests/detached.rs` passes under Miri (`nightly-2026-11-01`, `-Zmiri-ignore-leaks`, since the copies are leaked on purpose; the run without that flag reports only those leaks).

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (native plugins).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 20, reviewed in `reviews/p4m-b13a-pr804-review.md` (code approved; conditions 1 to 3 met on main); `euc_build` passes at f176a02d (`extra-b33.log` L1013); D5; record `reviews/done-sweep/SCRIPT-17.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### SCRIPT-18 Graph host calls through reflected functions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-17 | done |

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

Provisional on: REFL-17 (done).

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 2; record `reviews/done-sweep/SCRIPT-18.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### SCRIPT-19 An agent tool that calls a script API function

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REFL-17 | done |

**Scope.** Filed by REFL-17. A `script_call` tool in `euc_script`'s agent surface (beside the
`script_*` tools SCRIPT-12 moved there) calls a function registered in a headless session's
`TypeRegistry` by path or id, with JSON arguments built into `Value`s by each parameter's
`TypeInfo`, the session's world and resources lent as context, and returns the result's `Value`
as JSON or the `CallError`. Write access (`world.write`); only functions marked `call`, and only
`Stable` or `Experimental` ones unless the session allows `Internal`.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) agent surface;
[engine-mcp](../../modules/ai-tooling/engine-mcp.md) "Where module surfaces live"; reflection
build spec REFL-17.

**Built.** `euc_script` (`tools`): `src/agent_call.rs` (`script_call`'s lookup, the JSON to `Value` builder by `TypeInfo` and the call with the session's `World` in a `ContextSlot`) and `ScriptSurface::with_call_tool(sessions, registry)`; `euc_engine_mcp` builds its script surface with it over its sessions and `euc_script_engine_api::engine_registry()`. A session's own registry is an `Arc<TypeRegistry>` part, which wins over the surface's. A new `Session` setting, `script.call.allow_internal` (off, live), lets a session call `Internal` functions. Output: `{function, id, signature, ok, result}`, or `ok: false` with `error: {kind, message}` for a `CallError` (`Failed` for the function's own `Err`); argument problems are input errors naming the argument by JSON Pointer. Tests: `tests/script_call.rs` (by path, short name and id on each session's own world; structs, tuple structs, enums and options built by type and refusals naming the argument; a fallible function's error as the call error; not-`call` and `Internal` refused unless the session allows it; `world.write` needed and the tool offered only when asked; a session's registry wins). Catalogue, `docs/agents.md`, the spec's tool table (`script.call`) and the surface contract move with it.

Choices made here (no Open section is marked Decided):
- **Only the `World` is lent.** Every engine function takes the world as its one context (SCRIPT-22); lending a resource by `TypeId` needs a type-erased resource borrow the ECS does not have, so another context type gets `MissingContext`.
- **A session setting gates `Internal`**, as the WP's "unless the session allows" reads; it is `Session`-scoped, so it is never saved.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-b-ruling.md` row 14: MARK; built in #992 (`cbff1f764`); on the full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`, "ci ok", every building PR an ancestor) and at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### SCRIPT-20 Rotation and transform pins

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-19 | done |

**Scope.** Filed by REFL-19. Graphs have one vector pin (`Vec3`) and no rotation or transform
pin, so a reflected function that takes or returns an `euc_math::Quat` or `Transform` is refused
when added, though both now reflect. Decide which pins the graph gains (a `Quat` pin, a
`Transform` pin, `Vec2`/`Vec4`, and whether a `WorldPos` in `f64` ever reaches a graph or stays
host-side), then build each: `PinType`, `Value`, `Literal` (a RON tuple, `(x, y, z, w)` for a
quaternion, as the math spec's text form says), conversions, the debugger's `DebugValue`, core
nodes to make, break and combine them (compose, rotate a vector, from axis and angle, from Euler
degrees), and the entries in `reflected_pin_type`, with the zero-allocation call path REFL-19
set up. Graph files written before it load unchanged.

**Goal.** A graph can hold, pass, build and combine rotations and transforms, and call a
reflected function that takes or returns one, with the same guarantees `Vec3` has: typed pins,
literals that save and load bit for bit, values in the debugger, no allocation per call, and
in strict mode the same bits on every platform.

**Read first.** Module spec "Visual scripting", What to build item 14 (the type checker and its
conversions), "Implementation status" (SCRIPT-04, SCRIPT-18, SCRIPT-05); this build spec's
SCRIPT-18 Built paragraph; the reflection build spec's REFL-19 (`euc_reflect/src/math.rs`,
`to_value_in`, `CallFrame::with_result`); the math spec's "Data formats and schemas" (text
form: RON tuples, quaternions `(x, y, z, w)`) and its MATH-11 and MATH-14 paragraphs
(`Quat::slerp` and `Quat::from_axis_angle` through `det`); GAME-48. `euc_script`'s `graph.rs`,
`nodes.rs`, `ir.rs`, `compile.rs`, `interp.rs`, `debug.rs`, `reflected.rs`;
`euc_script_bindgen/src/nodes.rs` (descriptors take their pins from `node_signature`).

**Change.** `euc_script` only: `src/graph.rs` (pin types, values, literals), `src/debug.rs`
(`DebugValue`), `src/reflected.rs` (the type map and conversions), `src/ir.rs` (ops and
`Compound`), `src/nodes.rs` (core nodes), `src/compile.rs` (lowering `Make` and `Break`),
`src/interp.rs` (the ops; reflected slots per call site), new `src/rotation.rs` (quaternion
product, normalise, axis-angle and Euler in degrees, transform composition); tests
`tests/rotation_pins.rs`, `tests/rotation_strict.rs`, and additions to `tests/reflected_calls.rs`
and `tests/reflected_alloc.rs`. No reflection or math crate changes. `euc_script_bindgen`'s
goldens do not change (its fixtures take no math types); its tests rerun.

**Which pins.**
- `Quat` and `Transform`: yes. They are what reflected gameplay functions take, and a graph
  that aims, turns or places things needs them.
- `Vec2` and `Vec4`: yes, small and cheap (2D games, UI and screen positions, colours), and
  both reflect, so a function taking one would otherwise be refused.
- `WorldPos`: no pin. Graphs work in local `f32`, as the math spec's rule says ("store and
  transmit `WorldPos`; compute in local `f32`"); a host converts at its boundary and hands the
  graph a `Vec3` relative to an origin it chooses. A reflected function with a `WorldPos`
  parameter or return is refused when added, and the refusal says so. `DVec3` likewise.
- No new implicit conversions: `Int` to `Float` stays the only one. A `Vec3` does not widen to
  a `Vec4` or narrow to a `Vec2`, and a `Vec4` does not become a `Quat`, since each would hide
  a choice (the fourth component, which axes, normalising).

**API.**

```rust
pub enum PinType { Exec, Bool, Int, Float, Vec3, Entity, Vec2, Vec4, Quat, Transform }
pub enum Value { Bool(bool), Int(i64), Float(f64), Vec3(Vec3), Entity(Option<Entity>),
    Vec2(Vec2), Vec4(Vec4), Quat(Quat), Transform(Transform) }
#[serde(untagged)]
pub enum Literal { Bool(bool), Int(i64), Float(f64), Vec3([f32; 3]), Vec2([f32; 2]),
    Vec4([f32; 4]),                                   // a Vec4, or a unit Quat (x, y, z, w)
    Transform([f32; 3], [f32; 4], [f32; 3]),          // translation, rotation, scale
    Text(String) }
impl Value { pub fn as_vec2(self) -> Option<Vec2>; pub fn as_vec4(self) -> Option<Vec4>;
    pub fn as_quat(self) -> Option<Quat>; pub fn as_transform(self) -> Option<Transform>; }
pub enum DebugValue { /* as before */, Vec2([f32; 2]), Vec4([f32; 4]), Quat([f32; 4]),
    Transform { translation: [f32; 3], rotation: [f32; 4], scale: [f32; 3] } }
pub enum Compound { Vec2, Vec4, Quat, Transform }     // ir: IrOp::Make / IrOp::Break
```

Core nodes, all pure: `vec2.make`, `vec2.break`, `vec2.add`, `vec2.sub`, `vec2.scale`,
`vec2.length`, `vec2.dot` and the same seven for `vec4`; `quat.make` (x, y, z, w, normalised;
the identity when all are 0), `quat.break`, `quat.from_axis_angle` (axis, degrees),
`quat.from_euler` (degrees as a `Vec3`: x pitch, y yaw, z roll), `quat.mul` (a, b: rotate by b,
then a), `quat.rotate` (rotation, vector), `quat.inverse`, `quat.slerp` (a, b, t);
`transform.make` (translation, rotation, scale), `transform.break`, `transform.mul` (parent,
child), `transform.inverse`, `transform.point` (transform, point).

**Steps.**
1. Pin types, values and literals in `graph.rs`; an unlinked pin's default is the zero vector,
   the identity rotation or the identity transform. A quaternion literal fits only within
   `Quat::is_normalized`'s 1e-4.
2. `DebugValue` variants and their `From<Value>`.
3. `reflected.rs`: `Conv` variants for the four types by their pinned paths, written with
   `to_value_in` over the slot and read with `FromReflect`; the `WorldPos` refusal text.
4. Interpreter: the reflected call's argument and result values move from one shared pair to
   one pair per host item, so two functions of different shapes in one tick keep theirs.
5. IR ops, `Compound`, nodes and their lowering; `rotation.rs` for the arithmetic `euc_math`
   lacks, each angle through `Quat::from_axis_angle` (so `det::sin` and `det::cos`).

**Tests.** `tests/rotation_pins.rs`: `literals_fit_their_pins`,
`literals_read_and_write_as_ron_tuples`, `saved_graphs_round_trip_without_drift` (awkward floats,
same bytes and bits), `a_graph_written_before_the_new_pins_loads_unchanged`,
`a_non_unit_quaternion_default_is_a_type_error`, `vec2_and_vec4_nodes`, `rotation_nodes`,
`transform_nodes`, `every_new_node_is_listed_and_type_checks`,
`the_debugger_shows_and_carries_the_new_values`. `tests/rotation_strict.rs`:
`strict_rotation_nodes_are_pinned` (Euler, axis-angle, slerp and rotate results hashed in strict
mode). `tests/reflected_calls.rs`: `math_types_map_to_their_pins`,
`quat_and_transform_functions_run_in_a_graph`, `a_world_pos_is_refused_as_host_side`.
`tests/reflected_alloc.rs`: `reflected_quat_and_transform_calls_allocate_nothing` (100 ticks of
two reflected functions of different shapes beside the core nodes).

**Settings.** None.

**Done when.** `cargo test -p euc_script -p euc_script_bindgen`; `cargo run -p xtask -- ci`.

**Review.** Old graph files load; literals round-trip bit for bit; every angle through `det`; no
per-call allocation; no reflection or math crate edits; `WorldPos` never reaches a graph.

**Built.** As above. Provisional on: REFL-19 (done), SCRIPT-18 (done), MATH-11 and MATH-14 (done). Choices made here, each a person check below:
- **The pins** are the four above, and `WorldPos` stays host-side, for the reasons under
  "Which pins". No new implicit conversions.
- **One four-number literal** serves `Vec4` and `Quat`, read by the pin it feeds: an untagged
  RON tuple cannot tell them apart, and the math spec writes a quaternion as `(x, y, z, w)`.
  A transform literal is a tuple of three tuples, not a struct with named fields, to stay a
  RON tuple like the others. The new variants come after `Vec3` in the untagged enum, so every
  literal an older graph holds parses as it did.
- **A quaternion literal must be a unit one**, or it fits no pin and the type checker reports
  it; a literal is never normalised behind the author's back. `quat.make`, by contrast,
  normalises (the identity for all zeros), since its parts come from arithmetic.
- **Degrees, not radians,** on `quat.from_axis_angle` and `quat.from_euler`, as the scope's
  "from Euler degrees" and the math spec's editor display say; `quat.from_euler` takes one
  `Vec3` and applies `yaw * pitch * roll` (roll about Z first, then pitch about X, then yaw about
  the world's up, Y), the order a camera or character controller reads.
- **The arithmetic `euc_math` lacks** (the quaternion product, Euler angles, transform
  composition) is in `euc_script/src/rotation.rs`, not added to `euc_math` here: the
  world, netcode, VFX and materials crates each keep their own product, whose operation order is
  in their state's bits, and moving them is math's call.
- **`transform.mul`** is the usual TRS composition: translation through the parent's
  `transform_point`, rotation the product, scale per axis (exact for uniform scale).
- **Per-call-site reflected slots.** REFL-19 kept one argument buffer and one result slot for
  the whole module, so a `Quat` call then a `Transform` call in one tick reshaped them and
  allocated every tick; each host item now has its own pair.
- **`Value` grows** from 16 to 48 bytes (a `Transform` is 40), so the register file triples in
  size; values stay `Copy`.

Still open:
- `quat.to_euler`, `quat.look_to`, `quat.angle_between`, `transform.lerp` and a direction-only
  transform node are not built; add them when graphs need them.
- `euc_math` has no `Mul for Quat`, `Quat::from_euler` or `Transform::mul_transform` though its
  spec lists `from_euler` and `mul_transform`; when it gains them, `rotation.rs` should call
  them if the bits agree.

Person check:
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B3. The pin set, `WorldPos` staying host-side, and no new implicit conversions.
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B3. Degrees on the angle nodes and the Euler order `yaw * pitch * roll` with Y up.
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B3. Refusing a non-unit quaternion literal rather than normalising it.
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B3. `Value` at 48 bytes.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) "Visual scripting" and What to
build item 14; [math.md](../../modules/core/math.md) Data formats; reflection build spec
REFL-19.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-b.md` B3; record `reviews/done-sweep/SCRIPT-20.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; retro-read in B3; `rotation_pins.rs`, `rotation_strict.rs` at L12442 to L12462). Every dependency is `done`.

### SCRIPT-21 WIT package from the script API

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | SCRIPT-05 | done |

**Goal.** `Bindgen` writes a fourth file, `script_api.wit`: the WIT package
`euc:game@MAJOR.MINOR.0` a WASM guest is built against, from the same registry as the schemas,
the reference and the node descriptors, the same bytes on every build, link and registration
order. Script types become WIT records, variants, enums and aliases in one `types` interface;
functions are grouped into one interface per capability group (`ecs-read`, `ecs-write`, `spawn`,
`events`, `ui`, `audio`, `net`, `storage`, `log`), so a host that links only the granted
interfaces enforces capabilities at link time (SCRIPT-D4); and a `mod` world imports them all.
Every Rust path maps to one WIT identifier by a fixed rule that refuses collisions, and every
item that cannot be written (no capability group, an unmapped type, a collision) is listed with
the reason, never dropped silently. The text is checked by a WIT checker in this crate, with no
WASM tooling. The engine's items record their groups, and the engine's checked-in API gains its
`script_api.wit`. Filed by SCRIPT-05.

**Read first.** Module spec "What to build" item 2 (a), "One API, three execution paths", "WASM
sandbox" (manifest `api`, world `euc:game/mod`), "Public API sketch" (`HostCapability`,
`ApiVersion`, `ScriptApi::wit`), "Data formats and schemas" (WIT package), "Open-source starting
points" (`wasm-tools`), "Testing and acceptance criteria" (Golden), invariants 1 and 8, SCRIPT-D4.
This spec's SCRIPT-05 and SCRIPT-22 (Built paragraphs): `euc_script_bindgen/src/lib.rs`
(`Bindgen`, `Generated`, `Refusal`), `src/docs.rs`, `tests/bindgen.rs`;
`euc_script_engine_api/src/lib.rs`, `tests/api.rs`, `api/`; `euc_weather/src/script_api.rs`,
`euc_gameplay/src/script_api.rs` and `revive` in `euc_gameplay/src/damage.rs`. Reflection build
spec REFL-07, REFL-16, REFL-17, REFL-18 and REFL-19 (Built paragraphs):
`euc_reflect/src/function.rs` (`FnInfo::attr`, `attrs`, `context`, `fallible`),
`src/call.rs` (`ContextInfo::pass`), `src/script_type.rs`, `src/registry.rs` (`TypeInfo`,
`TypeKind`, `element_type`), `src/math.rs`. The WIT text format (component model
`WIT.md`: identifiers, keywords and `%` escapes, packages and versions, `use`, records,
variants, enums, `result<_, E>`, doc comments).

**Change.**
- `euc_script_bindgen`: new `src/wit.rs` (the package writer: capability groups, type mapping,
  names, refusals), new `src/wit_check.rs` (the checker), `Generated::WIT`, `Bindgen::wit` and
  `Bindgen::wit_refused`, a "WIT" line per function in `src/docs.rs`. Fixtures in
  `tests/bindgen.rs` gain capability groups, the goldens gain `script_api.wit`, and a new
  `tests/wit.rs` covers the mapping, refusals and the checker.
- `euc_weather` and `euc_gameplay`: `attr(capability = "...")` on every marked function
  (weather's wind and time readers and gameplay's readers `ecs-read`; `revive` `ecs-write`).
- `euc_script_engine_api`: `api/script_api.wit` checked in, regenerated with `EUC_BLESS=1`
  with the other files (which change only by the new attrs and the docs' WIT lines), and a test
  that the checked-in package passes the checker.
- No change to `euc_script` or to a reflection crate: `#[script_api(attr(key = "value"))]`
  already records a capability. No new third-party crate.

**API.**

```rust
// euc_script_bindgen
/// The capability groups, in the module spec's order: one WIT interface each.
pub const CAPABILITY_GROUPS: [&str; 9];
/// The attr key a function names its group with: `#[script_api(attr(capability = "ecs-read"))]`.
pub const CAPABILITY_ATTR: &str = "capability";
/// The WIT package name, before the version.
pub const WIT_PACKAGE: &str = "euc:game";
impl Bindgen<'_> {
    pub fn wit(&self) -> String;               // script_api.wit
    /// Every function and script type not in the WIT package, with the reason, in path order.
    pub fn wit_refused(&self) -> Vec<Refusal>;
}
impl Generated { pub const WIT: &'static str = "script_api.wit"; }
/// A Rust path or name as a WIT identifier: `a::b_c` and `WorldClock` give `a-b-c` and
/// `world-clock`; `None` when no identifier can be made (an empty word).
pub fn wit_name(rust: &str) -> Option<String>;
/// Checks WIT text: syntax of the subset below, identifiers, unique names per scope, every
/// type defined or used, `use` and world imports resolved, no empty record, variant or enum,
/// no recursive type.
pub fn check_wit(text: &str) -> Result<(), WitError>;
pub struct WitError { pub line: usize, pub message: String }   // Display: "line N: message"
```

**Steps.**
1. **Capability groups.** A function names its group with `attr(capability = "<group>")`, one
   of `CAPABILITY_GROUPS`. Explicit, not a rule from context parameters: every engine function
   takes the same `World` context, so the context type cannot tell reading from writing or
   spawning, and the group is what a mod's player grants, so a person should see it in the
   source. One guard reads the context: a function in `ecs-read` whose host context is lent
   `&mut` is refused ("a reader takes no `&mut` host context"). A function with no group, an
   unknown group, or no `call` thunk is refused from the package with the reason; it stays in
   the other three files as before.
2. **Names.** An item's WIT name is its whole path (functions: `FnInfo::path`; types: the
   reflected path), each `::` and `_` a `-`, each camel-case word boundary a `-`, all lower
   case: `euc_weather::wind::velocity` is `euc-weather-wind-velocity`, `euc_math::Vec3`
   `euc-math-vec3`. A word that starts with a digit joins the word before it (`foo_2d` gives
   `foo2d`), since a WIT word cannot start with one. Parameter, field and case names map the
   same way from their own names. A name that is a WIT keyword is written with `%`. The whole
   path, not its last segment, because paths are already unique and pinned
   (`path = "..."`), so the WIT name is as stable as the graph's. Two items (or two fields,
   cases or parameters of one item) with one WIT name are both refused, naming the other.
3. **Types.** Primitives: `bool`, `i8`-`i64` as `s8`-`s64`, `u8`-`u64`, `f32`, `f64`, `String`
   as `string`, `char`, and the ECS `Entity` as `entity`, a `u64` alias (its bits) in `types`.
   `Option<T>` is `option<T>`, `Vec<T>` and arrays `list<T>`. A struct is a `record`; a tuple
   struct with one field an alias of that field's type, with more a `tuple<..>` alias; an enum
   with only unit variants an `enum`, otherwise a `variant` whose cases carry nothing, the one
   tuple field's type, a `tuple<..>`, or, for named fields, a record named
   `<enum>-<variant>`. Maps, opaque types, empty structs and enums, and recursive types have no
   WIT form: a type that needs one is refused, and so is every script type and function that
   reaches it, naming the type. Definitions are every script type and every struct or enum a
   written item reaches (so `euc_math::Vec3` is written once, as a record), in path order.
4. **Functions.** `<name>: func(<params>) -> <ret>`: parameters by value or `&` (a `&mut`
   parameter or a method is refused: WIT passes copies and has no receiver on a record); a
   fallible function returns `result<T, string>` (`result<_, string>` without a value), the
   error's text. Host context parameters are not in the signature. Doc comments carry the
   doc, the stability (and since) and any deprecation, as `///` lines.
5. **Package.** A banner comment, `package euc:game@MAJOR.MINOR.0;`, the `types` interface,
   the nine group interfaces in the spec's order (empty ones too, so the shape is fixed and a
   grant names an interface that always exists), each with one `use types.{..}` of what it
   names, and `world mod` importing the nine. Then a comment block listing every refusal.
   **Version rule (provisional):** MAJOR.MINOR is the `ApiVersion` given to `Bindgen::new`
   (the engine's `ENGINE_API_VERSION`, a checked-in constant), and the patch is always 0,
   since WIT package versions are full semver; the module spec writes `MAJOR.MINOR`. When the
   number goes up is the compat checker's rule, not this WP's.
6. **Checker.** `check_wit` tokenises and parses the WIT subset bindgen writes plus what a
   hand-written file of the same shape uses (`package`, `interface`, `world`, `use`,
   `import`/`export` of interfaces, `type`, `record`, `variant`, `enum`, `flags`, `func`,
   comments), and checks identifiers (lower-case kebab words not starting with a digit, `%`
   for keywords), unique names per scope, every named type defined or used, `use` naming an
   interface and items in it, world imports naming interfaces, non-empty records, variants,
   enums and flags, and no recursive type. In-repo, not `wit-parser`: the scope says no WASM
   tooling, the module spec has not decided `wasm-tools`, and a parser of the subset is a few
   hundred lines a test can drive; a guest build with `wit-bindgen` will be the full check when
   SCRIPT-07 adds the sandbox.
7. **The engine.** Groups on every engine function; `generate` writes the fourth file;
   `tests/api.rs` checks it with `check_wit` and that every engine function is in the package.

**Tests.**
- `euc_script_bindgen/tests/bindgen.rs`: `the_goldens_match` covers `script_api.wit`;
  `output_does_not_depend_on_registration_order` and `an_empty_registry_generates_empty_documents`
  cover it (an empty package still has `types`, the nine interfaces and the world).
- `euc_script_bindgen/tests/wit.rs`: `the_golden_package_passes_the_checker`,
  `functions_go_to_their_capability_interface`, `a_function_without_a_group_is_refused`,
  `an_unknown_group_is_refused`, `a_reader_with_a_mutable_context_is_refused`,
  `script_types_become_records_variants_enums_and_aliases`,
  `unmapped_types_refuse_what_reaches_them`, `colliding_names_are_both_refused`,
  `keywords_are_escaped`, `fallible_functions_return_results`,
  `the_version_is_the_api_version_with_patch_zero`, `refusals_are_listed_in_the_package`,
  and checker cases: `the_checker_accepts_a_hand_written_package`, and one test per refusal
  (`bad identifier`, `unknown type`, `duplicate name`, `unknown use`, `empty record`,
  `recursive type`, `unescaped keyword`, `unknown world import`, `syntax error with its line`).
- Unit tests of `wit_name` (paths, camel case, digits, keywords, empty words).
- `euc_script_engine_api/tests/api.rs`: `the_checked_in_api_is_fresh` covers the WIT;
  `the_wit_package_passes_the_checker`; `every_engine_function_is_in_the_wit_package`
  (no WIT refusals; each function in the group its attr names).

**Settings.** None. Bindgen reads no setting.

**Done when.** `cargo test -p euc_script_bindgen -p euc_script_engine_api -p euc_weather -p
euc_gameplay`; `cargo run -p xtask -- check-deps`, `check-server`, `check-plan`;
`cargo run -p xtask -- ci`.

**Review.** No WASM runtime or WASM tooling crate; no change to `euc_script` or a reflection
crate; every item not written is listed with a reason; names are the whole path; the version
rule is listed as provisional; the goldens hold no game content; the engine's checked-in WIT is
generated, never edited.

**Built.** As above. `euc_script_bindgen`: `src/wit.rs` (the package writer,
`CAPABILITY_GROUPS`, `CAPABILITY_ATTR`, `WIT_PACKAGE`, `WIT_BANNER`, `wit_name`),
`src/wit_check.rs` (`check_wit`, `WitError`), `Bindgen::wit` and `wit_refused`,
`Generated::WIT`, and a "WIT" line for every script type and function in the Markdown
reference. `tests/bindgen.rs`'s fixtures name capability groups and its goldens gain
`script_api.wit` (the schema and Markdown goldens change only by the new attrs and WIT lines);
the new `tests/wit.rs` has the 24 tests named under Tests (the list grew by
`the_fixture_package_passes_the_checker` and `the_output_does_not_depend_on_registration_order`;
the checker's refusals are grouped by kind); four unit tests of `wit_name`, `ident` and the
identifier rule. `euc_weather` and `euc_gameplay`: every marked function names its group (11
in `ecs-read`, `revive` in `ecs-write`). `euc_script_engine_api`: `api/script_api.wit`, and
`the_wit_package_passes_the_checker` and `every_engine_function_is_in_the_wit_package` in
`tests/api.rs`; its other checked-in files change only by the attrs and WIT lines. No change to
`euc_script`, a reflection crate or `layers.ron`; no new third-party crate. Both generated
packages (the fixture golden and the engine's) and the checker's hand-written sample were also
parsed once by hand with `wit-parser` 0.220 in a scratch project outside the repository, which
accepted all three.

Provisional on: SCRIPT-05 and SCRIPT-22 (done), and through them SCRIPT-18, SCRIPT-20, REFL-16, REFL-17, REFL-18 and REFL-19 (done); REFL-07 is `done`. Their person checks carry
forward.

Choices and why:
- **The group is an explicit attr, not a rule from context parameters.** Every engine function
  takes the same `World` context, so its type cannot tell reading from writing or spawning; the
  group is what a player or a server grants a mod, so it should be visible and reviewed in the
  source. `#[script_api(attr(capability = "..."))]` already records it, so no macro or
  reflection change was needed. One cheap guard does read the context: an `ecs-read` function
  that takes its context `&mut` is refused.
- **Refuse and list, never drop or fail.** A function without a group stays in the schemas, the
  docs and the graph palette, and is listed (with the fix) at the end of the package, in
  `wit_refused` and in the docs' WIT line, so a game adopting groups gradually still generates.
- **Whole paths as names.** Paths are already unique and pinned (`path = ".."`), so the WIT name
  is as stable as the name a graph stores and a host maps a guest import back to its `FnInfo`
  without a table. It costs long guest names; a collision (`a_b::c` and `a::b_c`) refuses both
  items with a reason naming the other, rather than renaming either silently.
- **Types in one `types` interface**, used by each group interface for exactly what it names, so
  granting one group never needs another; the nine group interfaces are always written, empty or
  not, so a grant always names an interface that exists. `world mod` matches the module spec's
  `euc:game/mod`.
- **`Entity` is a `u64` of its bits**, as the debugger protocol carries it; `result<T, string>`
  for fallible functions, the error's text, since a call's error is `CallError`'s text today.
- **An in-repo checker, not `wit-parser`.** The scope rules out WASM tooling and the module spec
  has not decided `wasm-tools`; the checker covers what bindgen writes (about 900 lines) and says "not supported" for anything else rather than passing it. A guest build with
  `wit-bindgen` will be the complete check once SCRIPT-07 adds the sandbox.
- **Version rule (provisional):** `MAJOR.MINOR` is the `ApiVersion` given to `Bindgen::new` (the
  engine's checked-in `ENGINE_API_VERSION`, 0.1), with patch 0, because a WIT package version
  is full semver (`euc:game@0.1.0`) where the module spec writes `euc:game@MAJOR.MINOR`. When the
  number goes up is left to the compat checker.

Still open:
- No group fits a pure helper (maths on values, no world access): the nine groups are the module
  spec's, and such a function must pick one today. A capability-free interface is the scripting
  owner's call.
- Stability is written as doc text, not WIT's `@since`/`@unstable` gates: `@unstable` would hide
  `Experimental` items from guests unless a feature is enabled, which is a policy choice.
- Event script types are records or variants only: no `subscribe`/`emit` functions are
  generated for them, and component and resource kinds get no accessors; a guest reaches them
  only through marked functions.
- The host side (linking only granted interfaces, `Entity` to and from bits, errors as text) is
  SCRIPT-07.
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B4. the version rule above (WIT's three-part `MAJOR.MINOR.0` where the module spec
  writes `MAJOR.MINOR`, and the version taken from `ApiVersion`).
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B4. the capability group of every engine function (weather's wind and clock readers
  and gameplay's `health`, `is_alive`, `current` and `base` in `ecs-read`; `revive` in
  `ecs-write`), by their crate owners.
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B4. the WIT name rule (whole path in kebab case, collisions refused) and the
  checked-in packages: `euc_script_engine_api/api/script_api.wit` (the module spec's "Golden"
  row) and `euc_script_bindgen/tests/goldens/script_api.wit`.
- Decided (delegated, Decision Maker, 2026-12-08), batch48-ruling-b.md B4. the in-repo WIT checker instead of `wit-parser`/`wasm-tools`, until SCRIPT-07
  decides the WASM tooling.
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-b.md` B4; record `reviews/done-sweep/SCRIPT-21.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; retro-read in B4; `tests/wit.rs`; SCRIPT-22 marked in the same PR). Every dependency is `done`.

### SCRIPT-22 The engine's own script API, checked in

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | SCRIPT-05 | done |

**Goal.** The engine marks its first `#[script_api]` items, each adopting crate registers them
with one function, and one tool crate assembles them into the engine's registry and keeps
bindgen's output for it checked in: the schemas, the Markdown reference and the graph node
descriptors of the engine's script API, the same bytes on every build, with a `sync` test that
fails when they are stale and `EUC_BLESS=1` to rewrite them; `xtask codegen` writes the same
bytes through the engine's `euc-script-bindgen` tool. This is the
module spec's P2 checklist item "bindgen produce schemas and docs for gameplay types" and the
"Golden" row for the engine API. A change to a marked item is then a reviewed diff, and a
change to a `Stable` one needs its crate owner's approval. Filed by SCRIPT-05.

**Read first.** Module spec "What to build" item 2, "One API, three execution paths", "Visual
scripting", "Definition of done" (P2), "Testing and acceptance criteria" (Golden), invariant 8.
This spec's SCRIPT-05 and SCRIPT-18 (Built paragraphs): `euc_script_bindgen/src/lib.rs`
(`Bindgen`, `Generated::sync`), `euc_script/src/reflected.rs` (`reflected_pin_type`),
`src/api.rs` (`HostBindings::add_registry`, `lend_self`), and the hand-written host surface
graphs reach today: the core nodes `world.wind` and `world.time` (`src/nodes.rs`, `IrOp::Wind`
and `IrOp::Time` in `src/interp.rs`, `ScriptEnv`), and the `wind_node_matches_wind_field_samples`
test in `src/tests.rs`. Reflection build spec REFL-07, REFL-16, REFL-17, REFL-18 and REFL-19;
the `#[script_api]` docs in `euc_reflect/src/lib.rs` and the thunk in
`euc_reflect_macros/src/script_api.rs`. Weather: `euc_weather/src/lib.rs` (`WindField::sample`)
and `src/clock.rs` (`WorldClock`, `Season`). Gameplay framework: `euc_gameplay/src/damage.rs`
(`DamageTaker`, `LifeState`, `revive`) and `src/attributes.rs` (`AttributeSet`, `Attribute`,
`ModOp`, `AttributeModifier`), and its spec's row "scripting: host API surface ... exported via
`euc_reflect`".

**What the engine marks, and why.** The engine has no hand-written `HostBindings` outside
tests: graphs reach the engine through the core nodes `world.wind` and `world.time`, and games
reach gameplay through bindings in their own crates. So the first adopters are the functions
behind those nodes and the gameplay reads games bind most (health, life state, attributes):

- `euc_weather` (owner: environment/weather): `euc_weather::wind::velocity`, `::speed` and
  `::gust` (what `world.wind` outputs, at a position and an altitude, at the world clock's time),
  `euc_weather::time::seconds`, `::hour`, `::day_of_year` and `::year` (`WorldClock`'s
  readers); the script types `WorldClock` (resource) and `Season` (value).
- `euc_gameplay` (owner: gameplay framework): `euc_gameplay::damage::health`, `::is_alive` and
  `::revive` (the existing `revive`, marked in place), `euc_gameplay::attributes::current` and
  `::base` (by attribute index); the script types `Attribute`, `AttributeId`, `ModOp` and
  `AttributeModifier` (values).

Every function takes the ECS `World` as its one host context parameter
(`#[script_api(context)]`), so one lender serves the whole engine API (`lend_self::<World>`
for a host whose context is the world). Paths are pinned with `path = ".."`, so moving a
function between modules never breaks a saved graph. Everything is `Experimental` except
`euc_weather::time::seconds`, the world clock's one stored value, which is `Stable` since 0.1.
Every reader is a pure node (`attr(pure)`), like `world.wind`; only `revive` has exec pins.
Graph-facing positions are `Vec3` in `f32` like `world.wind`'s pin: the large-world form
(`WorldPos`) has no pin yet, which is one reason the wind functions stay `Experimental`.
Not marked (owners outside this WP): ECS, physics, networking, kernel, online and packaging items.

**Change.**
- `euc_reflect_macros/src/script_api.rs`: the generated call thunk allows `deprecated`, so
  `#[script_api(call)]` on a `#[deprecated]` function no longer warns (found by SCRIPT-05);
  `euc_reflect/tests/deprecated_call.rs` denies the lint and calls such a function. The
  bindgen fixture's module-wide `#![allow(deprecated)]` workaround goes.
- `euc_weather`: new `src/script_api.rs` (the marked functions and `register_script_api`),
  `#[script_api]` on `WorldClock` and `Season` in `src/clock.rs`, exports in `src/lib.rs`,
  `tests/script_api.rs`.
- `euc_gameplay`: new `src/script_api.rs` (the marked functions and `register_script_api`),
  `#[script_api]` on the attribute types in `src/attributes.rs` and on `revive` in
  `src/damage.rs`, exports in `src/lib.rs`, `tests/script_api.rs`.
- A new crate `crates/gameplay/euc_script_engine_api` (layer 5, side `tool`, `ships = false`):
  `src/lib.rs` (`engine_registry`, `ADOPTERS`, `ENGINE_API_VERSION`, `ENGINE_API_TITLE`,
  `generate`, `API_DIR`), the tool `src/bin/euc-script-bindgen.rs` (`--out <dir>`), the
  checked-in output in `api/` (`script_api.schema.json`, `script_api.md`,
  `script_api.nodes.json`) and `tests/api.rs`. Rows in `engine/Cargo.toml` and `engine/layers.ron` (no peer edge: it
  depends only on lower layers).
- `euc_build/src/codegen.rs`: the `script-bindgen` step (BUILD-09), which named a tool no crate
  built, runs `euc-script-bindgen` from `euc_script_engine_api`.
- No change to `euc_script`, `euc_script_bindgen`, or the `world.wind` and `world.time` nodes:
  the hand-written path stays, and a test proves the reflected functions give the node's bits.

**API.**

```rust
// euc_weather (and the same shape in euc_gameplay)
/// Adds this crate's script API (functions and script types) to `registry`.
pub fn register_script_api(registry: &mut TypeRegistry) -> Result<(), ScriptApiError>;
// euc_reflect: one error for a crate's registration function
pub enum ScriptApiError { Function(FnRegisterError), Type(ScriptTypeError) } // From both

// euc_script_engine_api
pub const ENGINE_API_VERSION: ApiVersion;          // 0.1
pub const ENGINE_API_TITLE: &str;                  // "Eucalyptus engine script API"
pub const API_DIR: &str;                           // "api", beside Cargo.toml
pub type RegisterFn = fn(&mut TypeRegistry) -> Result<(), ScriptApiError>;
/// Each adopting crate's registration function, by crate name.
pub const ADOPTERS: &[(&str, RegisterFn)];
/// Every engine crate's script API, in one registry.
pub fn engine_registry() -> TypeRegistry;
/// Bindgen's files for it.
pub fn generate() -> Generated;
```

**Steps.**
1. The thunk fix: `#[allow(deprecated)]` on the generated `__euc_call`, beside its existing
   allows. Nothing else in the macro changes.
2. `ScriptApiError` in `euc_reflect` (beside `FnRegisterError`), so each crate's registration
   function returns one typed error; `From` both errors, `Display` says which item.
3. Weather: the wind functions read the `WindField` resource (none reads as calm air, as
   `world.wind` reads `None`) and the `WorldClock` resource's `game_seconds` (none is an error
   naming it), sample at `WorldPos` from the `f32` position exactly as `IrOp::Wind` does, and
   return the velocity, its length and the gust. The time functions read the `WorldClock`.
4. Gameplay: `health` reads the target's `DamageTaker::health` attribute from its
   `AttributeSet` (an error naming what is missing); `is_alive` is true for a live entity whose
   `DamageTaker`, if any, is `Alive`; `revive` is the existing function with its `World`
   parameter marked as context; `current` and `base` read an `AttributeSet` slot by index.
5. The engine registry: `engine_registry` calls each crate's `register_script_api` in one
   place. `generate` runs `Bindgen` with the title "Eucalyptus engine script API" at
   `ENGINE_API_VERSION`. Output is canonical and in path order (SCRIPT-05), so registration
   order does not matter.
6. Freshness: `tests/api.rs` calls `generate().sync(API_DIR)`, so a stale file fails with the
   first differing line and `EUC_BLESS=1` rewrites. The `script-bindgen` step of `xtask
   codegen` runs `euc-script-bindgen --out target/codegen/script`, the same bytes.

**Tests.**
- `euc_reflect/tests/deprecated_call.rs`: `a_deprecated_function_is_callable_without_warning`
  (the file denies `deprecated` outside the call site).
- `euc_weather/tests/script_api.rs`: `registers_the_wind_and_time_functions`,
  `wind_functions_match_wind_field_samples`, `no_wind_field_reads_as_calm_air`,
  `time_functions_read_the_world_clock`, `no_world_clock_is_an_error`.
- `euc_gameplay/tests/script_api.rs`: `registers_the_damage_and_attribute_functions`,
  `health_reads_the_damage_takers_attribute`, `is_alive_follows_life_state`,
  `revive_through_the_registry_revives`, `attributes_read_by_index`,
  `a_missing_attribute_set_is_an_error`.
- `euc_script_engine_api/tests/api.rs`: `the_checked_in_api_is_fresh` (the `sync`),
  `registration_order_does_not_change_the_output`, `every_engine_function_is_graph_callable`
  (no refusals: every marked function has pins), `stable_items_are_listed` (the exact list of
  `Stable` items, so promoting one is a visible test change, and that only `revive` is impure),
  `world_wind_node_and_reflected_wind_agree` (a graph that calls the reflected wind functions
  through `add_registry` with `lend_self::<World>` and a graph using `world.wind` write the same
  bits over a sweep of positions, altitudes and times), and
  `descriptors_are_what_the_engine_bindings_give` (each checked-in descriptor's pins are
  `node_signature`'s against the bindings `add_registry` builds).

**Settings.** None. No module reads a new setting.

**Done when.** `cargo test -p euc_reflect -p euc_weather -p euc_gameplay -p
euc_script_engine_api -p euc_script_bindgen`; the `script-bindgen` step of
`cargo run -p xtask -- codegen` writes what is checked in;
`cargo run -p xtask -- check-deps`, `check-server`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.** Every `Stable` item is listed as a Person check for its crate owner; nothing in a
networking, online, packaging, kernel, ECS, physics, MCP or web crate is marked; the
hand-written nodes are unchanged and the parity test compares bits; the generated files are
never hand-edited and are the same bytes on every run; the tool crate does not ship.

**Built.** As above. `euc_reflect`: `ScriptApiError`, and the generated call thunk
allows `deprecated` (`tests/deprecated_call.rs` fails to build without it; the bindgen fixture's
workaround is gone). `euc_weather`: `src/script_api.rs` with `register_script_api` and the
modules `wind` (`velocity`, `speed`, `gust`) and `time` (`seconds`, `hour`, `day_of_year`,
`year`), `EnvError::MissingResource`, `#[script_api]` on `WorldClock` (resource) and `Season`;
5 tests. `euc_gameplay`: public `script_api` module with `register_script_api` and the modules
`damage` (`health`, `is_alive`) and `attributes` (`current`, `base`), `#[script_api]` on
`revive` and on `Attribute`, `AttributeId`, `AttributeModifier`, `ModOp`; 6 tests.
`euc_script_engine_api` (layer 5, side `tool`, `ships = false`): `engine_registry`, `generate`,
the `euc-script-bindgen` tool, `api/` with 6 script types and 12 functions, all callable from
graphs, and the 6 tests in `tests/api.rs`. `euc_build`'s `script-bindgen` codegen step now
names that crate; `xtask codegen` runs it (the reflection steps `schema` and `cvars` still
report their tools missing, as before). No change to `euc_script`, `euc_script_bindgen`'s
library, or the `world.wind` and `world.time` nodes. No new third-party crate.

Provisional on: SCRIPT-05, SCRIPT-18, SCRIPT-20, REFL-16, REFL-17, REFL-18 and REFL-19 (done); REFL-07 is `done`. Their person checks carry forward.

Choices and why:
- **The adopters are what graphs already reach.** The engine has no hand-written
  `HostBindings` outside tests; graphs reach it through `world.wind` and `world.time`, so the
  wind and clock come first, and the gameplay reads games bind for themselves (health, life
  state, attributes, from the gameplay framework spec's "host API surface ... via
  `euc_reflect`") come next. Nothing in an ECS, physics, networking, online, packaging, kernel,
  MCP or web crate is marked.
- **The hand-written nodes stay; a parity test proves the reflected path.** `world.wind` is a
  core node every saved graph may use, and replacing it would change saved graphs. A test runs
  both forms in one host over 100 samples and compares every output bit for bit.
- **One context type, the `World`.** The wind, clock and gameplay state are all in the world, so
  one lender (`lend_self::<World>`) serves the whole engine API and a script never names a
  resource type. A missing `WindField` reads as calm, as the node does; a missing `WorldClock`
  or component is an error naming it, which faults the graph through its policy.
- **Pinned script paths in their own namespaces** (`euc_weather::wind::*`,
  `euc_gameplay::damage::*`): a saved graph names a function by path, so where the Rust lives
  can change without breaking one. `revive` is marked in place; its path is its module's.
- **Readers are pure nodes.** They change nothing, like `world.wind`, so they need no exec pins.
- **Stable is rare.** Only `euc_weather::time::seconds`, the world clock's one stored value, is
  `Stable` (since 0.1). The wind functions take an `f32` position (no large-world pin yet) and
  the attribute reads take a layout index, so both stay `Experimental`. A test lists the exact
  `Stable` set, so promoting one is a visible, reviewed change.
- **The registry lives in a tool crate at layer 5**, the lowest layer that may depend on both
  adopters with no peer edge; side `tool`, not shipped. `ADOPTERS` is the one list to extend.
- **The checked-in output lives beside the code that makes it** (`euc_script_engine_api/api/`),
  as SCRIPT-05 expects a game's to, kept by `Generated::sync` in a test (`EUC_BLESS=1`
  rewrites). `xtask codegen` already had a `script-bindgen` step waiting for a tool, so the
  crate builds that tool rather than a second command.
- **`ScriptApiError` in reflection**, so each crate's registration function returns one typed
  error instead of a string.

Still open:
- More engine adopters, by their owners: ECS (spawn, despawn, entity queries), physics (raycasts,
  overlaps), audio (play a cue), gameplay effects, abilities, inventory and `send_damage` (needs
  a damage type a graph can name), navigation, narrative and UI. Text has no graph pin, so
  functions that take a name (an attribute or tag by name) wait for one.
- `world.time` still reads the host's `TickEnv`, not `WorldClock`; whether the node should read
  the clock (and `time::seconds` replace it) is the scripting owner's call.
- `xtask codegen` still fails overall: the reflection steps `schema` and `cvars` have no tools (REFL-22).
- Person checks (delegated, Decision Maker, 2026-12-08, architect and qa-lead): met; the `layers.ron` row, `time::seconds` `Stable`, the checked-in API golden and the `script-bindgen` step (batch48-ruling-a A6).
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-a.md` A6: MARK WITH FILING (REFL-22); record `reviews/done-sweep/SCRIPT-22.md`, built in #826 (`e8414ae1`), merged tree = #826's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### SCRIPT-23 Plugin copies deduplicated across library loads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | SCRIPT-17 | done |

**Scope.** Filed by the review of PR #804 (`reviews/p4m-b13a-pr804-review.md` S1). SCRIPT-15's
names and SCRIPT-17's type info copies and access lists are deduplicated by sets that are statics
of the library's own `euc_reflect` and `euc_ecs`, so every hot reload leaks one more copy of
everything the plugin registers (774 bytes for the fixture, about 2.7 KB of resident memory a
reload). The host's `World::new` stores function pointers to its own interner and `detached` in
the world, and registration from a library calls through them, so copies are shared across
loads and bounded by the distinct descriptions. Also find where the 15.1 KB a reload that main
already grew by goes (the loader, thread-locals or the host's own per-load state), and fix or
record it. Test: `plugin_host --leak` reports no growth of the copies after the first load.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (native plugins).

**Built.** Measured with `plugin_host --leak 2000` on the fixture (debug, Linux x86-64), and with valgrind memcheck (`--keep-debuginfo=yes`, so an unloaded library's frames keep their names) over 10 and 60 reloads.

| Per reload | Before (main acf1285b) | After |
|---|---|---|
| New copies of what the plugin registers | 774 bytes (2,505 heap bytes with the library's set nodes) | 0 bytes over 2,010 reloads |
| Heap lost (valgrind, definitely lost) | 13,001 bytes | 0 bytes (16 bytes once, not per reload) |
| Resident growth | 17,807 bytes | 4,098 bytes |

- **The copies' interners are the world's.** `euc_ecs`'s `World` holds an `Interners` (private): function pointers to `intern`, `intern_list` and `euc_reflect::detached`, filled by `World::new` with the functions of the copy of `euc_ecs` that ran it. Every registration path calls through them: `register_component`, `register_reflected`, `register_reflect`, `register_reflect_resource`, `add_system_between` and `push_system` (the system's name, access lists, anchors and its query access's type names; `query::Access::interned` takes the interner). The host makes the worlds a plugin registers into (`load_plugin`, `swap_plugin` and the world setup), so a library's registration, compiled into its own copy of `euc_ecs`, makes its copies in the host's sets: a reload is handed the first load's copies, and copies are bounded by the distinct descriptions the process has seen. `intern` is no longer `pub(crate)`; nothing calls the sets directly. The pointers are read only at registration, never on a tick, so the hot path is unchanged and allocates nothing. A world a library makes with its own `World::new` would use the library's sets; no host path does that.
- **Where the 15.1 KB went** (valgrind; resident figures from `/proc/self/statm`):
  - 10,496 bytes: `euc_memory`'s budget state. `MemorySystem::state` built it on the heap on first use, in a `OnceLock` static (`reserved`, `subtree`, `refused` and `tag_levels`, 256 entries each). The library's copy of `euc_memory` built its own the first time the fixture's system allocated a chunk (`AlignedBlock::new_zeroed` reserves against it), and the unload dropped the static that pointed to it. **Fixed:** the state is a `Mutex` static with fixed arrays, built at compile time, so a library's copy is part of its image and is unmapped with it; behaviour and API are unchanged.
  - 4,096 bytes, one page: mimalloc's C code, which `euc_memory` links into every library. Its process constructor (`mi_process_attach` → `_mi_page_map_init`) runs at each `dlopen` and maps a 2,359,296-byte `MAP_NORESERVE` page map that nothing unmaps at `dlclose` (strace: one such mapping left per load, 412 after 411 loads with the host's own; `strace -k` names the stack). The page it touches stays resident, and 2.25 MB of address space is reserved per reload. **Recorded, not fixed:** it is third-party initialisation of a library the plugin does not allocate with (a plugin library uses the system allocator, SCRIPT-14). Not linking mimalloc into a plugin library needs a feature on `euc_memory` that the game's `cdylib` build turns off, which is a build-shape decision for the memory and scripting owners.
  - The rest of the old figure is the allocator's overhead for those blocks. The loader, thread-locals and the host's own per-load state leave nothing per reload: valgrind finds no other block lost or still reachable that grows with the reload count, and the loader's mappings other than mimalloc's are all unmapped.
- **ABI and goldens.** `PLUGIN_ABI` (2) and `BUILD_FINGERPRINT` are unchanged: the entry point's signature does not change, and `World`'s layout, which gains one field, is covered by the existing rule that host and library are built from the same source by the same compiler (SCRIPT-14). No golden moves. The fingerprint hashes the toolchain, flags, features and `Cargo.lock`, not the engine's source, so a library built from an older engine checkout with the same lock would still be accepted with a different `World` layout; that was already true for any change to `World` and is not changed here.
- **Tests.**
  - `euc_script` `tests/plugin_reload.rs` `each_reload_leaks_only_the_copies_of_one_load` now asserts that `plugin_host --leak 200` reports `new copies 0 bytes` (each name, access list and description it reads from the world, counted by address, over 210 reloads), as well as the copies' size; before this change the same count was 774 bytes a reload. `type_info_and_access_taken_from_a_library_plugins_world_outlive_the_library` also checks that the second load is handed the first load's `TypeInfo` copy (`reloaded same copy true`).
  - `euc_ecs` `registration_copies_through_the_worlds_interners`: a world whose interners count their calls registers a reflected component, a named component, a reflected resource and three systems (one with anchors, one a function system), and every copy goes through them (two type descriptions, six access lists, the names); a world from `World::new` names this crate's own `intern`.
  - `euc_memory`'s tests pass with the static state.

Still open:
- mimalloc's page map, 4 KB resident and 2.25 MB of address space per reload, as above.
- Person check (memory owner, delegated, Decision Maker, 2026-12-08): met; approved at `reviews/p4m-pr926-review-a.md`:81 (batch48-ruling-a A7).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch48-ruling-a.md` A7: MARK; record `reviews/done-sweep/SCRIPT-23.md`, built in #926 (`7d73ae52`), merged tree = #926's head (`reviews/p4m-pr926-review-a.md`:81), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### SCRIPT-24 Graph Rust at cook time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | SCRIPT-06 | done |

**Scope.** Filed by SCRIPT-06, which emits graphs from a game's own test (`RustGraphs::sync`).
Move emission into the build: the asset pipeline cooks each graph asset's program and re-emits
only graphs whose fingerprint changed, a game's build step (or `xtask codegen` for the engine's
own graphs) writes the module, and the shipping build fails on stale code rather than falling
back to the interpreter. Serve `script.emit_rust` (`{program_id}`, the module spec's agent
surface) from `ScriptSurface` behind `tools`. Decide where a game declares its graph set and
host context type (a manifest beside its graphs, or its codegen test as today).

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) "Visual scripting" (regenerated
at cook time), Agent surface.

**Goal.** A game's graphs become Rust in its build, not by hand: one declared set per game,
each graph's module the output of a versioned, cached cook step, so an unchanged graph is a
cache hit and an edited one is the only one emitted again; and a build that ships refuses a
graph whose compiled code is missing or stale, naming the graph and fingerprint, instead of
letting the host interpret it.

**Read first.** Module spec: "Visual scripting", Agent surface (`script.emit_rust`),
invariant 6. SCRIPT-05, SCRIPT-06, SCRIPT-18, SCRIPT-21 and SCRIPT-22's Built paragraphs here.
`euc_script/src/emit_rust.rs` (`RustEmit`, `direct`, the header), `compiled.rs`
(`EMIT_VERSION`), `ir.rs` (`GraphProgram::fingerprint`, what it leaves out), `agent_surface.rs`.
`euc_script_bindgen/src/graphs.rs`. Asset-pipeline APIPE-09, APIPE-30, APIPE-42 and
`euc_ddc/src/step.rs` (`CookStep`, `StepInputs`, `StepRunner`, the double-cook sample).
BUILD-24's shipped-feature check (`xtask/src/ship_features.rs`, `build.rs`, `package`).
NARR-16 (a tool built behind an opt-in until an MCP-crate edit serves it). `docs/games.md`.

**Change.** `euc_script`: `RustEmit::binding_key`; `ScriptSurface::with_emit_tool` and
`script_emit_rust`, and `script_compile`'s `program_id`. `euc_script_bindgen`: the
`euc.script.emit_rust` cook step and `RustGraphs::generate_cached` in `src/graphs.rs`; graph
sets, the lock and the shipping check in `src/graph_build.rs`; the `euc-script-graphs` tool;
`tests/graph_cook.rs`. `euc_script_engine_api`: the engine's graphs as a set under `graphs/`,
`build_engine_graphs` and the codegen tool writing them. xtask: `check-graphs` in
`src/graphs.rs`, called by `build --profile` (shipping) and `package --game`.
`docs/games.md`.

**API.**

```rust
// euc_script
impl RustEmit { pub fn binding_key(&self, program: &GraphProgram) -> String; }
impl ScriptSurface { pub fn with_emit_tool(self) -> Self; }   // tools feature

// euc_script_bindgen
pub const EMIT_STEP: &str = "euc.script.emit_rust";
pub const EMIT_STEP_VERSION: u32 = 1;
pub const GRAPHS_MANIFEST: &str = "graphs.ron";
pub const GRAPHS_LOCK: &str = "graphs.lock";
pub struct EmittedGraph { pub name: String, pub fingerprint: u64, pub cache_hit: bool }
impl RustGraphs {
    pub fn generate_cached(&self, runner: &StepRunner)
        -> Result<(GeneratedGraphs, Vec<EmittedGraph>), String>;
}
pub struct GraphManifest { pub context: String, pub out: String, pub local_crate: Option<String>,
    pub rust_paths: BTreeMap<String, String>, pub content_root: Option<String>,
    pub graphs: BTreeMap<String, String> }
pub struct GraphSet { /* manifest and its folder */ }
impl GraphSet {
    pub fn load(path: &Path) -> Result<Self, String>;
    pub fn parse(path: &Path, text: &str) -> Result<Self, String>;
    pub fn manifest(&self) -> &GraphManifest;
    pub fn path(&self) -> &Path;
    pub fn out_dir(&self) -> PathBuf;
    pub fn source_path(&self, name: &str) -> Option<PathBuf>;
    pub fn rust_graphs(&self) -> RustGraphs;
    pub fn build(&self, graphs: RustGraphs, api: &ScriptApi, runner: &StepRunner)
        -> Result<GraphBuild, String>;
    pub fn check_shipping(&self) -> Result<usize, ShipGraphsError>;
}
pub struct GraphBuild { pub generated: GeneratedGraphs, pub graphs: Vec<EmittedGraph> }
pub struct ShipGraphsError { pub manifest: PathBuf, pub stale: Vec<StaleShipped> }
pub struct StaleShipped { pub graph: Option<String>, pub fingerprint: Option<String>, pub why: String }

// euc_script_engine_api
pub const GRAPHS_DIR: &str = "graphs";
pub fn engine_graph_set() -> Result<GraphSet, String>;
pub fn engine_bindings() -> HostBindings<World>;
pub fn engine_rust_graphs(set: &GraphSet, registry: &TypeRegistry) -> RustGraphs;
pub fn build_engine_graphs(runner: &StepRunner) -> Result<GraphBuild, String>;
```

**Steps.**
1. The step's key. `emit_rust`'s text depends on the program's fingerprinted content, its
   source asset id (the header) and, from the options, the name, the context and how each of
   the program's host items is called. `binding_key` writes the last three as text, item by
   item, so a binding change keys only the graphs that use it.
2. The cook step `euc.script.emit_rust` (version 1) on `euc_ddc`'s `StepRunner`, the runner the
   asset pipeline's cook uses (`Cooker::step_runner`): inputs `fingerprint`, `source`,
   `emit_version` and `bindings`; output the module text. It refuses inputs that are not its
   program's. `generate_cached` runs it per graph and returns the same files as `generate`.
3. Graph sets: the manifest, `build` (load each `.mgraph` under its asset path, compile
   against the game's API, emit through the runner), and `graphs.lock` beside `mod.rs`: the
   lock format, `EMIT_VERSION`, context, `mod.rs`'s hash, and per graph its source, the
   source's hash, the fingerprint and the module's hash (blake3, `\r\n` read as `\n`).
4. The shipping check reads only the manifest, the sources, the lock and the files, so it
   needs no game code; `euc-script-graphs check <graphs.ron>...` runs it. xtask's
   `check-graphs` finds the sets a crate declares (`[package.metadata.euc] script_graphs`) with
   `cargo metadata --no-deps` (in a game's workspace with `--manifest-path`) and runs the tool
   only when there is one; `build --profile` (shipping) and `package --game` call it after the
   feature check.
5. The engine's own graphs (clock, damage, wind) become a set: sources and manifest under
   `euc_script_engine_api/graphs/`, the module checked in under `tests/graphs/` with its lock,
   the crate declaring the set; the codegen tool writes the module under
   `target/codegen/script/graphs` through a cache and checks the checked-in copy.
6. `script_emit_rust` behind `ScriptSurface::with_emit_tool`: `{program_id}` from
   `script_compile` (which now returns it and keeps the last 64 programs) or `{graph}`;
   optional `name` and `context`.

**Tests.** `euc_script_bindgen/tests/graph_cook.rs`:
`an_unchanged_graph_is_a_cache_hit_and_an_edited_one_alone_is_emitted_again` (also: cooked
files are the uncached bytes, and the module records its asset path's id),
`the_emit_step_cooks_the_same_bytes_twice` (double cook of every step, three workers),
`the_shipping_check_refuses_missing_and_stale_modules_by_graph_and_fingerprint` (never built,
an edited source, an edited or missing module, CRLF, an older back end version, a graph gone
from or added to the manifest), `a_graph_that_does_not_compile_fails_the_build_by_name`; unit
tests for the lock and the hash. `euc_script_engine_api/tests/graphs.rs`:
`engine_graphs_are_fresh` (sources, module and lock, then the shipping check) and
`a_binding_change_emits_again_only_the_graphs_that_use_it`. `euc_script`'s surface:
`emit_rust_is_offered_only_when_asked_for`, `emit_rust_writes_the_program_script_compile_named`.
xtask: `crates_declare_graph_sets_beside_their_manifests`,
`arguments_parse_and_the_tool_runs_from_the_engine`,
`the_engine_crates_that_ship_declare_no_graphs`.

**Settings.** None: the manifest is per game, and the step has no tuning.

**Done when.** `cargo test -p euc_script --features tools`, `-p euc_script_bindgen`,
`-p euc_script_engine_api`, `-p xtask`; `cargo run -p xtask -- check-graphs -p
euc_script_engine_api`; `cargo run -p xtask -- codegen`'s `script-bindgen` step; `cargo run -p
xtask -- ci`.

**Review.** The step key covers everything the text depends on (the fingerprint leaves out the
asset id, which is a separate input); the lock is written in a fixed order and the check names
graph and fingerprint; xtask stays light (the tool builds only when a set is declared); no
MCP crate changed.

**Built.** As above. `RustEmit::binding_key` names, per host item, bindings or a
direct call with its path, conversions, parameter names, argument order, context passing and
fallibility. The `euc.script.emit_rust` step (version 1) keys on the fingerprint, the source
asset id, `EMIT_VERSION` and that key; `RustGraphs::generate_cached` gives the bytes
`generate` gives. `GraphSet` reads `graphs.ron`, builds through a step runner and writes
`graphs.lock`; `check_shipping` and the `euc-script-graphs check` tool refuse a set never
built, an edited source, an edited or missing module or `mod.rs`, a lock from another back end
version or context, and a graph added to or gone from the manifest, each naming the graph and
the fingerprint its module came from. `xtask check-graphs` reads `script_graphs` from Cargo
metadata; `xtask build --profile` (shipping) and `xtask package --game` run it. The engine's
clock, damage and wind graphs are `.mgraph` files with a manifest; their checked-in modules
changed only in the header's source asset id, and `xtask codegen`'s `script-bindgen` step
writes them again (a second run emits none). `script_emit_rust` is built behind
`ScriptSurface::with_emit_tool`.

Provisional on: SCRIPT-06 (done), and through it SCRIPT-20, SCRIPT-21, SCRIPT-22 and MATH-15 (done).

Choices:
- **The declaration is a manifest beside the graphs, with the game's code supplying only its
  bindings.** Which graphs ship, their module names, the context type and where the code goes
  are data that the shipping check, the studio and agents must read without building the
  game; the bindings and reflected functions are Rust that only the game links. A codegen test
  alone would leave the shipping check unable to know the set. The crate points at its
  manifests in `[package.metadata.euc] script_graphs`, which Cargo already reads.
- **The cook step runs on `euc_ddc`'s step runner, not inside `eucalyptus-cook`.** Compiling a
  graph needs the game's host API, which is Rust the generic cook binary cannot load, and the
  asset pipeline (L1) cannot depend on scripting (L4). The step is a `CookStep` like the
  pipeline's own, on the same cache, double-cook sample and host tag (`Cooker::step_runner`),
  run by the game's graph build. Cooking `.mgraph` into a `GraphProgram` package entry stays
  open (below).
- **Keyed by fingerprint, not source.** A layout-only edit of a graph (node positions) keeps
  its program and is a cache hit; the asset id, which the fingerprint leaves out but the
  header prints, is its own input. The binding key holds only the items the program uses.
- **The shipping check reads a lock, not the game.** `graphs.lock` records source, fingerprint
  and module hashes and the back end version, so a build machine with only the engine
  checkout refuses stale code. It cannot see a binding change on its own: the game's graph
  build (its test) catches that, and either way the code is correct, since a binding change
  never changes the program.
- **xtask runs the check as a tool** (`cargo run -p euc_script_bindgen --bin
  euc-script-graphs`), as it runs `euc-verify`, so xtask does not link scripting and the tool
  builds only when a crate declares a set; a crate that declares none costs one `cargo
  metadata --no-deps`.
- **`script_emit_rust` is opt-in**, as NARR-16's tools were: the engine server's tool count,
  catalogue and VER-27's DocFreshness baseline are MCP-crate and person-checked files, so
  serving it is SCRIPT-26. `script_compile` returning `program_id` changes no schema.

Still open:
- The asset pipeline's `.mgraph` cook to a `GraphProgram` package entry (module spec "Data
  formats") needs the game's API in the cook; with the step on the cook's runner, a game whose
  cook links its bindings can call `GraphSet::build` from it.
- SCRIPT-26 (filed): serve `script_emit_rust` from the engine server.
- Packaging hook (for the packaging owner): `xtask package --game` checks the graphs with the
  workspace it checks features in (`--engine`); a game packaged from its own workspace is
  checked by `check-graphs --manifest-path` until `euc-package` takes a game manifest.
- A host that refuses to interpret a graph whose code is stale at run time is SCRIPT-25's
  compiled-only shipping path.
- Person check (delegated, Decision Maker, 2026-12-08, architect and qa-lead): met; the regenerated engine graph modules change only in the source asset id line, and the new `graphs/*.mgraph`, `graphs.ron` and `graphs.lock` are approved (batch49-ruling-b B9).
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-b.md` B9: MARK; record `reviews/done-sweep/SCRIPT-24.md`, built in #866 (`f4111ae0`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). The Done-when's `-p euc_script --features tools` run, `check-graphs -p euc_script_engine_api` and `codegen`'s `script-bindgen` step: `ci-logs/sweep2/extra-b49.log` L2 to L156 and L169 to L186 (exit 0); the other three packages' tests are in the base ci. Every dependency is `done`.

### SCRIPT-26 Serve `script_emit_rust` from the engine server

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | SCRIPT-24 | done |

**Scope.** Filed by SCRIPT-24, which built `script_emit_rust` behind
`ScriptSurface::with_emit_tool`. `euc_engine_mcp` builds its script surface with the tool on;
its tool count, `euc_engine_mcp_client`'s `catalogue.json` (its `REFRESH` command),
`docs/agents.md`'s `script` row and VER-27's DocFreshness baseline (`script_emit_rust` leaves
`unbuilt`; a baseline change is a person check) move with it. The module spec's table names
the tool `script.emit_rust` with `{program_id}`; the built tool also takes `graph`, `name` and
`context`.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) Agent surface.

**Built.** `euc_engine_mcp` registers `ScriptSurface::new(root).with_emit_tool()`, so the engine server lists `script_emit_rust`. `catalogue.json` is regenerated, `docs/agents.md`'s `script` rows gain the tool, VER-27's DocFreshness baseline drops `script_emit_rust` from the scripting spec's unbuilt names (blessed; the baseline change is a person check, approved by the delegated MCP owner, Decision Maker, 2026-12-08, batch50-ruling.md B5), and the spec's tool table names `{graph}`, `name` and `context` beside `{program_id}`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch50-ruling.md` B5: MARK; record `reviews/done-sweep/SCRIPT-26.md`, built in #936 (`1dfb1325`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### SCRIPT-25 Compiled-only graphs in shipping

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | SCRIPT-06 | done |

**Scope.** Filed by SCRIPT-06. Emitted code writes every register back to `GraphState` so both
back ends hold the same state (switching, reload carry, debugger pin values, whole-state
equivalence). Make invariant 6 true: a shipping build runs compiled graphs with no interpreter
path and no `GraphProgram` beyond the state layout and names it needs; registers no other block
reads become Rust locals with no write-back, behind a debug-only switch that keeps the
whole-state comparison; and a bench (`euc_verify` budget) records compiled against interpreted
cost per tick on the corpus, which the module spec puts at 10 to 30 times.

**Goal.** A shipped game runs its graphs only as Rust compiled into it: the interpreter is not
in the build, a graph loads from its code alone (no `.mgraph`, no program), a graph with no
matching code faults by name and fingerprint instead of being interpreted, and a build that
keeps the interpreter fails the shipping feature check with a message naming what turned it on.
Compiled code keeps a register no other block reads in a Rust local, so a tick stores only what
another block or a later tick reads; a development switch writes every register back, so the
corpus still compares whole states. The corpus agrees on everything observable without the
switch, and a bench records the speedup.

**Read first.** Module spec invariant 6, "Visual scripting" (interpreter, Rust back end),
Performance budgets ("Graph interpreter vs compiled Rust"); this build spec's SCRIPT-06 (Design:
"Registers stay in `GraphState`", "Code finds its program by fingerprint"; `compiled.rs`,
`emit_rust.rs`, `interp.rs`'s `Frame`, `host.rs`), SCRIPT-24 (graph sets, `graphs.lock`, `xtask
check-graphs`); the build-system spec's BUILD-24 (`euc_build::ship`, `DEV_ONLY_FEATURES`,
`check-ship-features`) and BUILD-34 (`xtask test-no-default`); `docs/games.md` "Graphs compiled
to Rust"; `euc_verify_harness::bench` and `verify/baselines/`.

**Change.**
- `euc_script`: `Cargo.toml` (features `default = ["interpreter"]`, `interpreter`, `tools`
  implies it; `[[test]] required-features` for the two interpreter-only test binaries);
  `src/compiled.rs` (`EMIT_VERSION` 2, `CompiledGraph` with its layout and both block
  functions, `GraphLayout`, `WriteBack`, prelude); `src/emit_rust.rs` (the first pass, guarded
  write-back, `const ALL` block functions, `layout`, `RustEmit::local_registers`); `src/ir.rs`
  (`GraphProgram::layout_only`); `src/interp.rs` (the interpreter's dispatch behind the
  feature); `src/host.rs` (`load_compiled`, modules loaded from code, the refusal, the
  write-back choice); `src/lib.rs` (`write_back`, `set_write_back`, docs); the interpreter's
  tests behind the feature; new `tests/compiled_only.rs` with its emitted code under
  `tests/compiled_only/`.
- `euc_build`: `interpreter` in `DEV_ONLY_FEATURES`; a unit test of the refusal.
- `euc_script_bindgen`: the corpus in both write-back modes and loaded from code, new tests,
  the bench, the compiled corpus emitted again. `euc_script_engine_api`: the engine graphs and
  their lock emitted again, its equivalence test in both modes.
- Docs: this WP, the module spec (Implementation status, the budget row's bench name),
  `progress.md`, `docs/games.md`; `verify/baselines/reference/euc_script.json` by
  `budgets-sync --write`.
- No new crate, no new dependency, no `layers.ron` change, no settings change.

**Design.**
- **The interpreter is a dev-only cargo feature, on by default.** `cfg` cannot be refused by a
  shipping check the way a feature can: a feature shows in `cargo tree`, so BUILD-24's rule
  refuses it with no new check, naming the crate that turned it on. On by default keeps every
  development path (tests, tools, the studio, a game's `cargo test`) as it was, as
  `euc_package`'s default `tools` does; BUILD-34's `test-no-default` builds and runs
  euc_script's tests without it, which is the shipped configuration, with nothing new in ci.
  The name is generic (`interpreter`), so a later interpreter (a WASM one for development on
  platforms without codegen) falls under the same rule. It is not a `test-*` feature: the
  studio and Play need it.
- **What the feature removes.** The interpreter's dispatch (`Frame::run`, `block`, `op` and the
  ops' evaluation) and its argument buffer, and the full write-back block function
  (`CompiledGraph` drops `run_all`, so it is never monomorphised into a shipped game), and
  `set_write_back`. The compiler, the emitter and `Frame` stay: the frame is what compiled code
  runs on, and the compiler costs nothing unless a game calls it.
- **A graph loads from its code.** Generated code carries `fn layout() -> GraphLayout`: the
  asset id and API version, start registers, variables, node slots, host item and event names,
  entries, each block's node, each delay's slot and continuation, and capabilities. That is
  exactly what the host reads at run time besides ops (the frame, entries, delays, breakpoints'
  block-to-node map, error names, `ModuleInfo`). `load_compiled` turns it into the program the
  module keeps, with no ops, source map or pin table, and records the code's fingerprint, since
  the layout's own differs. Such a module runs compiled code on either back end setting and
  faults, naming the fingerprint and `add_compiled`, when the bindings hold none. A builder
  rather than a `static`: `Entity::from_bits` is not `const`, and builder calls keep generated
  code independent of the IR's field list.
- **Refusing to interpret.** At resolution (when the bindings or the back end change), a
  module with no matching code faults through the fault policy, with the graph, the fingerprint,
  the back end version and the missing feature in the message, in a build without the
  interpreter; with it, it interprets as before. It never runs stale code.
- **Liveness.** A result needs writing back when some block reads its register through the
  frame: another block computed it, an entry's event fills it, or the block reads it before
  computing it (an earlier run's value). Rather than a separate analysis that could disagree
  with the emitter, the emitter walks the program twice: the first pass records every register
  `operand` reads through the frame, and the second writes back exactly those, guarding every
  other store with `if ALL`. Both passes use `BTreeSet`s, so the same program and options give
  the same text. Registers a direct call binds are locals and those a bindings call writes go
  through the frame, so the set depends on the options; `RustEmit::local_registers` reports it.
- **The debug switch is a const generic.** `fn b<n><const ALL: bool>` and `run::<false>` /
  `run::<true>` in `GRAPH`: one text, both behaviours, no branch in shipped code. The host
  picks with `ScriptHost::set_write_back` (development builds) and always picks `All` for a
  module with a breakpoint, so the debugger's pin values are whole. Not a setting: it is a
  debugging and testing switch with no effect a player or designer chooses.
- **Back ends still switch, and reload still carries.** Every value a block or a later tick
  reads through the frame is in the state under either mode, and the interpreter reads a
  register only after computing it in the same block or through the frame; so a module switches
  back end between ticks with no difference in anything observable. Hot reload's carry
  (`carry_state`) never carried registers.
- **Observable.** Every host call with its arguments in order, every event, fault and fault
  message, module status, op and host call counts, every variable, node slot and the begun
  flag, and every register except `local_registers`. The corpus compares exactly that under
  `Live` and the whole state under `All`.
- **Debugger and reload in shipping.** A shipped build has no debugger client, no hot reload
  (`script.hot_reload` is a development setting) and no interpreter. If a host there did set a
  breakpoint, it would hit, but a module loaded from code has no pin table (no pin values), and
  `Live` leaves locals out of `GraphState`. Reloading a graph from a program still works where
  the code for the new fingerprint is in the bindings.

**API.**

```rust
// euc_script (feature `interpreter`, default; dev-only)
pub enum WriteBack { Live, All }                     // Live is the default
pub struct GraphLayout { /* the program the host keeps for a module loaded from code */ }
impl GraphLayout {
    pub fn new(source: u128, major: u16, minor: u16) -> Self;
    pub fn registers(self, values: &[Value]) -> Self;
    pub fn variable(self, name: &str, ty: PinType, default: Value) -> Self;
    pub fn gate(self, node: u64, start_open: bool) -> Self;
    pub fn do_once(self, node: u64, start_closed: bool) -> Self;
    pub fn delay(self, node: u64) -> Self;
    pub fn host_items(self, names: &[&str]) -> Self;
    pub fn events(self, names: &[&str]) -> Self;
    pub fn entry(self, node: u64, event: EntryEvent, block: Option<BlockId>, outputs: &[Reg]) -> Self;
    pub fn block(self, node: u64) -> Self;
    pub fn delay_block(self, node: u64, slot: u32, completed: Option<BlockId>) -> Self;
    pub fn capability(self, capability: HostCapability) -> Self;
    pub fn into_program(self) -> GraphProgram;
}
pub const EMIT_VERSION: u32 = 2;
impl<C> CompiledGraph<C> {
    pub const fn new(name: &'static str, fingerprint: u64, version: u32,
        layout: fn() -> GraphLayout, run: BlockFn<C>, run_all: BlockFn<C>) -> Self;
    pub fn layout(&self) -> GraphLayout;
}
impl GraphProgram { pub fn layout_only(&self) -> GraphProgram; }
impl RustEmit { pub fn local_registers(&self, program: &GraphProgram) -> Vec<Reg>; }
impl ScriptHost {
    pub fn load_compiled<C>(&mut self, code: &CompiledGraph<C>) -> Result<ScriptModuleId, ScriptError>;
    pub fn write_back(&self) -> WriteBack;
    #[cfg(feature = "interpreter")]
    pub fn set_write_back(&mut self, write_back: WriteBack);
}

// euc_build
pub const DEV_ONLY_FEATURES: &[&str] = &["editor", "tools", "leak-sampling", "fuzzing", "interpreter"];
```

**Steps.**
1. The feature; the interpreter's dispatch and its tests behind it; the refusal at resolution.
2. `GraphLayout`, `layout_only`, `load_compiled`, modules loaded from code (fingerprint, reload,
   rollback).
3. The emitter's first pass, guarded write-back, `const ALL` blocks and `layout`;
   `EMIT_VERSION` 2; `WriteBack` and the host's choice.
4. Emit the corpus, the engine graphs and their lock again; the corpus in both modes and from
   code; `compiled_only.rs`.
5. `interpreter` in `DEV_ONLY_FEATURES`; the bench and its budget row; docs.

**Tests.** `euc_script/tests/compiled_only.rs` (runs with and without the feature):
`compiled_code_is_fresh`, `a_graph_runs_from_its_code_alone` (in Play, the module keeps a
layout equal to `layout_only`), `a_program_with_no_code_runs_only_where_the_interpreter_is_built`
(interprets with the feature; without it faults once with the fingerprint and the feature, runs
no op), `the_debug_switch_writes_every_register_back` (with the feature: `All` equals the
interpreter's state, `Live` leaves locals at their start values).
`euc_script_bindgen/tests/graph_equivalence.rs`: `every_graph_runs_the_same_on_both_back_ends`
over `All` and `Live`, the seed-1 runs loading the compiled side from code;
`switching_back_end_keeps_state` with `Live`; `compiled_layouts_are_their_programs`;
`most_results_stay_in_locals`; `live_write_back_leaves_locals_out_of_the_state`;
`a_graph_loaded_from_its_code_runs_compiled_on_either_setting`; the ignored
`bench_graph_compiled_vs_interpreted`. `euc_script_engine_api/tests/graphs.rs`:
`engine_functions_run_the_same_compiled` in both modes. `euc_build`:
`a_shipped_game_that_keeps_the_graph_interpreter_is_refused`.

**Settings.** None: the write-back switch is a debugging and testing API, and the interpreter a
build feature.

**Done when.** `cargo test -p euc_script`, `-p euc_script --no-default-features`,
`-p euc_script --features tools`, `-p euc_script_bindgen`, `-p euc_script_engine_api`,
`-p euc_build`; `cargo run -p xtask -- check-graphs -p euc_script_engine_api`,
`budgets-sync --check`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.** The emitted text is the same twice and the write-back decision comes from the
emission itself; no store is elided for a register read through the frame; shipped code has no
interpreter dispatch and no full write-back function; the refusal names graph and fingerprint;
the corpus covers both modes and loading from code.

**Built.** As above. The interpreter is `euc_script`'s default `interpreter` feature,
listed in `euc_build::DEV_ONLY_FEATURES`, so `check-ship-features`, `xtask build --profile`
(shipping) and `xtask package --game` refuse a shipped build that keeps it, naming what turned
it on. Generated code (back end version 2) carries `layout()`, and `ScriptHost::load_compiled`
runs a graph from its code alone; a module without matching code faults, naming graph,
fingerprint and the missing feature, where the interpreter is not built. Registers no block
reads through the frame stay Rust locals: over the corpus 2,949 of its 5,423 registers
(constants included), in 195 of 200 graphs. `run::<true>` writes every register back:
`ScriptHost::set_write_back(WriteBack::All)` in development builds, and any module with a
breakpoint. The corpus agrees on the whole state with `All` and on everything observable with
`Live`, with the compiled side loaded from its program or its code; the strict golden is
unchanged. `bench_graph_compiled_vs_interpreted` (the budget row's bench, renamed from
`bench_graph_interp`) times the 84 corpus graphs that run without a fault, one host each,
over 40-tick samples in release on this container: interpreted 60.9 µs, compiled 53.1 µs with
live write-back and 54.0 µs with every register written back, per tick for all 84, so
interpreted / compiled is 1.15× (median of 15) and full write-back costs about 2%. Over the
whole corpus it is 1.02×: eleven graphs run out of their op budget every tick (event and exec
loops), and that cost (events, faults, host calls through the bindings) is the same on both
back ends. The budget row (interpreter ≤ 20× slower, hard 40×) passes; the module spec's
expectation of a 10 to 30× gap does not hold for this code, because compiled code still charges
the budget and reads and writes `Value`s through the frame per op, which is most of the
interpreter's cost too. SCRIPT-27 is filed for that.

Provisional on: SCRIPT-06 and SCRIPT-24 (done), and through them SCRIPT-20, SCRIPT-21, SCRIPT-22 and MATH-15 (done); BUILD-24 and BUILD-34 for the shipping and no-default checks.

Choices:
- **A default dev-only feature, not a `cfg` or a non-default feature.** The shipping feature
  check already refuses dev-only features with the crate that turned them on, and BUILD-34 runs
  euc_script's tests without its defaults, so the shipped configuration is tested in every ci
  run with no new step. Default-on keeps development unchanged; a game opts out for shipping
  (`docs/games.md`). A non-default feature would make every development path opt in and a
  missing opt-in fail only at run time.
- **The layout travels with the code**, as a builder function, so a shipped game needs neither
  its `.mgraph` sources nor the compiler nor a cooked program entry, and the module keeps no op.
- **Liveness from the emitter's own walk**, so the elided stores are exactly the ones the code
  never reads back; a separate analysis could disagree with what `operand` reads.
- **A const generic for the switch**: no branch in shipped code, one text, and the full variant
  dropped from shipped builds with `run_all`.
- **A breakpoint forces full write-back**, so the debugger's pin values need no setting.
- **`EMIT_VERSION` 2**: every generated module changed shape, so checked-in code at version 1
  is stale and the shipping check (`graphs.lock`) and the host's version match refuse it.

Still open:
- Compiled graphs are only 1.15× faster than interpreted ones on the corpus (above); making them
  fast (typed locals across a block's frame reads, the budget charged once per block where no
  op can fault before its end, cheaper frame access) is SCRIPT-27. The module spec's "≈ 10–30×"
  and the budget row are a person's reading against that number: the row bounds the
  interpreter's slowness, so it passes however slow compiled code is.
- Cooking `.mgraph` into a package entry (SCRIPT-24's open item) is no longer needed for shipped
  graphs; tools may still want it.
- A studio workflow that turns `euc_script/interpreter` on through a game's `dev` feature is
  described in `docs/games.md`; `games_create`'s template (MCP crates) does not write it yet.

Person checks (delegated, Decision Maker, 2026-12-08, architect and qa-lead): met; `interpreter` in `DEV_ONLY_FEATURES`, the API, `EMIT_VERSION` 2 and the regenerated modules, and the `euc_script.json` bench rename (batch49-ruling-a A3).

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) invariant 6, "Visual scripting",
Performance budgets.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-a.md` A3: MARK; record `reviews/done-sweep/SCRIPT-25.md`, built in #876 (`d5df4975`), merged tree = #876's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### SCRIPT-27 Fast compiled graphs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | SCRIPT-25 | done |

**Scope.** Filed by SCRIPT-25, whose bench (`bench_graph_compiled_vs_interpreted`) measured
compiled graphs at 1.15× the interpreter's speed over the corpus's fault-free graphs, against the
module spec's 10 to 30×. Compiled code charges the op budget before every op and reads every
operand a block did not compute through the frame as a `Value`. Charge the budget once per run
of ops that cannot fault part way (keeping the same op counts and the same op at which a budget
runs out, as the corpus checks), read registers a block reads more than once into typed locals
once, and make the frame's typed reads and host calls cheaper; keep the corpus whole-state with
`WriteBack::All` and observable with `Live`. Record the speedup with the same bench, and the
module spec's budget row against it.

**Goal.** Compiled graphs spend their time on the graph's own work: a block charges the op
budget once per run of ops whose effects nothing can see before the run ends, results of
variable reads and host reads are typed locals like every other result, each register a block
reads through the frame is read once, and the frame's reads, the breakpoint check and the host's
per-run bookkeeping cost almost nothing when unused. Behaviour is the interpreter's to the op:
the same op counts, the same op at which a budget runs out, the same faults and messages, the
corpus whole-state under `WriteBack::All` and observable under `Live`, the strict golden
unchanged. The bench records the speedup on the corpus and on op-bound graphs, with where the
remaining time goes.

**Read first.** Module spec "Visual scripting" (interpreter, Rust back end), invariant 6,
Performance budgets ("Graph interpreter vs compiled Rust"); this build spec's SCRIPT-06
(`Frame`, `emit_rust.rs`, `rt`) and SCRIPT-25 (write-back, `const ALL` blocks, the bench and its
Built paragraph); `euc_script_bindgen/tests/graph_equivalence.rs` and `run.rs` (what
"observable" is); `euc_verify_harness::bench`.

**Change.**
- `euc_script`: `src/emit_rust.rs` (charge groups, typed results of `var.get`, `host.get` and
  calls through the bindings, frame reads cached per block, the stability pass);
  `src/compiled.rs` (`EMIT_VERSION` 3; `rt`'s value readers); `src/interp.rs` (`Frame::charge_n`,
  `charge_end`, `var`, `host_value`, `host_call_value`; typed reads without copying a `Value`;
  `end_block` inlined with an early return; the interpreter's `host_get` and `host_call` on the
  new methods so both back ends share them); `src/host.rs` (no stopwatch and no program clone
  for a module with nothing to run).
- `euc_script_bindgen`: the corpus emitted again; new op-bound bench graphs
  (`tests/graph_equivalence/logic.rs`, emitted under `tests/graph_equivalence/logic/`), run on
  both back ends and timed by the bench. `euc_script_engine_api`: engine graphs and
  `graphs.lock` emitted again. `euc_script`: `tests/compiled_only/` emitted again.
- Docs: this WP, the module spec (Implementation status), `progress.md`.
- No new crate, dependency, setting or `layers.ron` change; the budget row is unchanged, so its
  baseline file needs no re-sync (`budgets-sync --check`).

**Design.**
- **Quiet ops and charge groups.** In `run::<false>` an op is quiet when it cannot fault and
  only binds Rust locals no block reads through the frame: arithmetic, makes and breaks, time
  and wind, a copy into a local. A group is a run of quiet ops and the next op or the
  terminator; the block charges the group once (`charge_n`) before it. If the budget holds `b`
  ops fewer than the group's `n`, the interpreter would run `b` quiet ops (which change nothing
  anyone can see) and fault charging the next, so `charge_n` takes `b`, counts `b` ops and
  returns the same budget fault: the same op count and fault at the same op. A group that ends
  at the terminator charges with `charge_end`, which on `b == n - 1` also records a breakpoint
  hit first, as the interpreter does when only the terminator's charge fails. `run::<true>`
  charges every op, since every result there is written back.
- **Typed results.** `var.get`, `host.get` and a call through the bindings with a result bind a
  typed local, written back under the usual rule, instead of writing the frame and reading it
  back. Both depend on the register's type at run time (a host value converts to it), so the
  emitter does this only for a register no op or entry can give another type (a stability pass
  over copies, variable loads and entry outputs, to a fixed point); others keep the frame path.
- **Frame reads once.** The first read of a register through the frame in a block, per wanted
  type, becomes a `let` of the typed read, and later reads in the block use it; an op that
  writes the register through the frame drops it. Reads are pure, so reading earlier changes
  nothing.
- **Shared rules.** The frame's typed reads are `rt`'s value readers on a borrowed `Value`, and
  the interpreter's `host_get`/`host_call` are `host_value`/`host_call_value` plus a write, so the
  back ends cannot disagree on a conversion or a message.
- **Host bookkeeping.** `run_entries` and `run_delays` start their stopwatch and clone the
  program only when an entry matches or a delay fires; `end_block` returns at once when the
  module has no breakpoint. Same results, less fixed cost per module and event.
- **`EMIT_VERSION` 3**: the generated functions change shape, so code at version 2 is stale.
- **The bench.** `bench_graph_compiled_vs_interpreted` keeps its corpus measurement (the
  recorded ratio) and adds op-bound graphs (loops of core maths, no host calls), printing both.
  The corpus spends most of a tick in the host (events, the probe's call log, host calls through
  the bindings), which both back ends share, so its ratio is bounded by that share; the op-bound
  graphs show the code's own speed.

**API.**

```rust
// euc_script
pub const EMIT_VERSION: u32 = 3;
impl<C> Frame<'_, C> {
    pub fn charge_n(&mut self, n: u64) -> Result<(), String>;
    pub fn charge_end(&mut self, n: u64, block: BlockId) -> Result<(), String>;
    pub fn var(&self, var: u32) -> Result<Value, String>;
    pub fn host_value(&mut self, item: u32, want: PinType) -> Result<Value, String>;
    pub fn host_call_value(&mut self, item: u32, args: &[Value], want: Option<PinType>)
        -> Result<Option<Value>, String>;
}
pub mod rt { pub fn bool_of(v: &Value) -> bool; pub fn int_of(v: &Value) -> i64; /* one per pin type */ }
```

**Steps.**
1. Frame methods, `rt` readers, the interpreter on them; host bookkeeping.
2. Emitter: stability, typed results, cached reads, charge groups; `EMIT_VERSION` 3.
3. Emit the corpus, the engine graphs, `graphs.lock` and `compiled_only` again; equivalence in
   both modes; the strict golden unchanged.
4. Logic graphs, their code and equivalence; the bench; docs.

**Tests.** `euc_script` unit tests: `charge_n` takes what is left and counts it on a shortfall;
`charge_end` records a breakpoint hit only when the terminator's charge is the one that fails.
`euc_script_bindgen/tests/graph_equivalence.rs`: the existing corpus tests (both modes, tight
budgets, from code), `logic_graphs_run_the_same_on_both_back_ends`,
`logic_code_is_fresh`, `charges_are_grouped` (the corpus's code charges fewer times than it has
ops), the ignored bench. `graph_equivalence_strict.rs` unchanged and passing.

**Settings.** None.

**Done when.** `cargo test -p euc_script`, `-p euc_script --no-default-features`,
`-p euc_script_bindgen`, `-p euc_script_engine_api`; `check-graphs -p euc_script_engine_api`,
`budgets-sync --check`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.** No quiet op has an effect anyone can see before its group ends; the shortfall path
counts the ops the interpreter would; typed results only for stable registers; the corpus passes
with tight budgets in both modes; the emitted text is the same twice.

**Built.** As above, with two more changes found by profiling: generated `run`
functions run a path's blocks in turn instead of returning to the host after each (`BlockFn`'s
contract allows either), and the ops a module ran in a tick are now the budget it used, so a
charge touches one counter; a variable store of the variable's own type skips the conversion
(both back ends). Generated code is back end version 3; the corpus, the logic graphs, the
engine graphs with `graphs.lock` and `compiled_only` are emitted again. The corpus passes on
both back ends whole-state under `All` and observable under `Live`, tight budgets included;
the logic graphs pass at every budget from 1 to 40 in both modes, so a budget runs out inside
every charge group and at every terminator; the strict golden is unchanged. Shipped code
charges 4,103 times for the corpus's 6,279 ops and terminators, and 39 times for the logic
graphs' 125.

Measured in release on this container (`bench_graph_compiled_vs_interpreted`, median of 15
samples of 40 ticks, three runs): the corpus's 84 fault-free graphs take 34.8 to 43.5 µs per
tick interpreted and 26.7 to 32.9 µs compiled, 1.31 to 1.32× (SCRIPT-25 measured 57.2 µs
against 50.5 µs, 1.13×, at the start of this WP on the same container; compiled code is about
1.9× faster, and the interpreter about 1.6× faster from the shared changes). The four
op-bound logic graphs take 17.8 to 21.6 µs interpreted and 3.3 to 4.1 µs compiled, 5.3 to
5.5×. Instruction counts (callgrind, 400 ticks) agree: corpus 143.0 M against 93.2 M
(SCRIPT-25's code: 165.3 M against 129.5 M), logic graphs 113.9 M against 17.2 M (6.6×).

Why the corpus cannot show 10×: of the 93.2 M instructions a compiled corpus run takes, the
generated code is 6.3 M (7%). The rest is the same on both back ends: the host's per-module
and per-event work in `tick` and `drain` (28.7 M), allocation for event names and the probe's
call log (about 29 M), stopwatches (about 6 M), host calls through the bindings and the probe's
closures (about 8 M) and the bench's own loop (about 7.5 M). With generated code at zero cost
the corpus ratio would be at most 1.6×. On op-bound graphs the remaining cost is per block:
each block checks its breakpoint, charges, returns a `Step` and writes back every register
another block reads, about 40 instructions with three to five ops in it, against about 100
instructions per op on the interpreter. SCRIPT-28 is filed for both.

Provisional on: SCRIPT-25 (done) and through it SCRIPT-06 and SCRIPT-24 (done).

Choices:
- **Charge groups, not a cheaper charge.** A charge is a compare and a subtract; grouping
  removes most of them and is exact because only quiet ops are grouped ahead of the op that
  can fault or be seen, and the shortfall path charges what is left. `run::<true>` keeps a
  charge per op, which keeps the debug switch's whole state exact op by op.
- **Typed results only for stable registers**, from a fixed-point pass over copies, variable
  loads and entry outputs, because a host value converts to the register's current type and a
  copy or load of another type would change it.
- **Cached reads per block and accessor**, dropped when the register is written through the
  frame: the simplest rule that is exact, and the compiler can keep them in registers.
- **Shared rules moved, not copied.** `rt`'s value readers back the frame's reads, and the
  interpreter's `host_get`/`host_call` are the new value methods plus a write, so a conversion
  or message cannot differ between back ends.
- **The host's cheaper bookkeeping** (no stopwatch or program clone for a module with nothing
  to run, matchers inlined, ops from the budget) is in scope because the bench's ratio is
  bounded by it, and it is a pure cost with no behaviour.
- **The corpus ratio stays the recorded number**, with the logic graphs printed beside it, so
  the budget row keeps reading what SCRIPT-25 recorded; the row and its baseline file are
  unchanged (`budgets-sync --check`).

Still open:
- The module spec's "≈ 10–30×" is not met: 1.3× on the corpus (host-bound, above) and 5.3 to
  5.5× on op-bound graphs. SCRIPT-28 holds the next steps; the spec is unchanged.
- The bench's host cost is partly the probe's (a `String` and a `Vec` per call logged); a
  game's bindings would cost less, so a game's ratio sits between the two numbers.

Person check:
- Approved (delegated scripting owner, Decision Maker, 2026-12-08), batch50-ruling.md B6. `EMIT_VERSION` 3 and the generated file shape (`if !ALL { f.charge_n(..)?; }` group charges,
  `f.var`/`f.host_value`/`f.host_call_value` typed results, `let f<reg>_<type>` reads, the `run`
  loop); every checked-in generated module changed, and the new
  `euc_script_bindgen/tests/graph_equivalence/logic/`.
- Approved (delegated scripting owner, Decision Maker, 2026-12-08), batch50-ruling.md B6. The public API above, and `BlockFn` now allowed to run a whole path.
- Not this WP's acceptance; read on SCRIPT-28 (batch50-ruling.md B6). The module spec's 10–30× against these numbers (the expectation is a person check; the
  budget row bounds the interpreter's slowness, so it passes).
- The `eucalyptus` MCP server did not connect in this container, so the board was not updated.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) "Visual scripting", Performance
budgets.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch50-ruling.md` B6: MARK; record `reviews/done-sweep/SCRIPT-27.md`, built in #881 (`b7226edb`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe, and `ci-logs/sweep2/extra-b50.log` (check-graphs)). Every dependency is `done`.

### SCRIPT-28 Compiled graphs across blocks and a lighter host tick

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | SCRIPT-27 | done |

**Scope.** Filed by SCRIPT-27, which measured compiled graphs at 1.3× the interpreter over the
corpus (where generated code is 7% of a compiled tick; the host's event dispatch, allocation
and bookkeeping are the rest) and 5.3 to 5.5× on op-bound graphs (where each block's fixed
cost, about 40 instructions, dominates). Two parts. Compiled code: keep registers in Rust
locals across the blocks of one path where no other path or later tick reads them (a liveness
analysis across blocks, in the emitter, still exact under `WriteBack::All`), and inline a
block's single successor where the path cannot loop, so block boundaries cost nothing. The
host: dispatch events to modules by an index built at load (event kind and custom name to the
entries that take it) instead of a scan of every module's entries per event, keep event names
without a `String` per raise, and time a module once per tick rather than per run. Keep the
corpus, the logic graphs and the strict golden as SCRIPT-27 left them, and measure with the
same bench; the module spec's 10 to 30× is a person's reading against the result.

**Goal.** A block boundary inside one path costs a compare and a jump, a register one block
computes and a later block of the same run reads stays a Rust local, and the host's cost per
event and per module is a lookup, with no allocation for an event a graph raises or a name the
host already knows and one clock read per module run. Behaviour is SCRIPT-27's to the op: the
same op counts, the same op at which a budget runs out, the same faults, messages and
breakpoint hits, the corpus whole-state under `WriteBack::All` and observable under `Live`, the
logic graphs' budget sweep, the strict golden unchanged. Both back ends share the host's
savings; the bench reports absolute per-tick times beside the ratios.

**Read first.** Module spec "Visual scripting" (interpreter, Rust back end, events), invariant
6, Performance budgets; this build spec's SCRIPT-06, SCRIPT-25 and SCRIPT-27 (their Built
paragraphs: write-back, charge groups, the bench); `euc_script/src/host.rs` (`tick`, `drain`,
`run_entries`), `interp.rs` (`ScriptEvent`, `Frame::emit`, `sequence`, `delay`),
`emit_rust.rs`; `euc_script_bindgen/tests/graph_equivalence/run.rs` (what "observable" is).

**Change.**
- `euc_script`: `src/emit_rust.rs` (path analysis, registers across blocks, inlined
  successors, one `run` function); `src/compiled.rs` (`EMIT_VERSION` 4); a new `src/events.rs`
  (event names, the queued event, each module's entry index); `src/host.rs` (dispatch by index,
  timing per run boundary); `src/interp.rs` (`Frame::emit` queues an id; `Frame` carries the
  module's event ids); `src/lib.rs` (the host's name table and queue).
- Generated code emitted again: the corpus and logic graphs (`euc_script_bindgen`), the engine
  graphs and `graphs.lock` (`euc_script_engine_api`), `euc_script`'s `tests/compiled_only/`.
- Docs: this WP, the module spec (Implementation status), `progress.md`; the bench's baseline
  re-synced (`budgets-sync`).
- No new crate, dependency, setting or `layers.ron` change. `ScriptEvent` and the host's raise
  methods keep their signatures.

**Design.**
- **Paths.** A run of generated `run` starts at a block the host can start at (an entry's
  block, a sequence's target, a delay's continuation) and follows in-path edges (goto, both
  branch targets, a gate's exit, a do-once's and a zero-tick delay's continuation). A forward
  must-be-local analysis over those edges (a start block begins with nothing; a block's out set
  is what it binds as a local and does not write through the frame afterwards, plus its in set
  less what it writes through the frame) gives each block the registers every way into it has
  in a local. A read of such a register uses the local, and a register no block reads through
  the frame any more is no longer written back under `Live` (and `RustEmit::local_registers`
  lists it, so the equivalence test leaves it out of the observable state). The gen and kill
  sets come from a pass with no seeds, which binds no more than a seeded pass, so the analysis
  is sound; the emitter still walks the program the same way in its usage pass and its output
  pass, so the write-back decision is the emitted code's own.
- **One function, inlined successors.** `run` is one function: a `loop` over a `match` on the
  block, one arm per block that is a start or has more than one way in; a block whose only way
  in is a goto from one other block is emitted inline after it, in the same scope, so the
  locals and frame reads of the block before carry over. Registers some arm reads from a local
  it did not bind are declared once at the top of `run` and assigned, not shadowed, wherever
  they are bound. Charges, breakpoint checks (`end_block`) and terminators keep their order.
- **Event index.** The host keeps a table of event names with dense ids (`events::EventNames`),
  filled from every loaded program's entries and emitted names; it never shrinks. Each module
  keeps an entry index built from its program against that table (rebuilt when its program
  changes): the entries for begin-play, tick, each custom name, and each trigger name (its own
  entries and the any-trigger ones, in entry order) or any other trigger. The queue holds an
  event kind, a name id (or, for a name no program knew when it was raised, the name, looked up
  again when it runs) and the other entity. `Frame::emit` queues the program's id for the
  name; `raise_custom` and `trigger_enter` allocate only for a name no program has. Dispatch
  order (modules in load order, entries in entry order) is unchanged.
- **Timing.** A module's time is read once per run: from the end of the last module run (or
  the end of the tick's setup) to the end of its own, in nanoseconds summed over the tick, so
  the host's dispatch to a module counts as its time and two runs in a row share one clock
  read. A module that runs nothing reads no clock.
- **`EMIT_VERSION` 4**: generated functions change shape, so code at version 3 is stale.

**API.** `ScriptEvent` and the host's raise methods keep their signatures; generated code
calls three new frame methods:

```rust
// euc_script
pub const EMIT_VERSION: u32 = 4;
impl<C> Frame<'_, C> {
    /// `charge_n` for a group that runs over the ends of blocks: on a short budget, checks the
    /// breakpoint of each block (charges before its terminator, block) the run finished.
    pub fn charge_over(&mut self, n: u64, ends: &[(u64, BlockId)]) -> Result<(), String>;
    /// `sequence` that queues every target but the first and gives the first.
    pub fn sequence_first(&mut self, targets: &[Option<BlockId>]) -> Option<BlockId>;
    /// `var` read in place with one of `rt`'s value readers.
    pub fn var_as<T>(&self, var: u32, of: fn(&Value) -> T) -> Result<T, String>;
}
```

**Steps.**
1. Host: names, queue, entry index, timing; the interpreter's tests and the corpus unchanged.
2. Emitter: paths, must-be-local analysis, one `run` with inlined successors; `EMIT_VERSION` 4.
3. Emit every checked-in generated module again; equivalence in both modes; strict golden.
4. Bench before and after, baseline re-synced, docs.

**Tests.** `euc_script` unit tests: events raised by name before the graph that takes them is
loaded still run; an any-trigger entry and a named one run in entry order; a graph's emitted
events reach other modules in load order; an event no program names dispatches nothing and is
counted. `euc_script_bindgen/tests/graph_equivalence.rs`: the existing corpus and logic tests
(both modes, tight budgets, from code), `charges_are_grouped`, `most_results_stay_in_locals`,
and new `registers_cross_blocks_in_locals` (the logic graphs keep a register computed in one
block and read in another out of the frame) and `successors_are_inlined` (the logic graphs'
code has fewer `match` arms than blocks). `graph_equivalence_strict.rs` unchanged and passing.

**Settings.** None.

**Done when.** `cargo test -p euc_script`, `-p euc_script --no-default-features`,
`-p euc_script_bindgen`, `-p euc_script_engine_api`; `check-graphs -p euc_script_engine_api`,
`budgets-sync --check`, `check-plan`; `cargo run -p xtask -- ci`.

**Review.** The must-be-local analysis only seeds what every way in binds; a hoisted register is
never shadowed; starts include every sequence target and delay continuation; an inlined block
has exactly one way in; dispatch order is load order then entry order; a name raised before
its graph loads still runs; the emitted text is the same twice.

**Built.** As above, with three more changes found by profiling: a charge group runs
on over an inlined goto into the next block (`Frame::charge_over`, which on a short budget
checks the breakpoint of every block whose ops the interpreter would have finished, then gives
the same fault); a sequence runs on at its first target and queues the rest
(`Frame::sequence_first`, the interpreter's order), so a loop through a sequence stays in one
run and keeps its locals; and a typed variable read borrows the value (`Frame::var_as`) instead
of copying a `Value`. Generated code is back end version 4; the corpus, the logic graphs, the
engine graphs with `graphs.lock` and `compiled_only` are emitted again. The corpus passes on
both back ends whole-state under `All` and observable under `Live`, tight budgets and code-only
loading included; the logic graphs pass at every budget from 1 to 40 in both modes; the strict
golden is unchanged. Over the corpus 4,201 of 5,423 registers stay in locals (SCRIPT-27: 2,949),
`run` has 1,141 arms for 1,692 blocks, and shipped code charges 3,318 times for 6,279 ops and
terminators (SCRIPT-27: 4,103); the logic graphs have 10 arms for 16 blocks and 22 charges for
125.

Measured in release on this container (`bench_graph_compiled_vs_interpreted`, median of 15
samples of 40 ticks, three runs). At the start of this WP SCRIPT-27's code took 50.3 µs per
tick interpreted and 38.5 µs compiled on the corpus's 84 fault-free graphs (1.32×), and 24.9
against 4.8 µs on the four logic graphs (5.33×). Now: corpus 41.6 to 43.0 µs interpreted and
28.1 to 29.2 µs compiled, 1.49 to 1.50× (every register written back: 29.0 to 30.8 µs); logic
graphs 26.5 to 27.0 µs against 3.3 to 3.4 µs, 7.96 to 8.09×. The host changes alone took the
corpus to about 44 and 30 µs (both back ends gain, as expected). Instruction counts (callgrind,
400 ticks) agree: corpus 131.7 M interpreted against 80.3 M compiled (SCRIPT-27: 143.0 M against
93.2 M), logic graphs 111.7 M against 8.5 M, 13.1× (SCRIPT-27: 113.9 M against 17.2 M).

Where the compiled corpus tick goes now (callgrind, self cost): generated code about 4.6 M
(6%); the host's tick and dispatch about 33 M of fixed work per host, module and event (the
bench runs each graph in a host of its own, 84 hosts, so per-host costs count 84 times); the
probe's call log and the bindings' closures, with their allocations, about 23 M; clock reads
about 7 M (two per host tick, about 20 ns each on hardware); frame calls about 5 M. With
generated code free the corpus ratio would be at most about 1.7×, so the corpus cannot show 10×
on any back end; a game with many graphs in one host pays the per-host work once. On op-bound
graphs the remaining cost per block is the budget charge through the frame (a load, compare and
store each group), the breakpoint check, the match's jump at each arm and variable access
through the frame's `Vec<Value>`.

Provisional on: SCRIPT-27 (done) and through it SCRIPT-25, SCRIPT-06 and SCRIPT-24 (done).

Choices:
- **One `run` function with inlined arms**, not block functions with a struct of locals: the
  compiler sees a whole path, inlined blocks share a scope (their locals and frame reads carry
  over with no analysis), and only registers an arm reads from a local it did not bind are
  declared at the top. A graph with no arm that continues gets a plain match, so no code is
  unreachable.
- **Must-be-local seeds from a pass with no seeds.** A seeded pass binds no fewer locals (a copy
  binds when its source is a local), so the seeds are sound; the usage and output passes then
  walk the program identically, so the write-back decision stays the emitted code's own.
- **Starts are entries, sequence targets after the first and delay continuations**: the blocks
  the host's `run_with` can start a run at. Unreachable blocks get no seeds.
- **`charge_over` rather than ending a group at each block**: an inlined goto has no effect, so
  only the breakpoint checks a short budget would have reached differ, and the cold path makes
  them. (In shipped code a module with a breakpoint runs `run::<true>`, which charges per op, so
  this path is for exactness, not speed.)
- **Event names by id, unknown names as text in one buffer.** Interning every raised name would
  grow the table with names no graph takes; keeping them as text in a buffer emptied with the
  queue allocates nothing in steady state and still reaches a graph loaded between the raise
  and the tick. The table is a lookup-only `HashMap` with a fixed FNV-1a hasher (the clippy
  rule's allowed pattern), never iterated.
- **One clock read per module switch**, not per run: a module's time now includes the host's
  dispatch to it, and is summed in nanoseconds, so short runs no longer round to zero
  (`cpu_us_last_tick` reads a little higher than SCRIPT-27's per-run sum of whole microseconds).
- **The corpus ratio stays the recorded number** with the logic graphs printed beside it, as in
  SCRIPT-27; the budget row and its baseline file are unchanged (`budgets-sync --check`), so
  there was nothing to re-sync.

Still open:
- The module spec's "≈ 10–30×": op-bound logic graphs reach 13× in instructions and 8× in time;
  the corpus is 1.5× and bounded near 1.7× by work both back ends share (above). No follow-up is
  filed: the next steps on op-bound graphs (a budget counter kept in a local across a run and
  written back at its end, variable reads cached across a run) change the frame contract and
  would need their own measurement first.
- Person checks (delegated, Decision Maker, 2026-12-08, architect and qa-lead): met; the 10–30× reading (the module spec now gives the measured figures), `EMIT_VERSION` 4 and the generated shape, the `Frame` methods and `cpu_us_*` (batch51-ruling B3).

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) "Visual scripting", Performance
budgets.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch51-ruling.md` B3: MARK; record `reviews/done-sweep/SCRIPT-28.md`, built in #884 (`acb7b231`), merged tree = #884's head, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri). Every dependency is `done`.

### SCRIPT-29 A plugin's build fingerprint covers the engine source

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | SCRIPT-23 | done |

**Scope.** Filed by the review of PR #926 (`reviews/p4m-pr926-review-a.md` C3). `BUILD_FINGERPRINT`
hashes the toolchain, target, profile, flags, features and `Cargo.lock`, but not the engine's
own source. A plugin built against an older path checkout of the `euc_*` crates, with the same
lock, passes the header check while its `World` (or any engine type it shares with the host)
has a different layout; since SCRIPT-23 the library calls the host's interners through
pointers it reads from that `World`, so a layout change reaches an indirect call. Fold a hash of
the engine source the host was built from (the `euc_*` crates a plugin links) into the
fingerprint, computed at build time without reading the network, or, if that cannot be made
stable across checkouts of the same commit, state the limit where `PLUGIN_ABI` and the
fingerprint are documented. Test: a library built from a changed `euc_ecs` source is refused
with the same error as a toolchain mismatch.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (native plugins), SCRIPT-14, SCRIPT-23.

**Built.**
- *What is hashed.* `euc_script`'s build script (fingerprint scheme 2) adds the engine source to
  `BUILD_FINGERPRINT`: `src/engine_source.rs`, included by the build script with `#[path]` and
  compiled into the crate only for its tests, follows every `euc_*` key in `euc_script`'s
  dependency tables other than `[dev-dependencies]` (target tables and `[dependencies.euc_x]`
  included, optional ones too), resolved through `[workspace.dependencies]` `path` entries,
  transitively, and hashes each crate's `Cargo.toml`, `build.rs` and every file under `src/`, by
  workspace-relative path and length-framed bytes, with `\r\n` read as `\n`. Hidden files and
  editor leftovers (names ending `~`, `.orig`, `.rej`, `.bak` or `.swp`) are skipped, so a
  `.DS_Store` or a backup does not make a host and plugin of one commit refuse each other
  (review S2; `include_str!` of such a file would need it renamed). No network, no new
  dependency (blake3 was already the build script's), and the same bytes for any checkout of one
  commit. Each crate's `Cargo.toml`, `build.rs` and `src/` are `rerun-if-changed`, so the
  fingerprint follows an edit; a failed walk reruns on the workspace manifest and the crate's
  own folder, so a repaired checkout is read again (L1). The build script also emits the walk's
  own digest as `ENGINE_SOURCE_DIGEST`, which a test recomputes (L3).
- *Refusal.* A library built against another engine checkout with the same lock carries another
  fingerprint, and `DynLib::create_plugin` refuses it with the same `fingerprint mismatch` as a
  toolchain change, whose message now names engine source (L2) (`library_with_wrong_fingerprint_is_refused_and_nothing_changes`).
- *Limits, documented in `plugin.rs`:* the closure is `euc_script`'s, not the plugin's, so an
  engine crate a plugin links that `euc_script` does not is not covered (SCRIPT-30, since built, covers the whole engine); a file outside a crate's `src/` that the crate includes is
  not hashed; a `euc_*` dependency the workspace manifest gives no path for is hashed by name,
  with a build warning; a walk that fails is hashed as a failure, so such a build's plugins are
  refused rather than trusted.

Tests: `the_walk_follows_linked_engine_crates_and_skips_test_only_ones`,
`a_changed_linked_source_changes_the_fingerprint_input_and_nothing_else_does` (a linked crate's
layout change and an added file change it; a test-only crate, a test file, `\r\n`, hidden files
and editor leftovers do not),
`a_dependency_the_workspace_cannot_place_is_named`,
`the_built_fingerprint_holds_this_walk_s_digest`, and
`this_crate_s_fingerprint_covers_the_engine_crates_it_links` (`euc_ecs`, `euc_kernel`,
`euc_memory` and `euc_platform` in, `euc_verify_harness` out) (the walk tests since replaced by SCRIPT-30's, 3ede7772). By hand: a comment appended to
`euc_ecs/src/lib.rs` changed the built `BUILD_FINGERPRINT`, and reverting it restored it. The
plugin reload tests still pass, since the fixture and host are built from one source. Checks:
`cargo test -p euc_script`; clippy with and without default features; `cargo run -p xtask --
ci`. Not done: an end-to-end test that builds a plugin library from a modified copy of the
engine, which would build the engine twice.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch49-ruling-b.md` B10: MARK; record `reviews/done-sweep/SCRIPT-29.md`, built in #942 (`de726364`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Reviewed in `reviews/p4m-pr942-review.md`; its carries are met (S1 built as SCRIPT-30). Every dependency is `done`.

### SCRIPT-30 A plugin's fingerprint covers every engine crate it links

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | SCRIPT-29 | done |

**Scope.** Filed by the review of PR #942 (`reviews/p4m-pr942-review.md` S1). SCRIPT-29 hashes
the source of `euc_script`'s own `euc_*` closure (12 crates), but a plugin also links engine
crates `euc_script` does not, such as `euc_gameplay` or `euc_physics`. rustc's `TypeId` depends
on the crate name and Cargo's metadata, not its source, so a plugin built against another
checkout of such a crate can register a component under the host's `TypeId` with another
layout. Cover them: either hash every `euc_*` `path` entry of the workspace manifest (about
1,500 files and 29 MiB at the time of the review), or have the plugin crate's own build helper
emit a fingerprint over the crates it links. Measure the build-time cost of the chosen way
(`euc_script` and what depends on it rerun their build script on any engine edit if the whole
engine is hashed). Test: a library built against a changed source of an engine crate outside
`euc_script`'s closure is refused with the fingerprint mismatch.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (native plugins), SCRIPT-29.

**Built.**
- *The way chosen: the whole engine.* `engine_source` now seeds its walk with every `euc_*`
  crate the workspace manifest's `[workspace.dependencies]` places by `path`, then the root, and
  follows the `euc_*` crates any of them link as before, so a linked crate with no path is still
  named in `missing`; a placed crate with no `Cargo.toml` is named there too. A plugin's own
  build helper was not chosen: the host cannot know, at its build, which crates a plugin will
  link, so it would need a fingerprint per crate set.
- *Cost, measured.* 108 crates, about 30 MB of `Cargo.toml`, `build.rs` and `src/`, hashed by the
  build script in about 1.4 s (an unoptimised build script, as Cargo builds them in every
  profile). Only four crates depend on `euc_script` (`euc_script`, `euc_script_bindgen`,
  `euc_script_engine_api`, `euc_engine_mcp`), so an edit to any engine crate now also reruns the
  build script and rebuilds those: `cargo build -p euc_script` after an edit to `euc_physics`,
  which it does not link, took 2.2 s; with nothing changed, 0.18 s (no always-dirty rerun).
- *Docs.* `plugin.rs`, the build script and `engine_source.rs` say the whole engine is covered.

Tests: `the_walk_covers_every_engine_crate_the_workspace_places` (a crate the root only
dev-depends on is covered), `a_changed_engine_source_changes_the_fingerprint_input_and_nothing_else_does`
(now also: a change to a crate outside the root's closure changes it),
`a_placed_crate_with_no_manifest_is_named`, and `this_crate_s_fingerprint_covers_the_whole_engine`
(`euc_gameplay`, `euc_physics` and `euc_verify_harness` in, and as many crates as the workspace
places). `the_built_fingerprint_holds_this_walk_s_digest` still ties the build script to the
walk. Not done, as for SCRIPT-29: an end-to-end test that builds a plugin library against a
modified copy of the engine.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch50-ruling.md` B7: MARK; record `reviews/done-sweep/SCRIPT-30.md`, built in #943 (`3ede7772`), on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; reviewed in `reviews/p4m-pr943-review.md`). Every dependency is `done`.

### SCRIPT-31 The plugin host keeps a plugin that holds a replay keyframe hook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | REPL-41 | done |

**Scope.** Filed by the review of REPL-41's draft (`reviews/p4m-repl41-draft-review.md` F2).
A replay keyframe source or sink (`ReplicationServer::add_keyframe_source`,
`ReplicationClient::add_keyframe_sink`) is a plain `fn`, which a native plugin can register.
REPL-41's ruling R4 says a plugin that registered one is not unloaded while the replication
server or client that holds it lives, but that is only documented: nothing in the plugin host
enforces it, so an unload would leave a hook pointing into an unmapped library. Have
`ScriptHost::unload_plugin` refuse, with an error naming the hook, while a replication server or
client holds a keyframe hook whose `fn` lies in the plugin's library, or have the replication
hooks hold a guard the host checks. Test: a plugin that registered a keyframe source is refused
an unload until the server is dropped, and unloads after.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (native plugins);
[replication.md](../../modules/networking/replication.md) (keyframe hooks).

**Plan and ruling.** `plans/p4m/script31-plan.md`, approved with conditions R1 to R8 in
`reviews/p4m-script31-plan-ruling.md`, which set the size to M.

**Built.**
- *Code pins (`euc_kernel::code_pin`).* `CodePin::new(name, addr)` records a code address a
  holder outside the `World` keeps, and dropping the pin removes it; `CodePin::of_type::<T>(name)`
  pins the address of an empty function instantiated for `T` in the calling crate (R6).
  `pins_in(range)` and `any()` list live pins by name, and `unmap_if_clear(range, unmap)` holds
  the registry's lock across the check and the unmap, so no pin enters the range between them
  (R3); `None` for the range refuses while any pin lives (R2). No unsafe code; its tests run
  under Miri (`xtask miri`'s `code_pin::` filter).
- *One registry for host and library.* A plugin library links its own copy of `euc_kernel`,
  with its own statics, so a pin its code made would land in a registry the host never reads.
  `export_plugin!` therefore also exports `euc_plugin_link_code_pins`
  (`PLUGIN_LINK_SYMBOL`, `fn(&'static code_pin::Registry)`), which calls `code_pin::link` on the
  library's copy, and `DynLib::create_plugin` calls it with the host's registry
  (`code_pin::host_registry`) after the header and type checks and before `create`, so no
  plugin code runs unlinked; a library without it is refused. That is a new requirement on a
  library, so `PLUGIN_ABI` is 3. Each `CodePin` keeps the registry it was added to and is
  removed from that one, so a pin made in a library's own registry can never remove a host pin
  with the same id (each registry counts ids from 1). Found while writing the fixture test (the
  plan assumed one registry); the first version linked through a provided `GamePlugin` method
  after `create`, which the early review (`reviews/p4m-script31-review.md` F1, F2) showed left
  pins made in `create` unseen and could be overridden by safe code.
- *Replication.* `add_keyframe_source` and `add_keyframe_sink` (and `ReplayPlayer`'s, through
  the client) keep one pin per hook, named "`` `name` keyframe source ``" or "sink", which drops
  with the server or client.
- *The image's span (R1).* `euc_platform::DynLib::image_range(symbol)` and
  `PluginInstance::image_range`: on Linux, the `dl_iterate_phdr` record one of whose `PT_LOAD`
  segments holds the symbol's address, from its lowest to its highest `PT_LOAD` (crash.rs's
  visitor now also records every `PT_LOAD`; no second walker); on Windows, `GetModuleHandleExW`
  from the address and `K32GetModuleInformation` (`Win32_System_ProcessStatus` feature);
  `None` on macOS and under Miri. Checked with `cargo clippy --target x86_64-pc-windows-msvc`
  and `aarch64-apple-darwin` (`--no-default-features`), not run there: the Windows span is
  untested, as nothing runs the gate on Windows.
- *The host (R4, R5).* `PluginInstance::into_library` drops the plugin value and returns a
  `PluginLibrary`, which, like the instance, leaks on a plain drop and unmaps only in its
  `unsafe fn unload`; so the value's own pins drop outside the registry's lock. The unmap
  itself runs under the lock, so a library destructor that made or dropped a pin would
  deadlock; library destructors make none, and `unmap_if_clear`'s docs say so. A library plugin
  keeps its span from load. `unload_plugin` and every swap refuse first, before the snapshot,
  naming the pins, with the plugin running and the world untouched ("cannot be unloaded or
  swapped out while `` `x` keyframe source `` is held outside the world; drop the replication
  server or client that holds it first"). `LoadedPlugin::unload`, which all five unmapping paths
  go through, checks again with `unmap_if_clear`; on a pin it leaks the library, returns a
  `ScriptError::Load` naming the hooks, and sets the host's `plugin_poisoned`, after which
  `add_plugin`, `load_plugin`, `swap_plugin` and `load_game` refuse until a restart
  (`ScriptHost::plugin_poisoned` says why; a refused load's error, which the engine MCP's
  `session_open` returns, carries the same text).
- *Contract (R6).* `GamePlugin`'s docs say code may be registered outside the World only
  through APIs that pin it. The other registries that keep code outside the world are
  SCRIPT-32a and SCRIPT-32b.

Tests: `code_pin`'s six (listing and dropping, unmap only when clear, an unknown range refused
while any pin lives, a linked host registry, a pin's drop removing it only from its own registry
when another has a pin with its id, `of_type`); `library_with_wrong_fingerprint_is_refused_and_nothing_changes`
gains a library with a good header and type name and no link, refused before its entry point; `image_range_holds_the_library_and_not_the_host`
(libm's span holds `cos` and `sin`, not the test binary's code or libc's `malloc`);
`each_keyframe_hook_pins_its_code_until_its_holder_drops` in replication's `keyframe_hooks.rs`;
and two fixture builds in `tests/plugin_reload.rs`: `pin` (pins a function as a held hook,
dropping it when one entity is left) gives
`a_plugin_whose_hook_is_pinned_is_refused_an_unload_and_a_swap_until_the_pin_drops` (the
library's span holds the pin and not the host's code; unload and a swap to `1` refused naming
the hook, the plugin still playing; unload accepted and the library unmapped once the pin
drops), and `pin-panic` (pins a hook it never lets go, then panics in `register`) gives
`a_register_that_pins_and_panics_leaks_its_library_and_stops_later_loads` (the refused first
load leaks the library, names the hook and poisons the host, and `1` is then refused unmapped),
and `pin-early` (pins a hook in its entry point, before `register`) gives
`a_pin_made_before_register_is_the_host_s_and_refuses_the_unload`.
The fixture pins through `euc_kernel` only, so `euc_script` gains no replication dependency.

Still open:
- Code that runs before the link, such as a library constructor (a `ctor` attribute), can still
  pin into the library's own registry, and the host never sees those pins. It is rare, and
  closing it needs unsafe code.
- Carried to VER-23 (batch55-ruling SCRIPT-31): `plugin_reload` on Windows, where `DynLib::image_range`'s span is untested.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 12: MARK WITH CARRY (VER-23: Windows) (retro read of #956 done here); record `reviews/done-sweep/SCRIPT-31.md`; built in #956 (994469a1); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`. Retro read in the ruling (no PR review named #956).

### SCRIPT-32a Every registry that keeps plugin code outside the world pins it: the mechanism, replication and the inventory

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | SCRIPT-31 | done |

**Scope.** Filed by SCRIPT-31's plan ruling (`reviews/p4m-script31-plan-ruling.md` R6).
SCRIPT-31 pins only the replay keyframe hooks, but plugin code reaches other holders outside the
`World` through trait objects and `fn`s: `ReplicationClient::add_sink(Box<dyn ReplicationSink>)`,
`ReplicationServer::add_policy(impl RelevancyPolicy)`, and any registry in transport, audio, ui
or elsewhere that keeps a trait object or `fn` the world does not own. Inventory every one, and
have each pin what it keeps (`CodePin::new` for a `fn`, `CodePin::of_type::<Self>` from a
provided trait method for a trait object, which is compiled into the implementing crate), so
the plugin host refuses to unmap a library whose code one of them holds. Test: per registry, a
pin while it holds plugin code and none after; the inventory is listed in the Built section.

Split by the plan ruling (`reviews/p4m-script32-plan-ruling.md` R7): this WP is the mechanism,
replication's sinks and policies, the end-to-end test, the lint and the full classified
inventory; SCRIPT-32b pins the rest.

**Built.** SCRIPT-31 and REPL-41 are done.
- `euc_kernel::code_pin`: `Pinned<T>` (a value and its pin; the value drops first; `new`, and
  `of` for a value pinned by its own type) and `code_pin_method!()`, the provided method
  `fn code_pin(&self, holder: &str) -> CodePin` a trait carries, with no `where Self: Sized`.
  The module docs state the R1 criterion and the R3 assumptions. `CrossCrateProbe`, hidden, is
  an engine trait carrying the macro, for the plugin tests.
- Replication: `ReplicationSink` carries the macro, and `Sinks::add` keeps each sink as
  `Pinned`, named `replication client sink N`. The crate-private `ErasedPolicy` carries it, and
  `Relevancy::add_policy` pins each policy, named `` `name` relevancy policy ``: the pin is on
  `Erased<P>`, whose vtable is compiled with `P` in the crate that boxed it, so a policy added
  directly and one queued through the world (`add_relevancy_policy`, a world resource until the
  server takes it at its next send) are both pinned in the plugin's image.
- `euc_script`: the refusal now says to drop what holds the code (a replication server or
  client, say). The fixture plugin's `pin` build also holds a value of its own type as a
  `dyn CrossCrateProbe`, pinned through the provided method, and one pinned by type. It links no
  replication: that links Tracy's C++ runtime, whose static TLS keeps a library mapped after
  `dlclose`.
- `xtask check-code-pins` (`code pin check` in the gate, after the det math check): every
  struct and enum field, every public function's parameters and generic bounds, and every
  `static` (function-local ones too) in each crate's `src` that can hold a `Box`/`Arc`/`Rc<dyn
  …>`, a `fn`, `impl Fn*`, an `F: Fn*` bound, a `&'static` other than `str` (in a static, any
  reference but `&str`), or a type alias of the crate whose type holds one of these (a first
  pass per crate finds them, through other aliases too). Type arguments of `PhantomData`,
  `QueryState` and `Query` are skipped: they hold no value. Each needs a row in
  `engine/ci/code-pins/allow.ron` with a class and a reason; a row whose item is gone fails, a
  `provided-method` row's trait must carry the macro, and more `pending` rows than the file's
  `pending_max` fail. `--list` prints the unclassified items as rows.
- The inventory, `engine/ci/code-pins/allow.ron`: 703 rows in 106 crates, and 4 crates linked
  only by processes that load no plugin (`euc_build`, `euc_engine_mcp_client`,
  `euc_online_svc`, `euc_verify_bots`). Classes: 11 pinned (5 this WP's, 6 SCRIPT-31's keyframe
  hooks) and 3 provided-method, 62 world-owned, 3 per-library, 170 host-only, 210 call-only, 59
  static-descriptor and 185 pending SCRIPT-32b, with `pending_max: 185`. The classes beyond
  the ruling's list, as the review accepted them (`reviews/p4m-pr968-review.md` (a)):
  `host-only`, set only by host code from values that never come from a world, which rests on
  the plugin ABI passing a plugin nothing but the World: if that ABI ever passes anything
  beyond the World, every host-only row is judged again; `call-only`, a function that uses the
  value during the call and keeps nothing past it; and `static-descriptor`, a `&'static` table
  or descriptor whose holder has a row of its own, where it is judged.
- **A `pending` row is not pinned.** Until SCRIPT-32b, a hot reload while one of those holders
  keeps a plugin's code is as unsound as it was before this WP; the cap only stops the number
  rising.

**Tests.**
- `euc_kernel` `code_pin`: `a_pinned_value_drops_before_its_pin` (a held value's `Drop` sees its
  own pin live) and `a_provided_method_and_pinned_of_pin_the_implementing_type`.
- `euc_replication` `keyframe_hooks`: `sinks_and_relevancy_policies_pin_their_code_until_their_holder_drops`:
  two sinks pinned at their type's address and gone with the client; a policy added directly
  and one queued through the world, pinned once the server takes it, gone with the server.
- `euc_script` `plugin_reload`: on Linux, the `pin` build's pins on its own type, through the
  provided method of an engine trait and by type, lie inside the plugin's image
  (`reviews/p4m-script32-plan-ruling.md` R3), and the refusal names every holder.
- `xtask` `code_pins`: every shape of held code is found and markers and queries are not; a
  field, parameter or alias typed by an alias that holds code is found, and one that holds none
  is not; a static that holds code is found at file level and in a function or method body,
  and a `&str` or atomic static is not; a trait carrying the macro is seen; an unclassified
  item, a stale row, a trait without the macro, a doubled row and pending rows above
  `pending_max` fail; classes read by their text; the allow file parses and is under its cap.
- Under Miri, which gives every `fn` pointer an address of its own, the provided-method test
  checks each path pins a live address; the equal-address check runs on native builds.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (native plugins).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 13: MARK, in the same PR after SCRIPT-31; record `reviews/done-sweep/SCRIPT-32a.md`; built in #968 (619e370d); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

### SCRIPT-32b Pin the remaining holders outside the world

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | SCRIPT-32a | todo |

**Scope.** Filed by SCRIPT-32a under the plan ruling (`reviews/p4m-script32-plan-ruling.md`
R7). Every `pending: SCRIPT-32b` row in `engine/ci/code-pins/allow.ron` becomes `pinned` (the
holder takes its pin through the trait's `code_pin_method!()`, `Pinned::of` or `CodePin::new`),
or is shown to be another class with its reason: for queued work (the job system's detached
jobs, a frame's render graph passes), `drained-at-sync` with a test that the swap's sync point
drains it. The rows cover the anticheat integrity provider, asset database rules, cook
generators and mesh processors, audio acoustics, aim assist sources, IO mounts, the kernel's
detached jobs, shadow casters, netcode input sources, prediction and hit registration, post
upscalers, procedural nodes, render features and slots, the replication registry's
descriptors, script host bindings and compiled graphs, UI widgets and reactive values, VFX
collision and graph modules, world activation's payload kinds and placers, animation graph
bindings, narrative saves and save migrations. The rhi rows are host-only; any change in
`euc_rhi` or `euc_memory` is a protected change a person signs off in the PR body.

Also from the review of SCRIPT-32a (`reviews/p4m-pr968-review.md`, F1 and F2): a comment on
`RelevancyRequests` that it must never be carried across a plugin swap, and one fixture test
that a world resource's `Drop` runs while the library is still mapped, through an unload and a
swap, covering the `world-owned` rows; and the scanner sees `thread_local!` bodies and `dyn`
under any wrapper (`Weak`, `NonNull`, …), fails a `call-only` row whose parameter is a boxed
`dyn` or bound `'static` unless its reason says why, and records each row's found kinds and
fails when they change. `pending_max` comes down with each row and the field goes at 0.

**Tests.** Per pinned holder, a pin while it holds a value and none after it drops; per
`drained-at-sync` row, a test that the sync point drains it. `xtask check-code-pins` reports 0
pending.

**Done when.** No `pending` row remains; `cargo run -p xtask -- ci`.

**Spec.** [scripting.md](../../modules/gameplay/scripting.md) (native plugins).

### SCRIPT-33 Guest SDK and Rust guests

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | SCRIPT-07 | todo |

**Scope.** Filed by SCRIPT-07's ruling. `euc_mod_sdk` over `wit-bindgen` (allowed licences; exact
version decided there), a template mod, a guide page, and a Rust guest fixture built offline from the
workspace lock. Gate: that guest runs in the host, in debug and release.

**Spec.** Ruling `reviews/script07-ruling.md`, "Follow-ups".

### SCRIPT-34 WASM events, log, random numbers and a client time limit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | SCRIPT-07 | todo |

**Scope.** Filed by SCRIPT-07's ruling. An `on-event` export, event emission, a `log` function with a
rate limit, a host-seeded random stream per module, text and list parameters with size caps, and
`deterministic: false` modules under `script.wasm.epoch_ms`, by running fuel in slices and checking an
injected clock between them. A fuel cost per bound function, before any mod from a stranger runs.
Gate: the security suite extended to each.

**Spec.** Ruling `reviews/script07-ruling.md`, "Follow-ups" and point 9.

### SCRIPT-35 Wasmtime back end

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | SCRIPT-07 | blocked: decision (Ollie: the Apache-2.0 WITH LLVM-exception licence) |

**Scope.** Filed by SCRIPT-07's ruling. An optional desktop and server back end on the current LTS line
(48 at the ruling) with async, Winch, GC, WASI and the pooling allocator off, NaN canonicalisation on,
and the same security suite. `wasmi` stays the reference. Fuel totals may differ between runtimes, so a
session's peers must use one runtime for any deterministic module. Gate: the compute and host-call
budgets.

**Spec.** Ruling `reviews/script07-ruling.md`, "Follow-ups" and "For Ollie".

### SCRIPT-36 WASM in the browser and on ARM64, benches and soak

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | SCRIPT-07 | todo |

**Scope.** Filed by SCRIPT-07's ruling. `euc_script` does not compile for wasm32 today, because
`plugin.rs` needs `DynLib`: gate the plugin loader out there. Then run the determinism golden in
`xtask wasm-test` and on ARM64; add `bench_host_call` (timing each bound function), `bench_instantiate` and `bench_wasm_vs_native`;
run the 50-module soak; run the security suite in release in the gate, then decide `auto-dispatch`.
Person check: an ARM64 run, if no ARM64 runner exists.

**Spec.** Ruling `reviews/script07-ruling.md`, "Follow-ups".

### SCRIPT-37 WASM guest state in saves and rollback

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | SCRIPT-07 | todo |

**Scope.** Filed by SCRIPT-07's ruling. Guest memory lives outside the ECS, so saves and rollback miss
it. Snapshot and restore it, or define a stateless mode. Gate: a rollback and replay of 1,000 ticks
gives the same hash.

**Spec.** Ruling `reviews/script07-ruling.md`, "Follow-ups".

### SCRIPT-38 The code pin check reads `thread_local!`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | SCRIPT-32a | todo |

**Scope.** Filed by `reviews/pr1181-1182-merge-ruling.md`. `xtask check-code-pins` does not look inside `thread_local!`, so
a thread's store that can hold a plugin's code or data passes unseen. Read its items as statics are read, and give each
that can hold one a row in `ci/code-pins/allow.ron`. `SEAM` in `euc_physics` was read by hand and holds no shape between
moves. Gate: a fixture whose thread-local keeps a closure fails the check, and one that keeps numbers passes.

**Spec.** SCRIPT-32; `reviews/pr1181-1182-merge-ruling.md`, 1.

## Module rules for implementers

1. A failed reload or compile keeps the last good program running.
2. Scripts reach the engine only through declared bindings.
3. Deterministic mode uses fuel, never time.
4. RustSec does not carry `wasmi`'s fixes, so cargo-deny will not warn. Read its changelog at each
   release. A release that fixes memory safety, validation or translation gets its own bump PR, with
   the security and determinism suites rerun. A changed golden is a reviewed change.
5. A function bound for guests does small, bounded work, never work that grows with the world or with
   an argument: every host call costs the same fuel, so a costly one would escape the limit.
