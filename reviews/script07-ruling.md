# SCRIPT-07 ruling: the WASM sandbox

Decision Maker for Ollie (delegated), 2026-12-23.

**Model.** I ran as Claude Opus 5.6 (`claude-opus-5-6`). Ollie's instruction names Opus 5.5 at high effort. This session could not select that model, and I cannot see which effort level I ran at.

Read at `main` `8e78c652`: AGENTS.md; build README rules; SCRIPT-05 to 11, 18, 21, 25, 32a and 32b; the scripting spec and settings; `euc_script`, `euc_script_bindgen`, `euc_script_engine_api`; `euc_reflect`'s call API; `deny.toml`, `layers.ron`, `code-pins/allow.ron`, `check-server`, `wasm-test`, `fuzz`. I read the build spec on all 391 branches on origin: the highest id anywhere is SCRIPT-32b, so **SCRIPT-33 is the next free id**.

## The short version

- **Runtime now: `wasmi` 2.0.6**, an interpreter. `deny.toml` already allows its licence and those of everything it pulls in.
- **Wasmtime is much faster, but only Ollie can allow its licence** (see "For Ollie"). Nothing in SCRIPT-07 waits for that answer.
- **SCRIPT-07 shrinks from XL to L** and is buildable now in one PR. Five follow-ups are filed, SCRIPT-33 to SCRIPT-37.
- **Guests are core WASM modules built from our generated WIT with the standard canonical ABI.** I built an unmodified `wit-bindgen` Rust guest and ran it in `wasmi`.
- **The sandbox is not cleared for strangers' mods.** SCRIPT-07 is for our own, agents' and test modules, until the conditions in point 14 are met.

## Evidence I checked today

Probes are in `/tmp/s07`, on the shared 4-core x86-64 container, release builds. Treat the timings as rough.

| | `wasmi` 2.0.6 | `wasmtime` 52.0.1 (LTS line 48.0.12) |
|---|---|---|
| Licence | MIT/Apache-2.0 | Apache-2.0 WITH LLVM-exception |
| cargo-deny 0.20.2, our `deny.toml` | nothing rejected | 27 crates rejected |
| Crates added (normal and build) | 8 | 96 with Cranelift and components |
| Clean debug build | 13 s | 72 s |
| Async runtime | none | none with `async` off |
| Runs without generating code (consoles, browser) | yes | only through Pulley, its interpreter |
| `wasm32-unknown-unknown` host | builds and runs in node | fails with `std`; type-checks as `no_std`, which I did not run |
| Component model | no | yes |
| Fuel | yes, tied to WASM bytecode | yes |
| Epoch interruption | no | yes |
| 10M-step integer loop | 31 ms (`auto-dispatch`), 90 ms (`portable-dispatch`) | 13 ms |
| 10M-step memory loop | 84 ms, 188 ms | 6.5 ms |
| Trivial host call | 24 ns, 35 ns | 3.4 ns |

**Security record, neither spotless.**

- **Wasmtime:** RustSec lists 71 advisories for the `wasmtime` crate in 2026. Many are in parts we would turn off (async, Winch, GC, WASI). Others are not: the October Cranelift sandbox escapes scored 9.9, and there are component-model memory bugs. Fixes are prompt and announced. The current ones are dated 17 December.
- **wasmi:** RustSec lists none, but that is not a clean record. Versions 2.0.0 to 2.0.2 are yanked. The changelog for 2.0.1 to 2.0.5 lists use-after-frees, a signature-check bypass, miscompilations and an unsafe SIMD store. Because these never reach RustSec, **cargo-deny will not warn us** (point 12). It has had two outside audits, both of versions before 1.0.
- **A bug still in 2.0.6:** a function body with bytes after its final `end` panics a build with debug assertions. The changelog has the fix as unreleased. `wasmparser` 0.264 rejects the same bytes, so validating first closes it (point 5).

**The guest path works end to end.** I added one export to the engine's checked-in `script_api.wit` and built a guest with stable Rust 1.99 and `wit-bindgen` 0.64.1 for `wasm32-unknown-unknown`, with no component tooling. Its imports are the standard names, such as `euc:game/ecs-read@0.1.0` / `euc-gameplay-damage-health`. It passed the validator, the strict limits and linking.

**Determinism holds across the builds I could run.** That guest ran 10,000 ticks, including host calls and error strings, and gave the same hash (`5c7a7fb638bc2235`) and the same fuel (45,908,200) in x86-64 debug, x86-64 release and wasm32 in node. ARM64 is untested.

**Other candidates.** `wasmer` 7.6 (MIT) is another large native runtime, and I did not probe it. `wasm3` last released in 2021 and is C. `tinywasm` and `wasm_component_layer` have little use; the second last released in 2024. None beats the two above.

## Rulings

### 1. Runtime

`wasmi` `=2.0.6`, used only through a new crate, `euc_script_wasm`.

- **Features:** `default-features = false`, `["std", "stable", "validate", "deterministic", "portable-dispatch"]`. Leave off `simd`, `memory64`, `wat` and `auto-dispatch`.
- **Why `portable-dispatch`, although it is 1.5 to 3 times slower:** `auto-dispatch` uses a tail-call loop only in optimised builds without debug assertions. Our gate tests debug builds, so the shipped loop would be one the gate never ran. SCRIPT-36 may switch once the gate runs the suite in release.
- **Why `=`:** fuel counts and trap points are golden results, like the other `=` pins.
- **`wasmparser` 0.264** is a direct dependency, `default-features = false`, `["std", "validate", "features"]`.
- **Dev-dependencies only:** `wat` 1.264, `wit-parser` 0.264, `wit-component` 0.264 (`dummy-module`). Each is offered under MIT or Apache-2.0 among others, and all passed `deny.toml`.

**What this gives up.** `wasmi` cannot meet the spec's compute budget (2.5 times native). The spec keeps that row and says it waits for SCRIPT-35.

### 2. Module format (amends SCRIPT-D4)

A guest is a **core WASM module** that implements the WIT world `euc:game/mod` through the canonical ABI's standard ("legacy") names. This is what `wit-bindgen` emits before `wasm-tools component new` wraps it.

- D4 keeps its point: typed imports generated from WIT, and capabilities enforced at link time. The imports are not ad hoc.
- A component binary is refused with an error that says to supply the core module.
- The same guest source can be wrapped as a component if Wasmtime arrives.

### 3. Slices

| Id | What | Size | Depends on | Status |
|---|---|---|---|---|
| **SCRIPT-07** | Sandbox core: compile, link, limits, fuel, faults, security suite | L | SCRIPT-05, 21 | todo, **build now** |
| SCRIPT-33 | Guest SDK and Rust guests | L | SCRIPT-07 | todo |
| SCRIPT-34 | Events, log, random numbers, text and lists, client time limit | L | SCRIPT-07 | todo |
| SCRIPT-35 | Wasmtime back end | L | SCRIPT-07 | `blocked: decision (Ollie: the Apache-2.0 WITH LLVM-exception licence)` |
| SCRIPT-36 | Browser, ARM64, benches, soak, release-mode gate | M | SCRIPT-07 | todo |
| SCRIPT-37 | Guest state in saves and rollback | M | SCRIPT-07 | todo |

All are P5. SCRIPT-08 keeps its scope and dependency. SCRIPT-09 now also depends on SCRIPT-33 and SCRIPT-34.

### 4. Crate, layer and features

- New crate `crates/gameplay/euc_script_wasm`: layer 4, peer edge `("euc_script_wasm", "euc_script")`, side `shared`, `ships = true`, `#![forbid(unsafe_code)]`, and the determinism clippy lints at `deny`.
- It is its own crate, not a feature of `euc_script`, so a game without mods never links `wasmi`. No existing crate gains a normal dependency on it.
- Dependencies: `euc_ecs`, `euc_kernel`, `euc_math`, `euc_reflect`, `euc_script`, `ron`, `serde`, `thiserror`, `wasmi`, `wasmparser`. Drop any it does not need.
- **Interpreter trap.** `euc_script`'s default `interpreter` feature is refused in shipped builds, and depending on it normally would turn it on. Set `default-features = false` on `euc_script` in `[workspace.dependencies]`. Add `features = ["interpreter"]` in `euc_script_bindgen`, `euc_script_engine_api` and any workspace fixture that needs it. `euc_script_wasm` takes no features.
- **Shared naming moves to `euc_script::wit`:** `wit_name`, `WIT_PACKAGE`, `CAPABILITY_ATTR`, and `capability_group` with its rule that `ecs-read` takes no `&mut` context. A new `enum CapabilityGroup` has the nine groups, `ALL`, `as_str` and `parse`. Bindgen re-exports its existing public names, so host and bindgen share one rule.

### 5. Loading: checks in this order, all before any guest code runs

1. Size: at most 8 MiB (`MAX_MODULE_BYTES`).
2. `wasmparser::Validator` with exactly: WASM 1.0, saturating float-to-int, sign extension, multi-value, bulk memory and reference types. Everything else is refused, including SIMD, threads, tail calls, 64-bit or multiple memories, exceptions, GC and components.
3. `wasmi::Module::new`, with fuel on, `CompilationMode::Eager`, `EnforcedLimits::strict()`, `allow_start_fn(false)`, recursion depth 1,000 and value stack 1 MiB. Eager matters: lazy mode charges translation to the guest's fuel.
4. Imports: functions only, each resolved as in point 7.
5. Exports: `memory` (32-bit) and `run-system`. `cabi_realloc` is required when a linked function returns text. Extra exports are allowed and ignored. An exported `_initialize` must be `() -> ()`; it runs on the first tick, under fuel.
6. Instantiate with a `StoreLimits` of 1 instance, 1 memory, 1 table, 10,000 table elements and the memory cap.

Wrap steps 2 to 6, and every guest call, in `catch_unwind`. A caught panic drops the instance and disables the module whatever the fault policy says. In a browser a panic still ends the page; the spec says so.

### 6. API (binding)

```rust
pub struct ModManifest {            // RON, deny_unknown_fields, at most 64 KiB
    pub id: String, pub name: String, pub version: String,
    pub api: String,                // "euc:game@0.1"
    pub capabilities: BTreeSet<CapabilityGroup>,
    pub systems: Vec<String>,       // 1 to 16, unique; the index is run-system's `system`
    pub memory_mb: Option<u32>,
    pub deterministic: bool,        // default true; false is refused until SCRIPT-34
}
impl ModManifest { pub fn from_ron(text: &str) -> Result<Self, WasmError>; }

pub struct CapabilityGrant(pub BTreeSet<CapabilityGroup>);

pub struct WasmSettings { /* max_memory_mb, fuel_per_call, trap_limit, trap_window_s, fault_policy */ }
impl WasmSettings { pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self; }

pub struct WasmBindings<C> { /* host functions by group */ }
impl<C: Any> WasmBindings<C> {
    pub fn new(version: ApiVersion) -> Self;
    pub fn add_registry(&mut self, registry: &TypeRegistry, lend: LendContext<C>) -> Result<(), WasmError>;
    pub fn refused(&self) -> &[(String, String)];   // path and reason, in path order
}

pub struct WasmHost<C> { /* one wasmi engine, modules in load order */ }
impl<C: Any> WasmHost<C> {
    /// `spare` stands in for the caller's context while a guest runs (point 8).
    pub fn new(settings: WasmSettings, spare: C) -> Self;
    pub fn load(&mut self, bytes: &[u8], manifest: &ModManifest, grant: &CapabilityGrant,
                bindings: &WasmBindings<C>) -> Result<ScriptModuleId, WasmError>;
    /// Swaps on the next tick with fresh guest memory. An error leaves the old module running.
    pub fn reload(&mut self, id: ScriptModuleId, bytes: &[u8], manifest: &ModManifest,
                  grant: &CapabilityGrant, bindings: &WasmBindings<C>) -> Result<(), WasmError>;
    pub fn unload(&mut self, id: ScriptModuleId) -> Result<(), WasmError>;
    pub fn set_enabled(&mut self, id: ScriptModuleId, enabled: bool) -> Result<(), WasmError>;
    pub fn tick(&mut self, ctx: &mut C, env: &TickEnv<'_>) -> WasmTickReport;
    pub fn modules(&self) -> impl Iterator<Item = &WasmModuleInfo>;
    pub fn stats(&self, id: ScriptModuleId) -> Option<&WasmStats>;
}

pub struct WasmTickReport { pub faults: Vec<(ScriptModuleId, WasmFault)> }

#[non_exhaustive] pub enum WasmFault {
    Trap(String), OutOfFuel, StackOverflow, GuestMemory { what: &'static str },
    HostCall { function: String, message: String }, Panic(String),
}

#[non_exhaustive] pub enum WasmError {   // thiserror
    TooLarge { bytes: usize, max: usize }, Invalid(String), Component, Manifest(String),
    ApiVersion { wanted: ApiVersion, host: ApiVersion },
    UnknownImport { module: String, name: String },
    CapabilityUndeclared { group: CapabilityGroup, function: String },
    CapabilityDenied { group: CapabilityGroup, function: String },
    Signature { name: String, want: String, found: String },
    MissingExport(&'static str), Limit(String), Binding(String),
    UnknownModule(ScriptModuleId), Panicked(String),
}
```

- `WasmModuleInfo` holds id, name, version, api, the linked groups, the content hash if the caller gives one, and `euc_script::ModuleStatus`. `WasmStats` holds ticks, fuel last tick and in total, host calls, memory bytes, faults, last fault, and CPU microseconds from `euc_kernel::Stopwatch`. Time is reported, never acted on.
- Ids start at `1 << 32`, so they never match a `ScriptHost` id.
- No `wasmi` or `wasmparser` type appears in a public signature.
- This replaces the spec sketch's `ScriptHost::load_wasm` and public `WasmModule`. `ScriptHost` has no context type parameter, and a public module could be run on the wrong engine, which panics.

**WIT change.** Bindgen's `mod` world gains `export run-system: func(system: u32, tick: u64, dt: f64);`. `check_wit` learns a world-level function export. The WIT goldens in bindgen and `euc_script_engine_api/api/` are regenerated. The package version stays `0.1.0`, since no guest exists yet.

### 7. Capabilities

- The host links a function only when its group is in **both** the manifest and the grant. Nothing checks permission at call time.
- An import in a group the manifest omits gives `CapabilityUndeclared`. A declared group that was not granted gives `CapabilityDenied`. Anything else, including WASI, is `UnknownImport`. All three name the function.
- Import versions must equal the manifest's `api` as `MAJOR.MINOR.0`, and the bindings' version must support it (`ApiVersion::supports`).
- The spec's per-component grants (`EcsRead(ComponentSetId)`) come with SCRIPT-08's query views. Until then a grant covers a whole group, and the docs say so.

### 8. The host call

- **Lending the world without `unsafe`:** swap the caller's `C` with the spare in the store's data, run, and swap back on every exit, a caught panic included. I measured 38 ns per pair for 1 KiB. Do not use resumable calls for this: they cost about 190 ns each and have had several memory and correctness bugs.
- **ABI:** build flat signatures and memory layouts from `TypeInfo`, by the same rules bindgen uses for WIT.
- **Parameters in this slice:** `bool`, integers, `f32`, `f64`, `Entity`, enums whose variants hold nothing, records and tuples of these, and `Option` of these, up to 16 flat values. **Returns:** the same, or `result<T, string>`. Text and list parameters, variants with payloads and async functions go to `refused()` with a reason.
- **Guest pointers:** check alignment, overflow and bounds against the current memory size on every access, including after `cabi_realloc`, which can grow memory.
- **`cabi_realloc`:** while it runs, any import call traps. Its result is untrusted.
- **NaN:** every float is made canonical in both directions.
- **Errors:** a fallible function's text goes to the guest, cut to 1 KiB at a character boundary. A non-fallible function that cannot be called traps.
- **Fuel:** each host call costs 500 fuel plus 1 per byte of text written, taken before it runs.
- **Code pins:** `WasmBindings` pins each function and lender through `euc_kernel::code_pin`. Its `allow.ron` rows are `pinned`; `pending_max` does not change.

### 9. Limits, time and faults

- **Every module runs on fuel.** Epoch interruption is not used: `wasmi` has none. SCRIPT-34 gives client-only modules a wall-clock limit by running fuel in slices and checking an injected clock between them. Deterministic modules never read a clock.
- `run-system` is called once per system per tick, in manifest order, with fresh fuel. Modules run in load order on the calling thread.
- `memory.grow` past the cap returns -1, as WASM defines. A module whose starting memory exceeds the cap is refused.
- **After any fault the instance is never entered again.** Its other systems are skipped that tick, and a fresh instance starts next tick with empty memory. World writes made before the fault stay.
- **Fault policy (`script.fault_policy`):**
  - `disable_module`: disable at the `trap_limit`-th fault within the window. Earlier faults only restart it.
  - `skip_this_tick`: always restart, never disable.
  - `reload_last_good`: go back once to the last version that completed a clean tick; disable if there is none.
- The trap window is counted in ticks, `round(trap_window_s / dt)`, never in wall time.

### 10. Settings

| Key | Change |
|---|---|
| `script.wasm.max_memory_mb` | `live: true`. The help says a manifest may ask for **less**. More is refused, so a mod cannot raise its own limit. |
| `script.wasm.fuel_per_call` | `live: true`; default 50,000,000 becomes **1,000,000**; minimum 1,000,000 becomes 10,000 |
| `script.wasm.trap_limit`, `script.wasm.trap_window_s` | `live: true` |
| `script.wasm.epoch_ms` | stays not live; comment names SCRIPT-34 |
| `script.wasm.simd` | stays not live; comment says SIMD is refused until SCRIPT-35 |

The fuel default changes because an empty endless loop used 5 million fuel in 7.8 ms here. The old default would hold a tick for about 80 ms; the new one for about 1.6 ms. There are no new keys. The fixed limits in this ruling are constants, because changing them changes results.

### 11. Tests

Test guests are `.wat` text in `euc_script_wasm/tests/guests/`, assembled in process by `wat`. This needs no network, extra compiler target or gate tool. In debug builds `wasmi` runs at about 90 ns per fuel, so tests that burn fuel set a budget of at most 100,000.

**`tests/security.rs`.** Every test also checks that the host returns, a second well-behaved module still runs that tick, and an unrelated component is unchanged.

- Capabilities: `an_ungranted_write_does_not_link`, `an_undeclared_group_does_not_link`, `a_granted_group_links_only_its_own_functions`, `wasi_and_unknown_imports_do_not_link`, `a_wrong_signature_does_not_link`, `a_wrong_api_version_does_not_link`
- Memory: `a_return_pointer_out_of_bounds_traps`, `a_return_pointer_that_wraps_traps`, `a_misaligned_return_pointer_traps`, `a_lying_realloc_traps`, `a_realloc_that_calls_an_import_traps`, `a_realloc_that_grows_memory_is_safe`, `guest_loads_out_of_bounds_trap`
- Exhaustion: `an_endless_loop_runs_out_of_fuel`, `an_endless_loop_in_initialize_runs_out_of_fuel`, `endless_host_calls_run_out_of_fuel`, `deep_recursion_traps`, `a_memory_bomb_stops_at_the_cap`, `a_start_memory_over_the_cap_is_refused`, `bulk_fill_is_charged`, `a_table_bomb_is_refused`, `an_oversized_module_is_refused`
- Bad input: `disallowed_wasm_features_are_refused` (one case per feature), `a_start_function_is_refused`, `a_component_is_refused_by_name`, `bytes_after_a_function_end_are_refused` (the 2.0.6 bug), `made_up_entities_are_harmless`
- Faults: `a_trapped_instance_is_never_reentered`, `the_module_is_disabled_at_the_trap_limit`, `the_trap_window_is_counted_in_ticks`, `skip_this_tick_never_disables`, `reload_last_good_rolls_back_once`, `a_panicking_host_function_restores_the_world_and_disables`

**`tests/fuzz.rs`** (VER-07 harness): `fuzz_decoders`, with targets `manifest`, `module_bytes` (load only) and `module_run` (load, then 3 ticks at 20,000 fuel). It joins `xtask fuzz` with no other change.

**`tests/determinism.rs`**
- `two_hosts_agree_for_10k_ticks`: `World::state_hash` and fuel after every tick. The guest uses float maths, memory, host calls and errors.
- `results_match_the_golden`: pinned hash and total fuel, checked in debug and release.
- `another_module_or_a_reload_elsewhere_changes_nothing`
- `nans_are_canonical_both_ways`
- `wall_time_never_changes_results`

**`euc_script_engine_api/tests/wasm_abi.rs`** (that tool crate takes `euc_script_wasm` as a dev-dependency)
- `signatures_match_wit_parser`: every function's flat signature against `Resolve::wasm_signature`.
- `layouts_match_wit_parser`: size, alignment and offsets against `SizeAlign`.
- `the_dummy_module_links_with_every_grant`: `wit_component::dummy_module` for the `mod` world, with every group granted.
- `the_engine_api_runs_in_a_guest`: wind, clock, health and revive give the same bits as direct calls.

Also cover manifest parsing and refusals, settings, `reload` keeping the old module on error, and the bindgen and `check_wit` change.

### 12. Dependency policy

- **`deny.toml` bans:** `wasmi` only through `euc_script_wasm`; `wasmi_core`, `wasmi_ir` and `wasmi_collections` only through `wasmi` and each other as the tree shows; `wasmparser`, `wat`, `wit-parser` and `wit-component` with the wrappers `cargo tree -i` shows; `wasmtime` with no wrapper and the reason "SCRIPT-35: waits for Ollie's licence decision". Add a `[[bans.features]]` entry for `wasmi`, `exact = true`, with the five features in point 1.
- **`check-server`:** no change. `wasmi` brings no async runtime and nothing on the forbidden list.
- **Upkeep rule (new "Module rules for implementers", 4):** RustSec does not carry `wasmi`'s fixes. Read its changelog at each release. A release that fixes memory safety, validation or translation gets its own bump PR, with the security and determinism suites rerun. A changed golden is a reviewed change.

### 13. Docs in the same PR

- Copy this ruling to `reviews/script07-ruling.md`.
- **AGENTS.md, "Licences", add:** "The WASM sandbox is decided: `wasmi` (MIT OR Apache-2.0), an interpreter, at the exact version pinned in `engine/Cargo.toml`, used only through `euc_script_wasm` with `portable-dispatch` and without SIMD; `wasmparser` checks every module first. RustSec does not list `wasmi`'s fixes, so its changelog is read at each release. `wit-parser`, `wit-component` and `wat` are test-only. Wasmtime is not a dependency: its licence (Apache-2.0 WITH LLVM-exception) needs Ollie's approval (SCRIPT-35). Ruling: reviews/script07-ruling.md." Add `wasmi` to the list of `=` pins.
- **Module spec:** an Implementation status paragraph; "WASM sandbox", the API sketch, `ModManifest`, the CVar default and the open-source table as ruled here; an amendment note on SCRIPT-D4; the budget note from point 1. Say that guest memory is not in saves or rollback until SCRIPT-37, so modules must not run in predicted resimulation. Mark no Open section Decided.
- **Build spec:** the text below; SCRIPT-09's new dependencies; "Where the code stands"; rule 4.
- `progress.md`: scripting's row and crate list. `reflection.md`'s note under REFL-07: guest calls are synchronous, so async functions cannot be linked; a script waits through SCRIPT-34's events.
- No game guide page yet. That comes with the SDK in SCRIPT-33.

### 14. Done when, and what needs a person

From `engine/`:

```bash
cargo test -p euc_script_wasm
cargo test -p euc_script_wasm --release
cargo test -p euc_script -p euc_script_bindgen -p euc_script_engine_api
cargo run -p xtask -- fuzz --crate euc_script_wasm --seconds 60
cargo run -p xtask -- check-deps
cargo run -p xtask -- check-server
cargo run -p xtask -- check-settings
cargo run -p xtask -- check-code-pins
cargo run -p xtask -- check-plan
cargo run -p xtask -- ci          # with cargo-deny
```

**Review:** no `unsafe`; no runtime types in public signatures; every import in point 7 refused at load; the spare swapped back on every path; no clock in any decision; each security test fails when its check is removed.

**A person's check, before `done`:**
1. A security read of the boundary: `abi.rs`, linking, the swap and the fault path. The spec requires this of every change here.
2. `engine/layers.ron` (row and peer edge), the `allow.ron` rows and `deny.toml`. I approve these as ruled here; the reviewer checks that the diff matches.
3. The determinism golden and the regenerated WIT.

**Before any game loads mods from strangers:** SCRIPT-36 done, a week of nightly fuzzing with no open finding, and Ollie's agreement. The external audit stays required before UGC launch (P7).

### 15. Must-nots

- No Wasmtime, no WASI, no `HostCapability::All` for a guest.
- No agent tool that loads modules (SCRIPT-09).
- No guest code run inside `load`.
- No change to graph behaviour in `euc_script`.
- No game content in a test guest.

## Replacement text for SCRIPT-07

> ### SCRIPT-07 WASM sandbox core
>
> | Milestone | Size | Depends on | Status |
> |---|---|---|---|
> | P5 | L | SCRIPT-05, SCRIPT-21 | todo |
>
> **Goal.** `euc_script_wasm` loads a guest built from `euc:game`'s WIT, links only what its manifest asks for and its grant allows, and runs it on the fixed tick under fuel and memory limits. A hostile guest cannot harm the host, and the same guest gives the same results on every run. Ruling: `reviews/script07-ruling.md`; its points 1, 2 and 4 to 13 are the design, API, tests and docs.
>
> **Read first.** That ruling; module spec "WASM sandbox" and invariants 1 to 3; SCRIPT-18, SCRIPT-21 and SCRIPT-32a; `euc_script/src/reflected.rs`, `euc_script_bindgen/src/wit.rs`, `euc_reflect/src/call.rs`, `euc_verify_harness/src/fuzz.rs`.
>
> **Tests.** Ruling point 11. **Done when.** Ruling point 14. **Review.** Ruling points 14 and 15.

## Follow-ups to file in the same PR

- **SCRIPT-33 Guest SDK** (P5, L, SCRIPT-07). `euc_mod_sdk` over `wit-bindgen` (allowed licences; exact version decided there), a template mod, a guide page, and a Rust guest fixture built offline from the workspace lock. Gate: that guest runs in the host, in debug and release.
- **SCRIPT-34 Events, log, random and client time limit** (P5, L, SCRIPT-07). An `on-event` export, event emission, a `log` function with a rate limit, a host-seeded random stream per module, text and list parameters with size caps, and `deterministic: false` modules under `script.wasm.epoch_ms`. Gate: the security suite extended to each.
- **SCRIPT-35 Wasmtime back end** (P5, L, SCRIPT-07, `blocked: decision`). An optional desktop and server back end on the current LTS line (48 today) with async, Winch, GC, WASI and the pooling allocator off, NaN canonicalisation on, and the same security suite. **`wasmi` stays the reference.** Fuel totals may differ between runtimes, so a session's peers must use one runtime for any deterministic module. Gate: the compute and host-call budgets.
- **SCRIPT-36 Browser, ARM64, benches and soak** (P5, M, SCRIPT-07). `euc_script` does not compile for wasm32 today, because `plugin.rs` needs `DynLib`: gate the plugin loader out there. Then run the determinism golden in `xtask wasm-test` and on ARM64; add `bench_host_call`, `bench_instantiate` and `bench_wasm_vs_native`; run the 50-module soak; run the security suite in release in the gate, then decide `auto-dispatch`. Person check: an ARM64 run, if no ARM64 runner exists.
- **SCRIPT-37 Guest state in saves and rollback** (P5, M, SCRIPT-07). Guest memory lives outside the ECS, so saves and rollback miss it. Snapshot and restore it, or define a stateless mode. Gate: a rollback and replay of 1,000 ticks gives the same hash.

SCRIPT-08 can probably be all safe Rust, since `wasmi` lends guest memory as ordinary slices. Its "`unsafe` boundary" wording becomes "guest-memory boundary".

## For Ollie

**One question, not urgent. SCRIPT-07 and every follow-up except SCRIPT-35 go ahead without it.**

> May the engine use crates licensed **Apache-2.0 WITH LLVM-exception**, for Wasmtime and its Cranelift compiler only?

- **What it is:** the Apache-2.0 licence we already accept, plus an exception that only gives extra permission. It drops some notice duties for compiled code and eases mixing with GPLv2. I see no new duty in it, but it is not on our list, so it is your decision.
- **What it buys:** in my rough tests, scripts ran about 7 to 29 times faster than the build I chose, and host calls about 10 times faster. Without it, mods suit light logic only.
- **What it costs:** about 95 more crates, a compiler inside the game, and frequent security updates. It had 71 published advisories in 2026.
- **My recommendation:** yes, for desktop and servers, once a real mod needs the speed. If you say no, we keep `wasmi` and I will propose a lower compute budget.

No payment or outside account is needed for any of this.

## Sources

- crates.io API for versions, dates, yanks and licences; crate sources of `wasmi` 2.0.6 and `wasmtime` 52.0.1; the RustSec advisory database, cloned today
- [wasmi changelog](https://github.com/wasmi-labs/wasmi/blob/main/CHANGELOG.md)
- [Wasmtime release process](https://docs.wasmtime.dev/stability-release.html): LTS every twelfth version, supported 24 months
- [Bytecode Alliance on the April 2026 advisories](https://bytecodealliance.org/articles/wasmtime-security-advisories)
- [The Hacker News on the October 2026 Cranelift flaws](https://thehackernews.com/2026/10/two-critical-wasmtime-flaws-could-let.html)
