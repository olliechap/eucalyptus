# Scripting (`euc_script`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | gameplay |
| Layer | L4 Gameplay |
| Crate(s) | `euc_script` (host, `ScriptHost`), `euc_script_hot` (Rust dylib hot reload), `euc_script_wasm` (WASM sandbox), `euc_script_graph` (visual-script compiler and runtime), `euc_script_bindgen` (build-time binding generator) |
| Depends on | core/* ([ecs](../core/ecs.md), [reflection](../core/reflection.md), [platform](../core/platform.md) `DynLib`, [runtime-kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [diagnostics](../core/diagnostics.md)), [asset-database](../assets/asset-database.md), [asset-pipeline](../assets/asset-pipeline.md) (graph and WASM cook processors), [io-streaming](../assets/io-streaming.md) (read-only mod mount), [gameplay-framework](gameplay-framework.md) (host API) |
| Used by | Game crates under `games/*`, mods, graph-tools (studio), editor-shell (studio), [packaging-deployment](../build-ops/packaging-deployment.md) (mod packages), [agent-orchestration](../ai-tooling/agent-orchestration.md) (trial code), [verification](../ai-tooling/verification.md) |
| Phase first needed | P1 (stub hot reload), v1 visual scripting by P2, v2 by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** Visual-script graphs are versioned RON assets (`ScriptGraph`, `.mgraph`) with typed pins. `GraphCompiler` type-checks a graph, reports errors by node and pin, and lowers it to the `GraphProgram` IR. `ScriptHost` runs programs on the fixed tick with an op budget per tick. Nodes cover begin play, tick, trigger enter and exit, custom events, branch, sequence, gate, do-once, delay in ticks, variables, float, int, vector, compare and bool math, and host get, set and call through `HostBindings`. `world.wind` reads `euc_weather::WindField`. Reloading a graph keeps variables whose types match and follows `script.migration_policy`. Fault policies disable the module, skip the tick or roll back to the last good program. The cdylib `ScriptHost` reload with an ECS RON snapshot still works.

**Done (diagnostics, settings and agent surface, SCRIPT-03).** Each `GraphDiagnostic` says what it is about through `site()`: the whole graph (`DiagnosticSite::Graph`, which names no node), a variable by name, a node, or a node's pin, and prints as `graph:`, `variable <name>:`, `node <id>:` or `node <id> pin <pin>:`. `script.graph.interpret_in_pie` is read into `ScriptSettings`: `graph_backend(in_play)` asks for the interpreter in Play while it is on and the compiled back end otherwise, and `ScriptHost::graph_backend` reports what was asked and what runs (compiled code where the game provides it, since SCRIPT-06). Engine-mcp's `script` namespace serves `script_compile` and `script_errors` (`asset.read`), which list diagnostics by site against the engine's nodes (a game's host items are not known there), and `script_reload` (`world.write`), which loads a graph into the server's own script host or swaps the running copy and reports which variables carried over.

**Done (plugin ABI and full-swap reload, SCRIPT-01, done).** A game crate implements `GamePlugin` (`name`, `version`, `register` and `unregister` on an `euc_ecs::World`; the spec's `App` is not what game systems live in yet). Shipping links it and calls `ScriptHost::add_plugin`. Development builds it as a `cdylib` with `export_plugin!`, which exports a C-layout `PluginHeader` static (magic, `PLUGIN_ABI` 1 and the `BUILD_FINGERPRINT`) and a Rust-ABI `fn() -> Box<dyn GamePlugin>`. `euc_script`'s build script hashes the compiler (`rustc -vV`), target, profile, flags, features and the workspace's `Cargo.lock` into the fingerprint, and `euc_platform::DynLib::create_plugin` calls the entry point only when the header matches the host's. `ScriptHost::load_plugin` and `swap_plugin` load and check the new library first, so a library that fails leaves the old plugin running. The swap snapshots every reflected component by its registered name, lets the old plugin unregister, and replaces the world with a fresh one from `set_world_setup`, which drops every system, column and closure the old library made while it is still loaded; then the new plugin registers and the snapshot is restored by name (`World::restore_ron_known` drops columns the new code no longer registers and names them in the `PluginReport`). A panicking `register` is caught in the plugin's own code (`GamePlugin::try_register`, since a library carries its own `std`) and the old plugin registers again with the snapshot restored. A `register` that panics may already have added components and systems whose code lives in the library, so no refusal, rollback or unload drops a library before the world that holds its code is replaced (and since SCRIPT-14 any other drop leaks the library): a refused first load replaces the world with a fresh one from `set_world_setup` and restores the snapshot taken before `register`, and if the old plugin's `register` panics during a rollback the world is replaced the same way and no plugin runs afterwards. Tests: `a_first_load_that_registers_then_panics_leaves_no_code_behind` loads a fourth fixture build (`late-panic`) first, then runs, snapshots and drops the world after the library has unloaded; `a_first_register_that_panics_late_leaves_none_of_its_code_in_the_world` and `a_rollback_whose_register_panics_leaves_no_plugin_and_none_of_its_code` cover both paths with static plugins; `full_swap_keeps_state_and_refuses_a_bad_library` builds a fixture game crate three times beside an example host and swaps v1 to v2 (about 0.4 ms for the swap itself here; recorded, not a gate), static swap and rollback tests, and refusal of a wrong fingerprint, a wrong ABI and a library without a header. Resources a plugin inserts are not carried across a swap; schema-hash migrations are SCRIPT-02.

**Done (plugin loading soundness, SCRIPT-13, done).** Plugin ABI 2: a library also exports `euc_plugin_type_name`, and `euc_platform::DynLib::create_plugin` refuses one whose entry point names another type. The plugin it makes comes back as a `PluginInstance`, which owns the library and drops the plugin first. Plugin names are borrowed from the host and the world, not `'static`. The build fingerprint hashes the building workspace's `Cargo.lock`.

**Built (plugin library lifetime guards, SCRIPT-14, done).** A plugin library unloads only explicitly: `PluginInstance::unload`, an `unsafe fn`, drops the plugin and then unmaps the library, and the host calls it only on the paths that have just replaced the world that held the library's code (a refused first load, a swap, a refused swap, a failed rollback and `unload_plugin`). Any other drop, such as a panic unwinding out of a load, swap or unload, or a host dropped before its world, leaks the library, so a world that still holds its code keeps running it. `unload_plugin` takes its snapshot before it takes the plugin. `ScriptHost::unload(id)` refuses the running plugin's module with `ScriptError::PluginNeedsWorld`. A host whose global allocator is `euc_memory::EucAllocator` refuses every plugin library, since the plugin allocates with the system allocator and the host frees what it makes; another non-system global allocator is not detected and must not load libraries. A `GamePlugin` starts no thread that outlives `unregister`. `DynLib::is_loaded` (`RTLD_NOLOAD`) lets the library test check that a refused library really unmapped, on Linux.

**Built (names that outlive a plugin library, SCRIPT-15, done).** The world copies every component, reflected type, reflected resource and system name into the heap when it is registered (one copy per distinct text), so `component_name`, `reflected_names`, `system_names`, `system_timings` and `conflicts` hand out `&'static str` that stay readable after the library that registered them is unloaded. `GamePlugin::name` returns `&str`. `reflected_info` still returns the library's `TypeInfo`, which must not be kept past a swap.

**Built (type info and access that outlive a plugin library, SCRIPT-17, done).** A world keeps its own copy of the type info of every reflected component and resource it registers (`euc_reflect::detached`: the description, every type it reaches through fields, variants and elements, and their names, attributes, hints and docs, on the heap), so `World::reflected_info` and `reflected_resource_info` return a `TypeInfo` that no longer points into the library that registered it. A system's access names (`SystemDesc::reads` and `writes`, read with `World::system_desc`), its anchors and its query access's type names are interned on registration as names are (SCRIPT-15). The copies live until the process exits, one per distinct description. The copies come from the library's system allocator, so a plugin library must not install its own global allocator, and the host reads the library's layouts, the same-compiler assumption SCRIPT-14 makes for `World`. `plugin_reload`'s `type_info_and_access_taken_from_a_library_plugins_world_outlive_the_library` reads them after the library is unmapped, again after it is loaded and unloaded once more (without the copies the host dies on a segmentation fault). Miri cannot run that test: it spawns the host process and the host loads a library with `dlopen`, and Miri models neither; `euc_reflect`'s `tests/detached.rs`, which checks that no name, slice or nested type of a copy is the original's memory, passes under Miri.

**Built (copies shared across library loads, SCRIPT-23, done).** A world holds function pointers to the interners its `World::new` was compiled with (`intern`, `intern_list`, `euc_reflect::detached`), and registration calls through them, so a plugin library registering into the host's world makes its copies in the host's sets: a reload is handed the first load's copies (`plugin_host --leak`: 0 new bytes over 2,010 reloads, 774 a reload before). `euc_memory`'s budget state is a static rather than a heap block, so a library's copy no longer leaks 10.5 KB a reload. Resident growth per reload of the fixture fell from 17.8 KB to 4.1 KB; the remaining page is mimalloc's page map, which its constructor maps at each `dlopen` of a library that links `euc_memory` and never unmaps (2.25 MB of address space a reload), recorded in SCRIPT-23 and not fixed.

**Done (migrations on reload, SCRIPT-02, done).** A plugin swap migrates reflected struct components whose fields changed before it restores them (`euc_script::migrate`). It reads the old values' field names from the snapshot and the new type's `TypeInfo` from the world the new plugin registered into: a field marked `#[reflect(attr(renamed_from = "old"))]` takes the old field's value, a new field marked `#[reflect(default)]` loads with its `Default`, and a field the type drops on purpose is declared with a type-level `#[reflect(attr(removed = "field"))]`. A new field without a default, or an undeclared drop, is a missing migration: with `script.migration_policy` at `reject` the swap is refused with `ScriptError::MigrationMissing` naming `Type.field` and the old plugin keeps running with its state, and at `default_init` the field starts at its type's zero (0, false, empty, `None`) or the old field is dropped. `PluginReport::migrations` lists every changed type with its renamed, added, reset and removed fields, and `TypeMigration::lossy` marks those that lost data, so a lossy migration is never silent. Components registered with `register_reflected` (serde RON rows) are not migrated, and enums pass through unchanged. Tested with in-process fixture plugins whose `Score` is renamed, extended and trimmed between versions, and (SCRIPT-16, done) across two library builds of the fixture game crate, whose reflected `Lap` renames `count` to `laps`, adds `best` with a default and removes `label`: the full-swap test checks the `PluginReport::migrations` entry and the migrated values. Under `default_init`, a new field whose type has no zero refuses the swap too: any type other than `f32`, `f64`, `i32`, `i64`, `u8` to `u32`, `bool`, `String`, `Vec<…>` and `Option<…>`. Only a component's own fields migrate: a change inside a nested struct refuses the swap.

**Done (agent surface in this crate, SCRIPT-12).** The `script_*` tools (`script_compile`, `script_errors`, `script_reload`) live in `ScriptSurface` behind the `tools` feature, over `euc_agent_surface` without `host`, and `euc_engine_mcp` only registers it. Names, schemas and versions are unchanged, and a build without `tools` links none of it.

**Done (graph debugger, SCRIPT-04, done).** `ScriptHost::set_breakpoint` puts a breakpoint on a node with an exec input (a node without one is `ScriptError::NoBreakTarget`). When one of that node's blocks finishes its ops, the module records a `BreakpointHit`: the node, the tick, its pin values and the graph's variables. Pin values come from `GraphProgram::pin_registers`, which the compiler fills with the register behind every data output and every input it read (a link or a constant). The tick still runs to its end, every module included, so a debugged graph computes what an undebugged one does; the host then pauses at the tick boundary, `ScriptHost::tick` runs nothing and returns `TickReport::paused`, and the caller holds its tick number. Queued events wait. `debug_step` runs one tick and pauses again, `debug_continue` runs until the next hit, `debug_pause` stops before the next tick, and `pin_values` reads a node's pins between ticks. `DebugRequest` and `DebugResponse` are the serde protocol over all of it (`ScriptHost::debug`), with values as `DebugValue` and entities as their bits. Pausing is per host, at tick granularity: it does not stop inside a tick, and only the first hit of a tick is reported. Tests: `breakpoint_pauses_at_node`, `debugging_never_changes_results` (the same log and `GraphState` with and without breakpoints, stepping and continuing) and `debug_protocol_round_trips`. No agent tool or studio view serves the protocol yet, and WASM debugging waits for WASM modules.

**Built (graph calls through reflected functions, SCRIPT-18, done).** `HostBindings::add_reflected` adds a `#[script_api(call)]` function as a `host.call` item named by its path: its pins come from its `FnInfo` parameters and return through one map (`reflected_pin_type`: `bool`; `i32`, `i64`, `u8`, `u16`, `u32` as `Int`; `f32`, `f64` as `Float`; `Entity` and `Option<Entity>` as `Entity`), the compiler type-checks them like any host function, and the interpreter runs `FnInfo::call` with the host's values lent as `ContextSlot`s (`C` itself, or what an `add_reflected_with` lender lends). A function a graph cannot call (not `call`, a method, a `&mut` parameter, an unmapped type) is refused when added. `add_registry` adds a registry's callable functions in path order. A failed call (a `CallError`, an `Int` that does not fit) faults the module through the fault policy, and every op error now names its node. Numbers cross without allocating. Since REFL-19 (done) `euc_math::Vec3` maps to the `Vec3` pin; arguments are written over values the interpreter keeps and the result into a kept result slot, so a `Vec3` call allocates nothing once warm either. `Vec2`, `Vec4`, `Quat` and `Transform` have pins since SCRIPT-20.

**Built (rotation and transform pins, SCRIPT-20, done).** Graphs gain `Vec2`, `Vec4`, `Quat` and `Transform` pins (`PinType`, `Value`, `Literal`, `DebugValue`), all `f32` in a local frame. Literals are RON tuples: `(x, y)`, `(x, y, z, w)` for a `Vec4` or, on a `Quat` pin, a quaternion (only a unit one fits, so a bad rotation is a type error), and `((tx, ty, tz), (x, y, z, w), (sx, sy, sz))` for a transform; graph files written before load unchanged, and saved graphs round-trip bit for bit. There are no new implicit conversions. `reflected_pin_type` maps `euc_math`'s `Vec2`, `Vec4`, `Quat` and `Transform` to those pins; a `WorldPos` has no pin and a function taking or returning one is refused as host-side. Reflected calls keep their argument and result values per call site, so calls with differently shaped math values in one tick allocate nothing once warm. Core nodes: `vec2.*` and `vec4.*` (make, break, add, sub, scale, length, dot), `quat.make` (normalised), `quat.break`, `quat.from_axis_angle` and `quat.from_euler` (degrees; Euler `yaw * pitch * roll`, Y up), `quat.mul`, `quat.rotate`, `quat.inverse`, `quat.slerp` (`Quat::slerp`), `transform.make`, `transform.break`, `transform.mul`, `transform.inverse` and `transform.point`. Angles go through `Quat::from_axis_angle`, so `euc_math::det`; a strict-mode hash pins the results. `euc_script_bindgen`'s goldens are unchanged (its fixtures take no math types). Since MATH-15 (done) the quaternion product, normalising, Euler angles and transform composition are `euc_math`'s (`Quat * Quat`, `normalize_or_identity`, `Quat::from_euler`, `Transform::mul_transform`), with the same bits and the same strict-mode hash, and `quat.to_euler` (rotation to Euler degrees, as `quat.from_euler` reads them) is `Quat::to_euler`.

**Built (bindgen, SCRIPT-05, done).** `euc_script_bindgen` turns what a `TypeRegistry` marked `#[script_api]` into three checked-in files: `script_api.schema.json` (reflection's schema export, unchanged), `script_api.md` (a Markdown reference: script types with their fields or variants, functions with signature, stability, deprecation, parameters, host context, and either the graph node's pins or why no graph can call them) and `script_api.nodes.json` (`euc.script.node_descriptors` v1: one `host.call` node per callable function, pins from `node_signature` against the catalogue `add_registry` would build, and the refused functions with reasons). Output is canonical and the same for any registration order. A game runs it from its own workspace in a test that calls `Generated::sync` on a directory it checks in (`EUC_BLESS=1` rewrites), which is also the freshness check; there is no xtask command, since the registry is filled by running the game's code. Rust host shims are REFL-17's `call` thunks. WIT is SCRIPT-21; the engine's own marked items are SCRIPT-22.

**Built (the engine's own script API, SCRIPT-22, done).** The first engine adopters of `#[script_api]`, each registering its items with one `register_script_api(&mut TypeRegistry) -> Result<(), ScriptApiError>`: `euc_weather` marks `euc_weather::wind::velocity`, `speed` and `gust` (what the `world.wind` node outputs, read from the world's `WindField` at its `WorldClock` time; no field is calm air) and `euc_weather::time::seconds`, `hour`, `day_of_year` and `year`, with the script types `WorldClock` (resource) and `Season`; `euc_gameplay` marks `euc_gameplay::damage::health`, `is_alive` and `revive` (the existing function, marked in place) and `euc_gameplay::attributes::current` and `base` (by attribute index), with `Attribute`, `AttributeId`, `AttributeModifier` and `ModOp`. Every function takes the ECS `World` as its one context parameter, so a host whose context is the world adds the whole API with `add_registry(&engine_registry(), lend_self::<World>)`; paths are pinned, every reader is a pure node, and only `euc_weather::time::seconds` is `Stable` (since 0.1). `euc_script_engine_api` (layer 5, side `tool`, not shipped) assembles the engine registry in one place and keeps bindgen's three files for it checked in under its `api/` directory: `tests/api.rs` fails when they are stale and `EUC_BLESS=1` rewrites them, and its `euc-script-bindgen --out <dir>` tool is the `script-bindgen` step of `xtask codegen`, which writes the same bytes. The hand-written `world.wind` and `world.time` nodes stay; a test runs a graph through `world.wind` and one through the reflected functions over a sweep of positions, altitudes and times and gets the same bits. `#[script_api(call)]` on a `#[deprecated]` function no longer warns.

**Built (WIT package, SCRIPT-21, done).** Bindgen writes a fourth file, `script_api.wit`: the WIT package `euc:game@MAJOR.MINOR.0` (MAJOR.MINOR is the `ApiVersion` bindgen is given, the patch always 0, since WIT versions are full semver; provisional). Script types, and every struct or enum a written item reaches, are definitions in a `types` interface: a struct is a `record`, a one-field tuple struct an alias and a longer one a `tuple` alias, an enum of unit variants an `enum` and any other a `variant` (named-field cases get a record `<enum>-<case>`); primitives map to WIT's, `Option` to `option`, `Vec` and arrays to `list`, and the ECS `Entity` to `entity`, a `u64` alias of its bits. Functions go to one interface per capability group (`ecs-read`, `ecs-write`, `spawn`, `events`, `ui`, `audio`, `net`, `storage`, `log`), named in the source with `#[script_api(attr(capability = "..."))]`; a fallible function returns `result<T, string>`, and host context parameters are not in the signature. A `mod` world imports all nine interfaces, so a host links only the granted ones. An item's WIT name is its whole path in kebab case (`euc_weather::wind::velocity` is `euc-weather-wind-velocity`), keywords written with `%`; two items with one name are both refused. A function without `call`, with a receiver or a `&mut` parameter, without a known group, in `ecs-read` with a `&mut` host context, or reaching a type with no WIT form (maps, opaque and empty types, recursive types) is left out and listed with the reason, in `Bindgen::wit_refused`, at the end of the package and in the Markdown reference's new "WIT" line. `check_wit` checks WIT text in-repo (syntax of the package subset, identifiers, scopes, `use`, world imports, empty and recursive types) with no WASM tooling. The engine's functions record their groups (weather's and gameplay's readers `ecs-read`, `revive` `ecs-write`), and `euc_script_engine_api/api/` holds the engine's package, kept fresh by its `sync` test and passed through the checker.

**Built (Rust back end for graphs, SCRIPT-06, done).** `GraphCompiler::emit_rust` writes a `GraphProgram` as a Rust module: a function per block, each op typed Rust preceded by its budget charge and a `// node <id>` comment, constants as literals with the same bits, `#![forbid(unsafe_code)]`, and the same text for the same program. It runs on the runtime the interpreter now shares: `compiled::Frame` (the run state, register reads and writes, host get, set and call, budget, wind and time, events, the gate, do-once and delay terminators, the breakpoint check) and `compiled::rt` (the core nodes' arithmetic rules and a direct call's conversions and messages). Results are written back to the registers, so a module's `GraphState` is the same under both back ends after every tick, back ends switch between ticks, and breakpoints and pin values work on compiled code. A host call whose item the emitter has a `FnInfo` for is a call of the function's Rust path (`module_path!()` and name, or a path the game gives), with `ReflectedFn::call`'s argument checks and fault messages and context parameters lent through `Lend<T>` (every type lends itself, as `lend_self` does; `ContextInfo::position` now records each context parameter's place); closures, associated functions and overlapping contexts go through the bindings. The module's `GRAPH` goes to `HostBindings::add_compiled`; the host runs it when `ScriptSettings::graph_backend` asks for compiled graphs and the code's fingerprint (`GraphProgram::fingerprint`) and `EMIT_VERSION` match the running program, and interprets otherwise, reporting which through `graph_backend` and `module_backend`. `euc_script_bindgen`'s `RustGraphs` writes a game's graphs as `<name>.rs` files and a `mod.rs` with `add_all`, each module `#[rustfmt::skip]`, kept fresh by `GeneratedGraphs::sync` in the game's own test (`EUC_BLESS=1`). The graph equivalence corpus (200 graphs: eleven fixtures for every fault path and control-flow shape, 189 seeded random well-typed graphs over every node kind, host item and pin type) gives the same state, host call log, events, faults, module status and op counts on both back ends after every tick, under every fault policy, with a normal and a tight budget, with wind, across a hot reload, and in strict math with a pinned hash per graph; the engine's wind, clock, damage and attribute functions, called directly with the `World` lent as itself, agree too. `float.clamp` with a bound that is not a number now leaves the value unclamped instead of panicking. Cook-time emission and the `script.emit_rust` tool are SCRIPT-24; a shipping build with no interpreter path, and registers kept only in locals where no other block reads them, are SCRIPT-25.

**Done (graph Rust at cook time, SCRIPT-24).** A game declares the graphs it ships in a manifest beside them (`graphs.ron`: the context type, the module directory, optional local crate, Rust paths and content root, and each graph's module name and `.mgraph` file) and points its crate at it (`[package.metadata.euc] script_graphs`); its code supplies only its bindings and reflected functions. `euc_script_bindgen`'s `GraphSet::build` loads each source under its asset path, compiles it against the game's API and emits it through the cook step `euc.script.emit_rust` (version 1) on `euc_ddc`'s step runner, the one the asset pipeline cooks with: keyed by the program's fingerprint, its source asset id, `EMIT_VERSION` and `RustEmit::binding_key` (how each host item the program uses is called), so an unchanged graph is a cache hit, an edited graph is the only one emitted again, and a binding change emits only the graphs that use it. The module directory gets `graphs.lock` (each graph's source hash, fingerprint and module hash, `mod.rs`'s hash, the back end version and context). `GraphSet::check_shipping`, the `euc-script-graphs check` tool and `xtask check-graphs` read only the manifest, sources, lock and files, so a shipping build (`xtask build --profile`, `xtask package --game`) refuses missing or stale code without the game's code, naming the graph and the fingerprint its module came from. The engine's own clock, damage and wind graphs are such a set (`euc_script_engine_api/graphs/`), written again by `xtask codegen` through a cache. `script_emit_rust` (`{program_id}` from `script_compile`, or `{graph}`) is built behind `ScriptSurface::with_emit_tool`; the engine server serves it (SCRIPT-26, done). Cooking `.mgraph` to a `GraphProgram` package entry is not built; a host that refuses to interpret stale code at run time is SCRIPT-25 (below).

**Built (compiled-only graphs in shipping, SCRIPT-25, done).** The interpreter is `euc_script`'s `interpreter` cargo feature: on by default for development (`tools` turns it on too), and a dev-only feature (`euc_build::DEV_ONLY_FEATURES`), so the shipping feature check (`check-ship-features`, `xtask build --profile` for a shipping profile, `xtask package --game`) refuses a shipped build that keeps it and names what turned it on; a shipped game takes `euc_script` without default features. Without the feature the interpreter's dispatch is not compiled, and a graph module whose program has no matching compiled code faults with a message naming the graph, its fingerprint and the missing feature, through the fault policy, instead of being interpreted. Generated code (back end version 2) carries its layout (`compiled::GraphLayout`: asset id, API version, start registers, variables, node slots, host item and event names, entries, each block's node, where each delay continues, capabilities), so `ScriptHost::load_compiled` loads a graph from its code alone and keeps no ops, source map or pin table (`GraphProgram::layout_only` is the same layout from a program); such a module runs its code whatever the back end setting asks. A result is written back to its register only when some block reads that register through the frame (another block computed it, an entry's event fills it, or a block reads it before computing it); every other result stays a Rust local. The emitter finds those reads with a first pass that walks the program exactly as emission does, so the decision is deterministic and the code's own (`RustEmit::local_registers` lists the rest). Block functions take `const ALL: bool`: `run::<false>` is what ships, and `run::<true>` writes every register back, as the interpreter does; development builds keep it as the debug switch (`ScriptHost::set_write_back(WriteBack::All)`), and a module with a breakpoint uses it, so pin values are whole. Back ends still switch between ticks, since every value a block or a later tick reads is in the state; hot reload never carried registers. "Observable" is defined and tested: every host call with its arguments, event, fault and message, module status and op count, every variable and node slot, and every register except the code's locals. The 200-graph corpus agrees on the whole state with every register written back and on everything observable with live ones only, loading the compiled side from its program or from its code alone; over the corpus 2,949 of its 5,423 registers (constants included) stay in locals, in 195 of 200 graphs. `bench_graph_compiled_vs_interpreted` records interpreted against compiled cost per tick over the corpus's fault-free graphs: 1.15× in release on the reference container (60.9 µs against 53.1 µs for 84 graphs; full write-back costs about 2% more), because compiled code still charges the budget and goes through the frame's `Value`s per op; making it faster is SCRIPT-27. In a shipped build there is no debugger client, no hot reload (`script.hot_reload` is a development setting) and no interpreter: the state of a graph's locals is not in its `GraphState`, and a module loaded from code has no pin table, so pin values there would be empty.

**Done (fast compiled graphs, SCRIPT-27).** Generated code is back end version 3. In the shipped variant (`run::<false>`) a block charges the op budget once per group: a run of quiet ops (ops that cannot fault and bind only locals no block reads through the frame) and the op or terminator after them; when the budget is short, `Frame::charge_n` takes what is left and gives the same fault, so op counts and the op a budget runs out on are the interpreter's, and `charge_end` checks a breakpoint first when only the terminator's charge is short, as the interpreter does. `run::<true>` charges per op. Variable reads, host reads and calls through the bindings bind typed locals (`Frame::var`, `host_value`, `host_call_value`) for registers that always hold their own type (a pass over copies, variable loads and entry outputs); each register read through the frame is read once per block and accessor; a path's blocks run in one call to the generated `run`. The frame's typed reads are `compiled::rt`'s value readers on a borrowed value, and the interpreter's `host_get` and `host_call` are the new value methods plus a write, so the back ends share every rule. The host starts no stopwatch and clones no program for a module with nothing to run, a store of the variable's own type skips the conversion, and the ops a module ran in a tick are the budget it used. The corpus passes on both back ends whole-state under `WriteBack::All` and observable under `Live`, op-bound logic graphs pass at every budget from 1 to 40, and the strict golden is unchanged. `bench_graph_compiled_vs_interpreted` (release, reference container): the corpus's 84 fault-free graphs 1.31–1.32× (about 35 µs interpreted against 27 µs compiled per tick; SCRIPT-25's code measured 1.13× on the same container), four op-bound logic graphs 5.3–5.5× (about 18 µs against 3.3 µs). The "≈ 10–30×" above is not met: on the corpus, generated code is 7% of a compiled tick and the host's event dispatch, allocation and bookkeeping, the same on both back ends, are the rest; on op-bound graphs each block's fixed cost dominates. SCRIPT-28 took the next steps (below).

**Done (compiled graphs across blocks and a lighter host tick, SCRIPT-28, done).** Generated code is back end version 4: one `run` function per graph, a loop over a match with an arm per block a run can start at (an entry's block, a sequence's later targets, a delay's continuation) or that more than one way leads into; a block only a goto from one other block leads into is written inline after it. A forward must-be-local pass over the ways one block leads into another within a run gives each block the registers every way into it holds in a Rust local; those reads use the local, a register no block reads through the frame any more is not written back under `Live` (over the corpus 4,201 of 5,423 registers now stay in locals, from 2,949), and a register an arm reads from a local it did not bind is declared once at the top of `run`. A charge group runs on over an inlined goto into the next block, and when the budget is short `Frame::charge_over` checks the breakpoint of each block whose ops the interpreter would have finished; a sequence runs on at its first target (`Frame::sequence_first`, the same order as the interpreter's); a typed variable read borrows the value (`Frame::var_as`). The host keeps a table of event names with dense ids and each graph module an entry index (begin-play, tick, each custom and trigger name, any trigger), so an event is a lookup instead of a scan of a module's entries; queued events carry the name's id (a name no program knows when raised goes into one reused text buffer, looked up again when it runs), so graph-raised events and host raises of known names allocate nothing; a module's time is read once per switch between modules (from the start of its run to the start of the next module's, nanoseconds summed per tick), so a module that runs alone in a tick costs two clock reads. Dispatch order, op counts, faults, breakpoint hits and the strict golden are unchanged; the corpus passes whole-state under `WriteBack::All` and observable under `Live`, and the logic graphs at every budget from 1 to 40. `bench_graph_compiled_vs_interpreted` (release, the container that measured SCRIPT-27's code at 50.3 and 38.5 µs, 1.32×, and 24.9 against 4.8 µs, 5.3×, at the start of this WP): the corpus's 84 fault-free graphs 41.6–43.0 µs interpreted against 28.1–29.2 µs compiled per tick, 1.49–1.50×; four op-bound logic graphs 26.5–27.0 against 3.3–3.4 µs, 8.0–8.1×. Instructions (callgrind, 400 ticks): corpus 131.7 M against 80.3 M (SCRIPT-27: 143.0 M against 93.2 M), logic 111.7 M against 8.5 M (13×; SCRIPT-27: 113.9 M against 17.2 M). The "≈ 10–30×" above is met in instructions on op-bound graphs and not in time (8×), and not on the corpus: there generated code is about 6% of a compiled tick, and the rest (the host's per-tick and per-event work, the test probe's call log and allocations, two clock reads per module tick, host calls through the bindings) is shared by both back ends, so with generated code free the corpus ratio would be at most about 1.7×.

**Built (code held outside the world pins the plugin, SCRIPT-31, done).** `euc_kernel::code_pin` records code addresses that holders outside the `World` keep (`CodePin::new`, `CodePin::of_type::<T>`; dropped with the holder), and the replication keyframe sources and sinks pin theirs. A plugin library links its own copy of the kernel, so `export_plugin!` also exports `euc_plugin_link_code_pins`, which `DynLib::create_plugin` calls with the host's registry before `create`, so no plugin code runs unlinked; a library without it is refused, and `PLUGIN_ABI` is 3. Each pin is removed from the registry it was added to. `DynLib::image_range` reads a library's span (Linux: the `dl_iterate_phdr` record whose `PT_LOAD` segments hold the plugin header; Windows: `GetModuleInformation`; macOS and Miri: unknown). `unload_plugin` and every swap refuse while a pin lies in the running plugin's library, naming the hooks, with the plugin running and the world untouched; every unmapping path goes through one check under the registry's lock (`unmap_if_clear`), which on a pin leaks the library, reports it and sets `ScriptHost::plugin_poisoned`, refusing later loads and swaps until a restart. An unknown span refuses while any pin lives. **Built (every holder pins or is classified, SCRIPT-32a, done).** A holder takes the pin inside its registration function: `CodePin::new` for a `fn`; `Pinned::of(value, holder)` for a generic value, whose `CodePin::of_type::<T>` is compiled with `T` in the caller's crate; and for a trait object, the trait carries `euc_kernel::code_pin_method!()`, a provided `code_pin(&self, holder)` compiled into the crate that implements the trait, which the holder calls fully qualified and keeps beside the value in `Pinned::new`. `Pinned<T>` drops its value before its pin, so a plugin's drop glue runs while the unmap is still refused. Replication pins its sinks (`ReplicationSink::code_pin`) and its relevancy policies (on the erased wrapper, whose vtable is compiled with the policy's type, so a policy queued through the world is pinned when the server takes it). `xtask check-code-pins`, a gate step, finds every struct or enum field, public function parameter or bound, and static that can hold a `Box`/`Arc`/`Rc<dyn …>`, a `fn`, a closure or a `&'static` other than `str`, directly or through a type alias, and requires a classified row for each in `engine/ci/code-pins/allow.ron`: 703 rows, 185 of them pending SCRIPT-32b, which pins the remaining holders; the file's `pending_max` stops that number rising. A pending row is not pinned: until SCRIPT-32b, a hot reload while one of those holders keeps a plugin's code is as unsound as it was before SCRIPT-32a.

**Done (a plugin fingerprint over the engine source, SCRIPT-29).** `euc_script`'s build script also hashes the source of the `euc_*` crates it links into `BUILD_FINGERPRINT` (fingerprint scheme 2): from its manifest it follows every `euc_*` key in a dependency table other than `[dev-dependencies]` (optional ones included), resolved through the workspace manifest's `path` entries, and hashes each crate's `Cargo.toml`, `build.rs` and `src/` files by workspace-relative path, with `\r\n` read as `\n`, so checkouts of one commit agree. It reads nothing from the network and needs no new dependency (`src/engine_source.rs`, shared with the crate's tests). A plugin built against another engine checkout with the same `Cargo.lock` now carries another fingerprint and is refused with the same `fingerprint mismatch` as a toolchain change. Hidden files and editor leftovers (`~`, `.orig`, `.rej`, `.bak`, `.swp`) under `src/` are skipped. A test recomputes the walk's digest and compares it with the one the build script folded in. Since SCRIPT-30 (done) the walk covers the whole engine, every `euc_*` crate the workspace manifest places, since a plugin also links engine crates `euc_script` does not (`euc_gameplay`, `euc_physics`) and rustc's `TypeId` does not follow their source: about 30 MB, which the build script hashes in about 1.4 s, and any engine edit reruns it and rebuilds `euc_script` and the three crates that depend on it (about 2.2 s for `euc_script`). Limits: files outside a crate's `src/` that it includes are not hashed, and a dependency the workspace manifest gives no path for is hashed by name and warned about.

**Built (calling the script API from an agent, SCRIPT-19, done).** `ScriptSurface::with_call_tool(sessions, registry)` offers `script_call` (`world.write`): `{session, function | id, args}` calls a `#[script_api(call)]` function by path (or a unique last segment) or by id, as `schema_read` lists them, with the session's `World` lent as its context. The function comes from the session's own `Arc<TypeRegistry>` part when a game's session holds one, otherwise from the registry the surface was given (the engine server gives `euc_script_engine_api::engine_registry()`). Arguments are an object by parameter name or an array in order, each built into a `Value` by its parameter's `TypeInfo` (structs from objects, tuple structs from arrays, enums from a variant name or `{variant, payload}`, lists, options from `null`, the integer and float primitives and text); the result comes back as `euc_reflect::patch::to_json` gives it, or `ok: false` with the `CallError`'s kind and message. Only functions marked `call`; `Internal` ones only in a session whose `script.call.allow_internal` (a new `Session` setting) is on. Only the `World` is lent: a context parameter of another type gets `MissingContext`.

**Built (WASM sandbox core, SCRIPT-07, review).** `euc_script_wasm` runs script modules the host does not trust. A guest is a core WASM module that implements bindgen's WIT world `euc:game/mod` through the canonical ABI's standard names (what `wit-bindgen` emits); the world now exports `run-system: func(system: u32, tick: u64, dt: f64)`. `WasmHost::load` checks size (8 MiB), then the bytes with `wasmparser` (WASM 1.0, saturating float-to-int, sign extension, multi-value, bulk memory and reference types; nothing else), compiles them with `wasmi` 2.0.6 (an interpreter), links only functions whose capability group is in both the `ModManifest` and the `CapabilityGrant`, checks exports, and makes an instance under memory, table and instance limits; no guest code runs there. `WasmHost::tick` calls `run-system` once per manifest system, in load order on the calling thread, each call with fresh fuel (`script.wasm.fuel_per_call`; a host call costs 500 plus 1 per byte of error text). Host functions are the registry's `#[script_api(call)]` functions through `FnInfo::call`; every guest pointer goes through one check of alignment, overflow and bounds, floats cross as canonical NaNs, and while a guest runs the caller's context is moved into the guest's store and a spare stands in for it, so there is no `unsafe`. After a fault the instance is dropped and never entered again; `script.fault_policy` decides what follows (`disable_module` counts `trap_limit` faults within `trap_window_s`, in ticks), and a panic in a host function disables the module whatever the policy. Parameters are `bool`, integers but `u64`, floats, `Entity`, unit enums, records and tuples of these, and `Option` of these, up to 16 flat values; returns are the same or `result<T, string>`; the rest are listed by `WasmBindings::refused`. Limits: guest memory is outside the ECS, so it is **not in saves or rollback until SCRIPT-37 and a module must not run in predicted resimulation**; no events, log, random numbers, text or lists (SCRIPT-34); no guest SDK (SCRIPT-33); determinism is checked in debug and release on x86-64 only (SCRIPT-36). **It is not cleared for mods from strangers**: that needs SCRIPT-36, a week of nightly fuzzing with no open finding, and a person's agreement. A panic ends the process, not the module, in a browser, in a build with `panic = "abort"`, and when it starts inside `wasmi`'s own instruction handlers on x86-64, whose C ABI cannot unwind. Ruling: `reviews/script07-ruling.md`. Each loaded version has a `wasmi` engine of its own, because an engine keeps every module it compiled until it drops: a refused, replaced or unloaded module gives its memory back (`reviews/p5/held-batch-questions-ruling.md` point 1).

**Still to do.** WASM events, text and lists (SCRIPT-34), a guest SDK (SCRIPT-33) and batched queries (SCRIPT-08), `#[script_api]` items in more engine crates (ECS, physics, audio and others, by their owners), the `HotReload` driver that watches and rebuilds, function-level patching, an agent tool and the studio's graph view over the debugger protocol, tools that reach a running game's script host, and the under-2 s edit-to-running reload on the P1 game, which includes the build.

## Purpose and scope

`euc_script` is how game logic gets into the engine quickly and safely. It has three execution
paths that share one generated API (decision D7):

1. **Rust hot reload** for first-party engine and gameplay code: edit a gameplay crate, rebuild,
   and the running editor or PIE session swaps the code in under 2 s with ECS state preserved
   (README §2.5). Shipping builds link the same code statically.
2. **WASM sandbox** (component model) for mods, user-generated content, and AI-generated code
   "on trial": capability-based host API, fuel/epoch time limits, memory caps, deterministic mode
   for networked logic.
3. **Visual scripts**: node graphs authored in graph-tools (studio) compile to a
   `GraphProgram`, which runs interpreted in the editor and compiles to Rust (first-party
   shipping) or WASM (mods) for production.

The common contract is `ScriptApi`: bindings generated from `euc_reflect` metadata on engine
and gameplay types, so the same functions and components are callable from all three paths,
are described as JSON Schema for agents, and are versioned.

**In scope**

- `ScriptHost`: lifecycle of script modules, scheduling script systems into ECS schedules, error isolation and reporting.
- Rust dylib hot reload with state preservation, type re-registration and migration.
- WASM runtime: module loading, WIT interface generation, `HostCapability` grants, resource limits, deterministic configuration, AOT for platforms without runtime code generation.
- Visual script IR, type checker, interpreter, Rust and WASM back ends, latent (async-like) nodes compiled to state machines, debugger hooks.
- `ScriptApi` binding generator (`#[script_api]` attributes), API versioning and stability levels.
- Script debugging: breakpoints and watches for graphs and WASM, logs, profiling spans.
- Trial pipeline for AI-generated code: run under WASM with restricted capabilities, gate, promote.

**Out of scope (owned elsewhere)**

- Graph editing UI: graph-tools (studio). Its visual-script adapter lives in L6 and reads this crate's graph data, node descriptors and debug hooks (GRAPH-D2).
- Gameplay types and rules themselves: [gameplay-framework](gameplay-framework.md) (exposes them through `#[script_api]`).
- Building, compiling and caching Rust crates: [build-system](../build-ops/build-system.md) (`xtask` hot build).
- Mod packaging, signing and distribution: [packaging-deployment](../build-ops/packaging-deployment.md) (`ModPackage`).
- The UGC catalogue (mod identity, versions, hashes, capabilities): [online-services](../networking/online-services.md).
- Mounting mod files: [io-streaming](../assets/io-streaming.md)'s read-only mod mount, which allows only the overrides the `ModManifest` declares.
- Agent task planning and approval for promoting trial code: [agent-orchestration](../ai-tooling/agent-orchestration.md).
- Asset hot reload: [asset-pipeline](../assets/asset-pipeline.md) (`AssetChanged`); this crate only reloads code and graph programs.
- Quest/dialogue graphs: [narrative-cinematics](narrative-cinematics.md) has its own graph runtimes; it may embed `GraphProgram` nodes through game-level glue (see Risks).

## What to build

1. **`ScriptHost` core**: registry of loaded script modules (native, WASM, graph), each with an ID, version, capability set and the systems/event handlers it contributes; inserts them into ECS schedules at declared sets; isolates faults (a failing module is disabled and reported, the engine keeps running).
2. **`#[script_api]` attribute and `euc_script_bindgen`**: marks functions, components, resources and events as scriptable; generates (a) WIT interfaces for WASM, (b) node descriptors for visual scripts, (c) Rust host shims, (d) JSON Schemas and docs for agents. Runs as a build step in `xtask codegen`.
3. **API versioning**: `ScriptApi` has a semantic version; each item has a stability level (`Stable`, `Experimental`, `Internal`); a compatibility checker fails CI if a `Stable` item changes incompatibly.
4. **Hot reload driver (`HotReload`)**: watches gameplay crates, triggers incremental rebuild of the game dylib via `xtask`, then performs the swap protocol (pause at sync point → snapshot → unload → load → re-register → migrate → restore → resume).
5. **Function-level hot patching**: for edits that do not change types, patch function bodies via a jump table (subsecond-style) to cut reload to ≤ 500 ms with no snapshot at all.
6. **State preservation**: snapshot of all components and resources whose types are defined in the reloading dylib, keyed by stable type name + schema hash (`TypeId` changes across builds); `euc_reflect` migrations for changed layouts; rejection with a clear report if migration is missing.
7. **Stable plugin ABI for dylibs**: a single `extern "C"` entry point returning a versioned vtable (`register(&mut App)`, `unregister`), compiled with the same toolchain and dependency set as the host (enforced by a build fingerprint check).
8. **WASM runtime wrapper (`WasmHost`)**: load, instantiate, link host functions per granted capability; per-instance memory cap; fuel for every module (a wall-clock limit for client-only modules comes with SCRIPT-34); trap handling that disables the module and reports.
9. **Capability system (`HostCapability`)**: fine-grained grants (`ecs.read:<component set>`, `ecs.write:<component set>`, `ecs.spawn:<templates>`, `events.emit:<types>`, `ui.widgets`, `audio.play`, `net.rpc:<declared>`, `storage.mod_kv`, `log`), declared in the module manifest, approved by the player/server operator for mods and by policy for AI trial code. No file system, sockets, clock or threads unless granted (most never are).
10. **Batched ECS access for WASM**: query views that copy matching component columns into guest linear memory in one call (and write back changed rows), so a mod system touching 10k entities makes 2 host calls, not 20k.
11. **Deterministic WASM mode**: no threads, canonical NaNs, no relaxed SIMD, fuel-based (not wall-clock) limits; required for server-side and predicted mod logic so replays and netcode stay deterministic.
12. **AOT path for restricted platforms**: precompile WASM to native code at cook/package time (signed artefacts) for consoles and platforms that forbid runtime code generation; interpreter fallback for development on those platforms.
13. **Visual script IR (`GraphProgram`)**: typed SSA-like IR from node graphs; event entry nodes (`OnTick`, `OnInteract`, `OnDamaged`, `OnTriggerEnter`, custom events), pure and impure nodes, flow control, latent nodes (`Delay`, `WaitForEvent`, `MoveTo`) lowered to explicit state machines whose state is ECS data (snapshot- and save-friendly).
14. **Graph type checker**: pin types from `euc_reflect`, implicit conversions table, error messages with node IDs for the editor and agents.
15. **Graph interpreter**: register-based interpreter for editor iteration (instant edits without compile), with breakpoints, step, watches and per-node timing.
16. **Graph back ends**: Rust code generator (readable, formatted, `#![forbid(unsafe_code)]`, compiled into the game crate for shipping) and WASM generator (for mods, via Rust → `wasm32` target or direct WASM emission).
17. **Debugger protocol**: breakpoints, stepping, variable inspection for graphs and WASM (DWARF for WASM where available), exposed to the editor and the agent surface.
18. **AI trial pipeline**: agent-generated gameplay logic is first compiled as a WASM module with a restricted capability set and run in headless gates; promotion to native Rust is a separate reviewed change. The host records `ChangeProvenance` IDs on trial modules.
19. **Mod loader**: reads `.mmod` packages through io-streaming's read-only mod mount (WASM modules, graph programs, assets, manifest), resolves dependencies and load order, verifies signatures, applies capability prompts, and hands the mount the asset overrides the manifest declares.
20. **Diagnostics**: per-module CPU time, fuel used, memory, traps, host-call counts; budget monitors per module; spans `euc.script.<module>.<system>`.
21. **Agent surface**: list modules, load/unload, hot reload, compile/run graphs, inspect capabilities, debug, run trial modules (see Agent surface).

## How it works

### One API, three execution paths

```mermaid
flowchart TB
    R["euc_reflect metadata<br/>#[script_api] on gameplay and engine types"] --> BG[euc_script_bindgen<br/>xtask codegen]
    BG --> WIT[WIT interfaces<br/>euc:game@x.y]
    BG --> ND[Node descriptors<br/>for graph-tools]
    BG --> SH[Host shims<br/>Rust]
    BG --> SC[JSON Schemas + docs<br/>agent surface]
    subgraph Paths
      N[Native Rust<br/>gameplay dylib, hot reload] 
      W[WASM component<br/>mods, AI trial code]
      G[GraphProgram<br/>visual scripts]
    end
    SH --> N
    WIT --> W
    ND --> G
    G -->|editor: interpret| HOST
    G -->|ship: codegen Rust| N
    G -->|mods: codegen WASM| W
    N --> HOST[ScriptHost<br/>schedules, faults, budgets]
    W --> HOST
    HOST --> ECS[(ECS World)]
```

`ScriptHost` treats every module the same way: it contributes systems and event handlers to
named ECS system sets, has a capability set (native first-party modules have `All`), a budget,
and a fault policy. Schedulers do not know which path a system came from.

### Rust hot reload

Development builds split each game into a thin static host (engine + game "shell") and one or
more **gameplay dylibs** (`crate-type = ["dylib"]`, Rust ABI). Engine crates stay in the host,
so their types and `TypeId`s never change during a session; only game-defined types reload.

```text
Edit → xtask hot-build (incremental, sccache) → new dylib + build fingerprint
     → HotReload checks fingerprint (toolchain, features, dependency hashes) == host
     → choose strategy:
         (a) body-only change: patch function pointers through jump table (≤ 500 ms)
         (b) type/system change: full swap protocol below (≤ 2 s)

Full swap protocol (runs at an ECS sync point, world paused):
  1. Snapshot every component/resource registered by the old dylib (reflect, keyed by
     stable type path + schema hash). Drop events of those types.
  2. Remove the dylib's systems from schedules; drop resources holding fn pointers/trait objects.
  3. Unload old dylib (DynLib from euc_platform); load new; call entry → vtable.register(app).
  4. New types register; for each snapshotted type: same schema hash → restore directly;
     changed hash → run euc_reflect Migration chain; no migration → keep snapshot, report,
     and (policy) either reject reload and reload the old dylib, or default-init.
  5. Rebuild schedules; resume. Emit HotReloaded{module, strategy, ms}.
```

- **Why snapshot by name**: Rust `TypeId`s are not stable across compilations, so the reflection
  registry keys reloadable types by `type_path + schema_hash`.
- **Thread-locals, statics and `'static` references** in gameplay dylibs are banned by lint
  (`xtask check-hot-reload`), because they dangle across reloads.
- **Code held outside the world** (SCRIPT-31): replacing the world drops what a plugin put in
  it, but not what it handed to a holder outside it, such as a replication server's keyframe
  source. A plugin may register code outside the World only through APIs that pin it
  (`euc_kernel::code_pin`). The host refuses to unload or swap out a plugin while a live pin lies
  in its library's image, before anything changes, so the plugin keeps running; and every path
  that unmaps a library checks again under the registry's lock. If that last check finds a pin
  (a `register` that panicked after pinning a hook), the library is leaked, the error names the
  hooks, and the host refuses every later plugin load and swap until the process restarts,
  since a leaked library's hook keeps being called and a new build would give its components the
  old build's `TypeId`s. Where the image's span cannot be read (macOS until it has a backend,
  and Miri), any live pin in the process refuses.
- **What must be pinned** (SCRIPT-32, `reviews/p4m-script32-plan-ruling.md` R1 to R3): anything
  plugin code can reach, through the world or through a value a host system takes from the
  world, that can outlive the plugin's mapping in the host process. That is a registry keeping a
  trait object or `fn`, an `Arc` clone the host keeps, a host static or thread-local a host code
  path writes, queued work (pinned, or drained at the swap's sync point), a `&'static` into a
  plugin's data (copied, or its address pinned), and a held value's drop glue (`Pinned` keeps
  the pin until the value is gone). A process that loads no plugin library is out of scope. So
  are a plugin's own statics, on two assumptions: a plugin is a `cdylib` that links its own copy
  of every engine crate, and `code_pin` is the only crate whose statics are linked to the
  host's. Another crate linked that way, or an engine built as a shared `dylib`, brings them back
  into scope; the plugin tests check that a pin a plugin takes lies inside its own image. The
  inventory is `engine/ci/code-pins/allow.ron`, which `xtask check-code-pins` keeps whole.
  Besides the ruling's classes it has three: `host-only` (set only by host code from values
  that never come from a world; it rests on the plugin ABI passing a plugin nothing but the
  World, and if that ABI ever passes anything beyond the World, every host-only row is judged
  again), `call-only` (the function uses the value during the call and keeps nothing past it)
  and `static-descriptor` (a `&'static` table or descriptor whose holder has a row of its own;
  a `&'static` a plugin supplies is judged at the host holder that keeps it). A `pending` row
  is not pinned, and `pending_max` caps them.
- **Function-level patching** (strategy a) is the Dioxus `subsecond` approach: the dylib exports
  a jump table; calls from the host go through it; a body-only edit produces a patch object that
  updates table entries. No state snapshot is needed because no types changed.
- **Shipping**: feature `hot_reload` off; gameplay crates link statically, jump tables compile
  away, zero overhead.

### WASM sandbox

```text
ModPackage / trial module
  ├─ manifest.ron  {id, name, version, api: "euc:game@1.4", capabilities: [...], systems: [...]}
  ├─ module.wasm   (core module, WIT world "euc:game/mod" through the canonical ABI)
  └─ assets/...

Load: verify signature (mod loader) → capability prompt/policy → WasmHost::load:
      size → validate (wasmparser) → compile (wasmi) → resolve API version and link the
      functions of granted groups only → check exports → instantiate under the memory cap.
      No guest code runs.
Run:  WasmHost::tick calls exported `run-system(system, tick, dt)` per manifest system, with
      fresh fuel each. `on-event(kind, payload)` comes with SCRIPT-34, batched query views and
      command buffers with SCRIPT-08
```

- **A core module built from generated WIT** gives typed interfaces and language-agnostic guests
  (Rust is primary; any language `wit-bindgen` serves works). It is what `wit-bindgen` emits before
  `wasm-tools component new` wraps it, so the same source can be wrapped as a component if a
  component runtime arrives (SCRIPT-35); a component binary is refused with an error that says to
  supply the core module. WIT is generated, never hand-written.
- **Capabilities** are unforgeable: a guest that was not granted `ecs-write` simply has no import
  that writes. A function is linked only when its group is in both the manifest and the grant;
  nothing is checked per call. A grant covers a whole group today: grants for single components
  (`EcsWrite(ComponentSetId)`) come with SCRIPT-08's query views.
- **Batched ECS access**: a guest declares a query (`with: [Transform, Health], write: [Health]`);
  per run, the host copies matching rows into a guest-memory buffer in SoA form (one host call),
  the guest iterates locally, then returns a compact list of changed rows (second call). Structural
  changes go through a guest-side command buffer applied at the next sync point.
- **Limits**: fuel per call (deterministic, counts work) for every module. `wasmi` has no epoch
  interruption; SCRIPT-34 gives client-cosmetic modules a wall-clock limit by running fuel in
  slices. Memory cap per instance (default 64 MB; a manifest may ask for less, never more), one
  table of at most 10,000 elements, calls 1,000 deep. Running out of fuel or stack traps the call,
  and growing past the memory cap returns -1 as WASM defines; three traps within 60 s, counted in
  ticks, disable the module.
- **After a trap** the instance is dropped and never entered again: its other systems are skipped
  that tick and the next tick starts a fresh one with empty memory. World writes made before the
  trap stay.
- **Deterministic mode**: threads off, relaxed SIMD off, NaN canonicalisation on, fuel limits only,
  no clock or random imports (randomness comes from the host's seeded `Rng` stream per module,
  SCRIPT-34). Server-side mods and any mod that affects predicted state must use it. It is the only
  mode today: a manifest with `deterministic: false` is refused until SCRIPT-34. Guest memory is
  outside the ECS, so saves and rollback miss it: until SCRIPT-37 a module must not run in
  predicted resimulation.
- **Restricted platforms** (no runtime codegen): WASM is compiled AOT at package time into a
  signed native artefact for that platform; the runtime maps it like a dylib. Until then `wasmi`,
  an interpreter, runs there as everywhere, at lower speed.
- **Isolation per module**: one store/instance per module per world; no shared memory between mods.

### Visual scripting

```mermaid
flowchart LR
    GM[Graph asset<br/>nodes, pins, edges] --> TC[Type check<br/>pin types from euc_reflect]
    TC --> IR[GraphProgram IR<br/>blocks, SSA values,<br/>latent states]
    IR --> INT[Interpreter<br/>editor, PIE]
    IR --> RG[Rust codegen<br/>first-party shipping]
    IR --> WG[WASM codegen<br/>mods]
```

- **Nodes** come from generated `ScriptApi` descriptors (one per `#[script_api]` item) plus core
  flow nodes (branch, sequence, for-each, select, switch on enum, timers).
- **Latent nodes** (`Delay`, `WaitForEvent`, `MoveTo`, `PlayMontageAndWait`) split the graph into
  states; the compiler lowers each event graph into an explicit state machine whose state struct
  is an ECS component (`GraphState<P>`). This makes running graphs snapshot-able for saves,
  rollback and hot reload, unlike coroutine-based designs.
- **Interpreter**: register-based, values in a typed arena per invocation (frame allocator),
  slower than compiled code: about 8× in time (13× in instructions) on op-bound graphs, and about 1.5× where shared host work dominates (SCRIPT-28's measurement); fine for editor iteration and light logic. Edits apply
  instantly by swapping the IR; in-flight state machines migrate if their state layout is unchanged.
- **Rust back end**: emits plain Rust functions and systems with stable names, formatted by
  `rustfmt`, with `// graph: <asset id> node <id>` source maps so profiler spans and errors point
  back to nodes. Generated code is not hand-edited; it is regenerated at cook time.
- **WASM back end**: emits Rust targeting `wasm32-wasip2`-class component targets (v2) or direct
  WASM (v3) for mods.

### AI trial pipeline

1. An agent's generated gameplay logic is compiled as a WASM component (from Rust or from a
   generated graph) with the minimum capability set the task requires.
2. [verification](../ai-tooling/verification.md) runs it headless against scenario tests; the
   host enforces budgets and records traps, host-call counts and capability use.
3. If gates pass, the module can run in PIE and internal playtests while still sandboxed.
4. Promotion to native Rust (statically linked) is a separate change with human review where
   README §4.3 requires it. Promotion keeps the same `ScriptApi` calls, so behaviour is identical.

Trial modules carry a `Provenance` record ([asset-database](../assets/asset-database.md)) that
references the agent run; [agent-orchestration](../ai-tooling/agent-orchestration.md) links it to
its `ChangeProvenance`. The runtime never depends on L6 types.

### Threading and memory

- Native script systems are ordinary ECS systems (parallel by declared access).
- WASM systems run as kernel jobs; instances are not `Sync`, so one module's systems run
  serially, but different modules run in parallel when their declared access does not conflict.
- Memory tags: `MemTag::Script` (host side), guest linear memory accounted per module.
- `unsafe` is allowed in this crate (README §7.3) only at the host boundary: dylib loading,
  jump tables and guest-memory views. Each block has `// SAFETY:` and Miri/loom coverage where
  Miri can model it (dylib loading is covered by integration tests instead).

## Public API sketch

Signatures only. Canonical names: `ScriptHost`, `HotReload`, `WasmModule`,
`HostCapability`, `ScriptApi`, `GraphProgram`.

```rust
// ---------- Host ----------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub struct ScriptModuleId(u64);

#[derive(Clone, Debug, Reflect)]
pub enum ModuleKind { Native, Wasm, Graph }

#[derive(Clone, Debug, Reflect)]
pub struct ModuleInfo {
    pub id: ScriptModuleId,
    pub name: String,
    pub kind: ModuleKind,
    pub version: semver::Version,
    pub api: ApiVersion,
    pub capabilities: CapabilitySet,
    pub deterministic: bool,
    pub provenance: Option<Provenance>,         // from euc_asset_db; set for AI trial modules and mods
    pub status: ModuleStatus,                   // Loaded, Running, Disabled{reason}, Unloaded
}

/// Resource in each world that runs scripts.
pub struct ScriptHost { /* modules, instances, schedules contribution, budgets */ }

impl ScriptHost {
    // WASM modules load into `WasmHost` (euc_script_wasm), which knows the host context's type.
    pub fn load_graph(&mut self, program: &GraphProgram) -> Result<ScriptModuleId, ScriptError>;
    pub fn unload(&mut self, id: ScriptModuleId) -> Result<(), ScriptError>;
    pub fn modules(&self) -> impl Iterator<Item = &ModuleInfo>;
    pub fn set_enabled(&mut self, id: ScriptModuleId, enabled: bool);
    pub fn stats(&self, id: ScriptModuleId) -> ModuleStats; // cpu_us, fuel, memory, traps, host_calls
}

/// Fault policy applied when a module traps or exceeds its budget.
#[derive(Clone, Copy, Debug, Reflect)]
pub enum FaultPolicy { DisableModule, SkipThisTick, ReloadLastGood }

// ---------- Native plugin ABI (dylibs and static) ----------
/// Implemented by every gameplay crate; static in shipping, dylib in development.
pub trait GamePlugin: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn register(&self, app: &mut App);     // App from euc_kernel
    fn unregister(&self, app: &mut App);   // remove systems, resources holding fn pointers
}

/// The only symbol a gameplay dylib exports. Checked against the host fingerprint before use.
#[repr(C)]
pub struct PluginEntry {
    pub abi_version: u32,
    pub build_fingerprint: [u8; 32],  // toolchain + features + dependency lock hash
    pub create: extern "C" fn() -> *mut dyn_plugin::RawPlugin,
}

// ---------- Hot reload ----------
pub struct HotReload { /* watcher, builder handle, swap state */ }

#[derive(Clone, Copy, Debug, Reflect)]
pub enum ReloadStrategy { PatchFunctions, FullSwap }

#[derive(Clone, Debug, Reflect)]
pub struct ReloadReport {
    pub strategy: ReloadStrategy,
    pub build_ms: u32,
    pub swap_ms: u32,
    pub types_restored: u32,
    pub types_migrated: u32,
    pub types_failed: Vec<String>,
}

impl HotReload {
    pub fn watch(&mut self, crate_paths: &[PathBuf]);
    pub fn request(&mut self) -> ReloadTicket;                 // build + swap at next sync point
    pub fn poll(&mut self, t: ReloadTicket) -> ReloadStatus;    // Building, Swapping, Done(ReloadReport), Failed(ScriptError)
    pub fn policy(&mut self) -> &mut ReloadPolicy;              // on missing migration: Reject | DefaultInit
}

// ---------- WASM (euc_script_wasm; built, SCRIPT-07) ----------
/// The capability groups allowed to one module.
pub struct CapabilityGrant(pub BTreeSet<CapabilityGroup>);

/// Host functions guests may link to, from registries, with a pin on each.
pub struct WasmBindings<C> { /* by group and WIT name */ }
impl<C: Any> WasmBindings<C> {
    pub fn new(version: ApiVersion) -> Self;
    pub fn add_registry(&mut self, registry: &TypeRegistry, lend: LendContext<C>) -> Result<(), WasmError>;
    pub fn refused(&self) -> &[(String, String)];
}

pub struct WasmHost<C> { /* modules in load order */ }
impl<C: Any> WasmHost<C> {
    pub fn new(settings: WasmSettings, spare: C) -> Self;
    pub fn load(&mut self, bytes: &[u8], manifest: &ModManifest, grant: &CapabilityGrant, bindings: &WasmBindings<C>) -> Result<ScriptModuleId, WasmError>;
    pub fn reload(&mut self, id: ScriptModuleId, bytes: &[u8], manifest: &ModManifest, grant: &CapabilityGrant, bindings: &WasmBindings<C>) -> Result<(), WasmError>;
    pub fn unload(&mut self, id: ScriptModuleId) -> Result<(), WasmError>;
    pub fn set_enabled(&mut self, id: ScriptModuleId, enabled: bool) -> Result<(), WasmError>;
    pub fn tick(&mut self, ctx: &mut C, env: &TickEnv<'_>) -> WasmTickReport;
    pub fn modules(&self) -> impl Iterator<Item = &WasmModuleInfo>;
    pub fn stats(&self, id: ScriptModuleId) -> Option<&WasmStats>;
}

// ---------- Capabilities ----------
#[derive(Clone, Debug, PartialEq, Eq, Hash, Reflect)]
pub enum HostCapability {
    EcsRead(ComponentSetId),
    EcsWrite(ComponentSetId),
    Spawn(TemplateSetId),
    EmitEvents(EventSetId),
    HandleEvents(EventSetId),
    UiWidgets,
    AudioPlay,
    NetRpc(RpcSetId),
    ModStorage { quota_bytes: u64 },
    Log,
    All, // native first-party only; never granted to WASM (SCRIPT-07 grants whole groups, `CapabilityGroup`)
}

#[derive(Clone, Debug, Default, Reflect)]
pub struct CapabilitySet(pub BTreeSet<HostCapability>);

/// Decision for a module's requested capabilities (from player prompt, server policy or agent policy).
#[derive(Clone, Debug, Reflect)]
pub struct CapabilityGrant { pub granted: CapabilitySet, pub granted_by: GrantSource }

// ---------- Generated API ----------
/// Marks items as part of the ScriptApi; drives bindgen. The attribute is defined in
/// `euc_reflect_macros` as reflection metadata, so crates below or beside scripting (gameplay,
/// UI, narrative) can annotate items without depending on `euc_script`.
/// #[script_api(stability = "stable", since = "1.2")]
/// pub fn apply_effect(target: Entity, effect: AssetRef<GameplayEffect>) -> Option<ActiveEffectHandle>;
pub use euc_reflect::script_api;

/// Generated registry of everything callable from scripts.
pub struct ScriptApi { /* functions, components, events, enums with schemas */ }

impl ScriptApi {
    pub fn version(&self) -> ApiVersion;
    pub fn items(&self) -> impl Iterator<Item = &ApiItem>;    // name, kind, signature, stability, docs, schema
    pub fn wit(&self) -> &str;                                // generated WIT package text
    pub fn check_compat(old: &ScriptApi, new: &ScriptApi) -> CompatReport;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub struct ApiVersion { pub major: u16, pub minor: u16 }

// ---------- Visual scripting ----------
/// Compiled, type-checked program from one graph asset.
#[derive(Clone, Debug, Reflect)]
pub struct GraphProgram {
    pub source: AssetId,
    pub api: ApiVersion,
    pub entries: Vec<GraphEntry>,          // event kind → block
    pub blocks: Vec<IrBlock>,
    pub state_layout: StateLayout,         // latent state machine fields (stored as GraphState component)
    pub source_map: Vec<(IrLoc, NodeId)>,
    pub capabilities: CapabilitySet,       // derived from nodes used
}

pub struct GraphCompiler;
impl GraphCompiler {
    pub fn check(graph: &ScriptGraph, api: &ScriptApi) -> Result<(), Vec<GraphDiagnostic>>;
    pub fn compile(graph: &ScriptGraph, api: &ScriptApi) -> Result<GraphProgram, Vec<GraphDiagnostic>>;
    pub fn emit_rust(p: &GraphProgram) -> String;
    pub fn emit_wasm(p: &GraphProgram) -> Result<Vec<u8>, ScriptError>;
}

#[derive(Clone, Debug, Reflect)]
pub struct GraphDiagnostic { pub node: NodeId, pub pin: Option<PinId>, pub severity: Severity, pub message: String }

// ---------- Debugging ----------
pub trait ScriptDebugger {
    fn set_breakpoint(&mut self, at: DebugLoc) -> BreakpointId;   // NodeId for graphs, wasm offset/line for WASM
    fn clear_breakpoint(&mut self, id: BreakpointId);
    fn step(&mut self, mode: StepMode);
    fn locals(&self) -> Vec<(String, ReflectValue)>;
}

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum ScriptError {
    #[error("build fingerprint mismatch: dylib built with different toolchain or dependencies")]
    FingerprintMismatch,
    #[error("API version {wanted:?} not supported (host supports {supported:?})")]
    ApiVersion { wanted: ApiVersion, supported: Vec<ApiVersion> },
    #[error("capability not granted: {0:?}")]
    CapabilityDenied(HostCapability),
    #[error("module trapped: {0}")]
    Trap(String),
    #[error("out of fuel or deadline exceeded")]
    Budget,
    #[error("migration missing for {type_path}")]
    MigrationMissing { type_path: String },
    #[error("graph has {0} errors")]
    Graph(usize),
    #[error("signature verification failed")]
    Signature,
}
```

## Data formats and schemas

- **`ModManifest` (`manifest.ron`), as built (SCRIPT-07)**: `(id, name, version, api: "euc:game@MAJOR.MINOR", capabilities: ["ecs-read", ..], systems: [1 to 16 unique names; the index is run-system's "system"], memory_mb: optional, deterministic: true)`, at most 64 KiB, unknown fields refused. The mod loader (SCRIPT-09) adds the rest of the design below.
- **`ModManifest`, full design**: `{id, name, version, api: "euc:game@MAJOR.MINOR", kind: Wasm|Graph, capabilities: [..], deterministic: bool, side: Client|Server|Both, depends: [{id, version_req}], load_after: [..], overrides: [asset path prefix]}`. `overrides` lists the base assets the mod may replace; the mod mount refuses any other. Validated against a JSON Schema exported by `euc_reflect`.
- **WIT package `euc:game@MAJOR.MINOR`**: generated from `ScriptApi`; one interface per capability group (`ecs-read`, `ecs-write`, `spawn`, `events`, `ui`, `audio`, `net`, `storage`, `log`) so linking only the granted interfaces enforces capabilities. Checked into the repo as a generated artefact for diffing.
- **Graph asset (`.mgraph`)**: `{nodes: [{id, kind: ApiItemRef|Core, pos, pin_defaults}], edges: [{from: (node, pin), to: (node, pin)}], variables, api_version}` in RON; cooked to `GraphProgram` binary (`euc_reflect` fast binary) by an [asset-pipeline](../assets/asset-pipeline.md) `Processor`.
- **AOT artefact (`.mwasm-<platform>`)**: header `{magic "MWAOT", runtime_version, wasm_hash: ContentHash, platform, signature}` + native code; produced by the cook farm; signature checked at load.
- **Hot reload snapshot**: in-memory only; `{type_path, schema_hash, rows: reflect binary}` per type.
- **Build fingerprint**: blake3 over `rustc -vV`, enabled features, `Cargo.lock` subset of host-shared crates, target triple.
- **CVars owned**: `script.hot_reload` (dev true), `script.wasm.max_memory_mb` (64), `script.wasm.fuel_per_call` (1M), `script.wasm.epoch_ms` (2), `script.fault_policy` (`DisableModule`), `script.graph.interpret_in_pie` (true), `script.trial.default_caps` (minimal set).

## Integration points

| Module | Scripting consumes | Scripting provides |
|---|---|---|
| [ecs](../core/ecs.md) | Schedules, system sets, dynamic (reflection-based) queries, `WorldSnapshot`, `Commands` | Script systems inserted into schedules; `GraphState<P>` components |
| [reflection](../core/reflection.md) | `TypeRegistry`, `TypeInfo`, `SchemaExport`, `Migration`, stable type paths + schema hashes | `#[script_api]` metadata extension (`FieldAttr` for stability/since) |
| [platform](../core/platform.md) | `DynLib` (load/unload, symbol lookup), file watching | — |
| [runtime-kernel](../core/runtime-kernel.md) | `App`, `EnginePlugin`, `JobSystem` | `GamePlugin` loading for gameplay crates |
| [memory](../core/memory.md) | `FrameAllocator` (interpreter frames), `MemoryBudget` | Per-module memory reports |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `BudgetMonitor`, spans | Per-module CPU/fuel/memory/trap metrics |
| [asset-database](../assets/asset-database.md) | `AssetId`, `AssetRef<T>`, `Provenance` | Graph and mod asset types |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor` registration, `AssetChanged` | Graph → `GraphProgram` processor; WASM AOT processor per platform |
| [io-streaming](../assets/io-streaming.md) | The read-only mod mount in the `Vfs` mount stack | The manifest's `overrides`, which the mount enforces |
| [gameplay-framework](gameplay-framework.md) | `#[script_api]`-annotated functions, components, events | — (gameplay does not depend on scripting) |
| [input](input.md), [ui-runtime](ui-runtime.md), [narrative-cinematics](narrative-cinematics.md) | `#[script_api]`-annotated items found in the type registry at startup (no crate edge) | — |
| graph-tools (studio) | — (graph-tools depends on this crate; its adapter lives in L6) | `ScriptGraph` and `GraphProgram` data, node descriptors, diagnostics with node IDs, live debug data |
| editor-shell (studio) | — (no crate edge upward) | `HotReload` and `ScriptHost` state for the script module panel, hot-reload status and debugger panel (implemented in editor crates) |
| [build-system](../build-ops/build-system.md) | `xtask hot-build`, `xtask codegen` | Bindgen step; hot-reload lints (`xtask check-hot-reload`) |
| [packaging-deployment](../build-ops/packaging-deployment.md) | `ModPackage` contents read as `.mmod` files, and their signatures (no crate edge upward) | `ModManifest` schema and `AotTarget` for the packer; mod loader; AOT artefacts per platform |
| [verification](../ai-tooling/verification.md) | — (verification runs trial modules through the agent surface; no crate edge upward) | Trial-module run reports (traps, capability use, budgets) |
| [agent-orchestration](../ai-tooling/agent-orchestration.md) | — | Trial pipeline hooks; promotion reports |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `script.*` commands; `ScriptApi` schema as agent-readable catalogue |
| [anti-cheat](../networking/anti-cheat.md) | — | Loaded-module list and `ContentHash`es, carried in the replication connect handshake; no crate edge (AC-D7) |
| [online-services](../networking/online-services.md) | — | `ModManifest` identity, version, hash and capabilities for the UGC catalogue, as data through packaging (no crate edge) |

**Interface requests**

- [reflection](../core/reflection.md): stable `type_path` and `schema_hash` per registered type, and registry support for unregistering/re-registering types at runtime (hot reload).
- [reflection](../core/reflection.md): host the `#[script_api(stability, since)]` attribute (in `euc_reflect_macros`) and reflect free functions as well as types, so any crate can expose items to scripts without a dependency on `euc_script`; bindgen reads the registry.
- [platform](../core/platform.md): `DynLib::unload` must be supported on desktop development platforms, and a file-watch primitive with debounced change events.
- graph-tools (studio): `GraphModel` must allow the model to supply diagnostics per node/pin and live debug values (breakpoint hit, watch values).
- [packaging-deployment](../build-ops/packaging-deployment.md): `ModPackage` carries the manifest above and per-platform AOT artefacts; signing keys are platform-specific.
- [replication](../networking/replication.md): answered. The connect handshake carries the loaded-module list `module_hashes [(name, ContentHash)]`; anti-cheat allow-lists client mods from it (AC-D7).
- [io-streaming](../assets/io-streaming.md): a read-only mod mount in the mount stack that applies only the overrides a `ModManifest` declares.

## Performance budgets

Console baseline unless stated.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Hot reload, body-only patch (edit → running) | ≤ 0.5 s | 1 s | `hot_reload_e2e` on reference dev machine |
| Hot reload, full swap incl. incremental build (README §2.5: < 2 s) | ≤ 1.5 s | 2 s | same |
| Swap protocol alone (snapshot + unload + load + restore), 100k entities with game types | ≤ 150 ms | 300 ms | `bench_swap_100k` |
| WASM host call overhead (simple import) | ≤ 30 ns | 80 ns | `bench_host_call` |
| WASM batched query view, 10k rows × 3 components (copy in + changed rows out) | ≤ 60 µs | 150 µs | `bench_wasm_query_10k` |
| WASM compute vs native Rust (same algorithm, JIT/AOT) | ≤ 1.6× slower | 2.5× | `bench_wasm_vs_native` suite |
| WASM module instantiate (cached compiled module) | ≤ 1 ms | 5 ms | `bench_instantiate` |
| Total script time per tick, single-player (all modules) | ≤ 0.5 ms | 0.8 ms (gameplay's critical-path share, README §2.3) | per-module metrics |
| Total mod time per tick, server, all mods | ≤ 0.3 ms | 0.6 ms of the 6 ms server budget | server telemetry |
| Graph interpreter vs compiled Rust | ≤ 20× slower | 40× | `bench_graph_compiled_vs_interpreted` |
| Graph compile (500-node graph) to IR | ≤ 20 ms | 50 ms | `bench_graph_compile` |
| Graph edit applied in PIE (interpreted) | ≤ 100 ms | 250 ms | editor integration test |
| Memory per WASM instance (default cap) | ≤ 16 MB typical | 64 MB cap | module stats |
| Allocations per native or AOT script call on host side | 0 | 0 | allocation-counting tests |

Until SCRIPT-35 the sandbox runs on `wasmi`, an interpreter, which cannot meet the "WASM compute vs
native Rust" row; the row stays and waits for SCRIPT-35. The WASM rows are measured by SCRIPT-36.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `wasmtime` (Apache-2.0 WITH LLVM-exception) | current LTS line, decided in SCRIPT-35 | 1 | An optional, faster back end for desktop and servers (Cranelift JIT) | **Not a dependency**: its licence needs a person's decision (SCRIPT-35); about 95 more crates and frequent security updates; JIT not allowed on some consoles | Behind `WasmHost`, with `wasmi` as the reference and the same security suite |
| `wasmi` (MIT/Apache-2.0) | `=2.0.6` | 0 | The sandbox's runtime everywhere (SCRIPT-07): an interpreter with fuel, no generated code, no async runtime | About 7 to 29 times slower than `wasmtime` in the ruling's rough tests; RustSec does not carry its fixes | Only through `euc_script_wasm`, with `portable-dispatch`; read its changelog at each release; `wasmparser` checks every module first |
| `wasmparser` | `0.264` | 0 | Checks a module's bytes and features before the runtime sees them | None | Only through `euc_script_wasm` |
| `wit-parser`, `wit-component`, `wat` | `0.264`, `1.264` | 0, tests only | Hold the host's canonical ABI to the reference one; build test guests | Tooling churn | Pinned in the workspace; never in a shipped build |
| `wit-bindgen` | decided in SCRIPT-33 | 0 | Guest bindings from our generated WIT | Tooling churn | Our bindgen generates WIT, upstream generates guest code |
| `subsecond` (Dioxus, MIT/Apache-2.0) | latest stable | 1 | Function-level hot patching via jump tables | Young project; Rust-ABI assumptions; platform coverage | Wrap behind `HotReload`; fork if needed for ECS-aware patch application and our build fingerprint. Why: fastest known approach to sub-second Rust iteration |
| `hot-lib-reloader` (MIT) | latest stable | Reference | Dylib reload patterns and file watching | No state preservation | Study only; our swap protocol adds reflection snapshots and migrations |
| `libloading` (via [platform](../core/platform.md) `DynLib`) | latest stable | 0 | Dylib loading | Platform's concern | Keep behind `DynLib` |
| `notify` (via platform) | latest stable | 0 | File watching for hot reload | Debouncing quirks per OS | Wrap in platform's watch primitive |
| `cranelift-*` | latest stable | 2 (v3) | Possible direct WASM emission or graph JIT | Large dependency | Only if graph interpreter speed becomes a problem; otherwise Rust codegen covers shipping |
| `syn`, `quote`, `proc-macro2`, `prettyplease` | latest stable | 0 | `#[script_api]` macro and Rust codegen from graphs | None | Keep |
| `semver` | latest stable | 0 | Module and API versions | None | Keep |

Rejected: embedding Lua (`mlua`) or JavaScript (`rquickjs`, `deno_core`) as the main script
language. They add a second typing model and runtime, make determinism harder, and duplicate
what WASM already gives us with stronger sandboxing (D7). Mod authors who want those languages can
compile them to WASM.

## Everything needed to be fully operational

- **Build integration**: `xtask hot-build` (incremental dylib build with shared target dir and sccache), `xtask codegen` (bindgen → WIT, node descriptors, schemas), `xtask check-hot-reload` lint (no statics/thread-locals/`'static` borrows in gameplay dylibs), API compatibility check in CI.
- **Project templates**: each `games/*` template splits into a static shell plus gameplay dylib crates, with `GamePlugin` implementations and hot reload wired.
- **Guest SDK**: `euc_mod_sdk` Rust crate (generated guest bindings, query-view helpers, test harness), a mod template, and docs; a second SDK example in one other component-model language to prove language neutrality.
- **Editor**: script module panel (loaded modules, status, budgets, capabilities), hot-reload status toasts with timings and migration warnings, graph debugger (breakpoints, watches, step), capability prompt UI for mods, API browser generated from `ScriptApi`.
- **Platform work**: AOT pipeline per console target, signing keys, loader that maps signed artefacts; desktop JIT allowed.
- **Security review**: threat model for the WASM boundary (capability escape, memory-view bugs, resource exhaustion), external audit before UGC launch (P7).
- **Content**: example graphs (door, pickup, timed trap, quest step), example WASM mods (new game mode, HUD widget, NPC behaviour tweak).
- **Docs**: rustdoc; `AGENT.md` with invariants; modder guide; "write gameplay with hot reload" guide.

### Definition of done (S at P1, v1 at P2, v2 at P5)

- [ ] P1: `ScriptHost`, `GamePlugin`, full-swap hot reload with state preservation under 2 s on the P1 game; static linking in shipping builds.
- [ ] P2: `#[script_api]` and bindgen produce schemas and docs for gameplay types; agent surface lists the API.
- [ ] P2: visual scripts: type checker, interpreter in PIE, Rust back end; the P2 tier gates and wind run on them.
- [ ] P5: WASM sandbox with capabilities, limits, deterministic mode and batched queries; trial gameplay code runs in it.
- [ ] P5: AI trial pipeline used for at least 10 agent-generated gameplay tasks, with promotion reports.
- [ ] All hard-limit budgets met; WASM boundary fuzzed; Miri/loom coverage on guest-memory views.

v3 (P7): WASM mods sandboxed on private servers, running deterministically; function-level patching default, console AOT for mods, UGC at scale (thousands of mods,
load-order resolution, signed distribution), external security audit passed.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Capability linking, manifest validation, API compat checker, graph type checker rules, IR lowering of latent nodes | All rules covered; line coverage ≥ 85% |
| Hot reload integration | Scripted edits on the P1/P3 sample games: body-only, add field, remove field, rename with migration, add system, remove system; run 200 reload cycles | State preserved (reflection compare) in 100% of cycles; zero crashes; leaks ≤ 1 MB per 100 reloads |
| Hot reload negative | Reload with missing migration, mismatched fingerprint, panicking `register` | Rejected cleanly with report; old code keeps running |
| Sandbox security | Guests attempting writes without capability, out-of-bounds view access, infinite loops, memory bombs, deep recursion | 100% contained: trap or deny, host unaffected, module disabled per policy |
| Fuzz | `cargo fuzz` on manifest parsing, WIT host-call argument decoding, guest-memory view descriptors, graph asset decoding | 2 CPU-hours nightly, zero host crashes |
| Determinism | Deterministic WASM mod on server and client replays, 10k ticks, across x86-64 and ARM64 | Identical state hashes on the same build; documented cross-arch result (target identical) |
| Graph equivalence | For a corpus of 200 graphs: interpreter, Rust back end and WASM back end produce the same outputs for the same inputs and seeds | 100% equal |
| Golden | Generated WIT and node descriptors for the engine API | Match approved goldens; diffs on `Stable` items require human approval |
| API compat | Compat checker on every PR | No incompatible change to `Stable` items without a major version bump |
| Perf | Bench suite in Performance budgets | Hard limits block merge; > 5% regression blocks unless approved |
| Soak | 1 hour with 50 WASM mods loaded, random enable/disable and reload every 10 s | No leaks, no budget violations, no host crashes |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton** of all sub-crates. Gate: compiles; `check-deps` passes.
2. **`GamePlugin` + `ScriptHost` core** (native modules only). Gate: P1 game runs as a plugin.
3. **Full-swap hot reload** (fingerprint, snapshot by type path, unload/load, restore). Gate: hot reload integration suite (subset).
4. **Migrations on reload** with reflection. Gate: add/remove/rename field tests.
5. **`#[script_api]` + bindgen** (schemas and docs first, WIT second, node descriptors third). Gate: goldens.
6. **WASM runtime wrapper + capabilities** (link-time capability enforcement). Gate: sandbox security suite.
7. **Batched query views** (`unsafe` boundary; human review). Gate: Miri where possible + fuzz + perf.
8. **Deterministic mode + fuel**. Gate: determinism test.
9. **Graph IR, type checker, interpreter** (three tasks). Gate: unit + equivalence (interpreter only).
10. **Rust and WASM back ends**. Gate: graph equivalence corpus.
11. **Debugger protocol**, **mod loader**, **AI trial pipeline** (one task each).
12. **Function-level patching** (v2/v3). Gate: body-only reload ≤ 0.5 s.
13. **Console AOT** (platform teams, private backends).

### Context to give agents

- This doc; reflection spec (type registry, schema hash, migrations); ECS dynamic query API;
  platform `DynLib`; the WASM runtime wrapper's internal design notes; for bindgen tasks, the
  generated WIT golden; for security tasks, the threat model document.

### Invariants to put in every prompt

1. A WASM guest can only reach host functionality through imports linked for its granted capabilities.
2. Guest memory views are bounds-checked on every host access; the host never trusts guest pointers or lengths.
3. Deterministic modules use fuel limits, no clock, no threads, no relaxed SIMD, and host-seeded RNG only.
4. Hot reload never runs while systems are executing; it happens at a sync point with the world paused.
5. Reloadable types are keyed by stable type path + schema hash, never `TypeId`.
6. Shipping builds contain no hot-reload or interpreter code paths for first-party code.
7. `Stable` `ScriptApi` items never change incompatibly without a major version bump.
8. Generated code (WIT, bindings, graph Rust) is never hand-edited; change the generator.

### Known traps for agents

- Granting `HostCapability::All` to a WASM module "to make the test pass".
- Calling a host import per entity instead of using batched query views.
- Storing `fn` pointers or `Box<dyn Trait>` from the dylib in engine-owned resources (dangle after unload).
- Using `TypeId` as a snapshot key (breaks after rebuild).
- Using epoch interruption for deterministic modules (wall-clock dependent).
- Making a latent graph node with a hidden coroutine instead of explicit `GraphState` (breaks saves/rollback).
- Editing generated bindings directly.

### Human review required

- Every change to the WASM boundary, capability model, guest-memory views and `unsafe` (security area).
- `ScriptApi` major version bumps and `Stable` item changes.
- Mod signing and AOT artefact loading.
- Promotion of AI trial modules into protected areas.

## Agent surface

Registered under `script.`. Loading, unloading and running modules or graphs needs `world.write`;
`script.hot_reload` and `script.trial_run` also need `session.manage`. Granting capabilities
beyond the trial default needs `admin`, which only humans and the orchestrator hold. All calls audited.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `script.api` | `{filter?, stability?}` | `ScriptApi` items with signatures, docs, schemas | None |
| `script.api_diff` | `{from_version, to_version}` | `CompatReport` | None |
| `script.list_modules` | `{world}` | `[ModuleInfo + ModuleStats]` | None |
| `script.load_wasm` | `{world, asset_id \| bytes_b64, manifest, capabilities}` | `{module_id}` or denial | Loads module |
| `script.unload` / `script.set_enabled` | `{world, module_id, enabled?}` | `{ok}` | Changes module state |
| `script.hot_reload` | `{crates?: [name]}` | `ReloadReport` | Rebuilds and swaps code |
| `script.compile_graph` | `{graph_asset \| graph_json}` | `{program_id, diagnostics}` | Stores program in session |
| `script.run_graph` | `{world, program_id, entry, args, ticks?}` | `{outputs, trace?}` | Runs interpreted |
| `script.call` | `{session, function \| id, args}` | The result as JSON, or the `CallError` | Runs a `#[script_api(call)]` function on the session's world (`world.write`); `Internal` ones only with `script.call.allow_internal` |
| `script.emit_rust` | `{program_id}` or `{graph}`; also `name` and `context` | Generated Rust source | None |
| `script.debug` | `{module_id, action: set_bp \| clear_bp \| step \| continue \| locals, loc?}` | Debug state | Pauses/steps world |
| `script.trial_run` | `{source: rust_crate \| graph, task_id, scenario_suite}` | Trial report (gates, traps, capability use, budgets) | Builds and runs headless |
| `script.capabilities` | `{module_id}` | Requested vs granted sets | None |

Invariants exposed: the eight invariants from "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P4 | `GamePlugin`, full-swap hot reload with reflection snapshots, `#[script_api]` with schemas/docs, `ScriptHost` for native modules, visual scripts (type checker, interpreter, Rust back end) | P5 needs sandboxed trial gameplay code and visual scripting for missions |
| v2 | P5–P6 | WASM sandbox (capabilities, limits, deterministic), batched queries, the WASM back end for graphs, visual scripting for missions, debugger, mod loader, AI trial pipeline, function-level patching | P7 private-server mods, console AOT needs, or interpreter speed limiting designers |
| v3 | P7 | Console AOT for mods, signed UGC distribution, thousands of mods with load-order resolution, graph JIT if needed, cross-architecture deterministic WASM, external security audit | — (10-year target) |

10-year notes: agents will write most gameplay code. The trial-then-promote flow makes agent code
safe to run immediately while review catches up, and `ScriptApi` schemas are the catalogue agents
plan against. Expect the WASM component model to become the default plugin format for third-party
engine extensions as well, not only mods.

## Risks and open questions

- **Rust ABI instability for dylib hot reload.** Mitigation: same toolchain and dependency fingerprint enforced; engine types stay in the host; fall back to full restart with state snapshot if the fingerprint changes.
- **`subsecond`-style patching maturity.** Mitigation: full-swap path always available; patching is an optimisation.
- **Console restrictions on executable memory** may block even signed AOT artefacts for mods. Mitigation: platform-holder discussions early; fallback is interpreted WASM for light mods and no code mods on that platform.
- **WASM boundary vulnerabilities** (memory-view bugs). Mitigation: bounds checks on every view, fuzzing, human review, external audit before UGC.
- **Visual-script performance cliffs** when designers build heavy logic in the interpreter. Mitigation: per-graph cost metrics in editor, automatic warning above 0.1 ms/tick, compiled back ends for shipping.
- **API churn breaking mods.** Mitigation: stability levels, compat checker, host supports current and previous major `ScriptApi` versions.
- **Narrative and scripting.** Settled by NAR-D5: narrative owns a `QuestHook` trait, and game-level glue that links both crates implements it with script-backed actions and registers it at startup. Neither crate depends on the other.
- **Mod allow-listing depends on the replication handshake.** Anti-cheat reads module `ContentHash`es from its `module_hashes` field (AC-D7) with no crate edge, so a change to that field is a change to scripting, replication and anti-cheat together.
- **Open question**: should ability tasks ([gameplay-framework](gameplay-framework.md)) share the `GraphProgram` runtime? Current lean: not in v2; revisit in v3 once `GraphState` snapshots are proven for rollback.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| SCRIPT-D1 | Three paths (native hot reload, WASM, graphs) over one generated `ScriptApi` | One API surface for code, mods, designers and agents | Separate APIs per path (drift, duplicated docs) |
| SCRIPT-D2 | Bindings generated from `euc_reflect`, never hand-written | Reflection is the single source of truth (README principle 8) | Hand-written bindings |
| SCRIPT-D3 | Snapshot reloadable state by type path + schema hash | `TypeId` is unstable across builds | `TypeId` keys; restart-on-reload |
| SCRIPT-D4 | WASM component model with link-time capability enforcement. *Amended by SCRIPT-07 (delegated ruling, 2026-12-23, `reviews/script07-ruling.md` point 2): guests are core modules built from the generated WIT through the canonical ABI, not component binaries; typed imports and link-time capabilities stay* | Unforgeable capabilities, typed interfaces, language-neutral | Core WASM with ad-hoc imports; runtime per-call permission checks |
| SCRIPT-D5 | Batched query views for guest ECS access | Host-call overhead dominates otherwise | Per-entity host calls |
| SCRIPT-D6 | Latent graph nodes lowered to explicit state stored in ECS | Snapshot, save, rollback and hot reload friendly | Coroutines/fibers in the interpreter |
| SCRIPT-D7 | Graphs interpreted in editor, compiled to Rust/WASM for production | Instant iteration and shipping speed | Interpreter in shipping |
| SCRIPT-D8 | AI-generated gameplay runs first as sandboxed WASM, promoted by reviewed change | Run agent code immediately without trusting it | Direct native merge; no execution until review |
| SCRIPT-D9 | No Lua/JS embedding | One type system, stronger sandbox, determinism | `mlua`, `rquickjs`, `deno_core` |
| SCRIPT-D10 | AOT artefacts for platforms without runtime codegen | Console compliance | JIT everywhere; interpreter-only on consoles |
