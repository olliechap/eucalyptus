# Build system (`euc_build`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | build-ops |
| Layer | L5 Product and services |
| Crate(s) | `euc_build` (policy, profiles, layer map, CI graph, codegen driver), `xtask` (workspace-root binary, thin CLI over `euc_build`) |
| Depends on | None at runtime. The `tools` feature shells out to [asset-pipeline](../assets/asset-pipeline.md) (`xtask cook`) and [verification](../ai-tooling/verification.md) (gate runner). It reads [reflection](../core/reflection.md) schema files. No Cargo edge to L6. |
| Used by | [packaging-deployment](packaging-deployment.md) (`euc_package` depends on `euc_build` under `tools`, a same-layer peer edge at L5, for the shipping feature rule, PKG-29), [engine-mcp](../ai-tooling/engine-mcp.md) (its `euc_knowledge` catalogue reads the layer map and schema files), [agent-orchestration](../ai-tooling/agent-orchestration.md), collaboration (studio), [scripting](../gameplay/scripting.md), [asset-pipeline](../assets/asset-pipeline.md), every crate (workspace policy and CI) |
| Phase first needed | P1 (v1), v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done (edition 2024, BUILD-06).** Every workspace crate builds on edition 2024 with no behaviour change. `cargo fix --edition` made the mechanical changes (RPIT `use<..>` bounds where a return captured too much, a reference pattern, and `#[unsafe(no_mangle)]` in `export_plugin!`); `gen` became `generation`. Rust 2024 makes `std::env::set_var` unsafe, because a write while another thread reads the environment (C `getenv` included) is undefined behaviour. No engine library code or test writes the environment (batch 15 done sweep, `reviews/done-sweep/batch15-ruling-b.md` B3.1): the RHI's lavapipe fallback, which wrote `VK_DRIVER_FILES` after the Vulkan loader had started, is gone (the loader finds an installed lavapipe like any other driver; on a host where it does not, the variable is set in the shell); `euc_client::content_source_from` takes a lookup and `euc_verify_harness::run_test_logged` a log path, so their tests pass the values in. `euc_platform::env::set_startup_var` stays for a program's `main`, as an `unsafe fn` whose `# Safety` says it runs before any thread or driver starts; nothing in the engine calls it. The ten tail-expression drop-order changes the migration lint listed were read: each only drops a temporary lock guard or iterator before a local, none in a place where a guard must outlive one, and the kernel test that worked around the old order now returns the lock's value directly. `rustfmt.toml` keeps the 2021 format style. The CI clippy step first allowed `collapsible_if` so the style change did not ride on the edition move; those sites are let chains now, and clippy denies every warning.

**Done.** The Cargo workspace, `xtask check-deps` (layers and peers from `engine/layers.ron`, the one layer map the plan validator reads too, protected for the architect; BUILD-05, done; every dependency form but dev, from `cargo metadata`), `engine/deny.toml`, and `.github/workflows/engine.yml` (fmt, clippy, tests, layer check, `cargo deny` for licences, sources and bans), which runs only from "Run workflow": the account has no Actions minutes, so `cargo run -p xtask -- ci` on a local machine is the check before a merge. `euc_build` only names the required checks and policy files.

**Done (crate sides and the server check).** Every workspace crate declares `[package.metadata.euc]` `side` (`shared`, `server`, `client`, `tool` or `service`) and `ships`. `check-deps` also fails a crate with no side or a bad value, a `shared` or `server` crate that depends on a `client`, `tool` or `service` crate, a `service` crate that depends on anything but `shared` and `service` crates or ships, and any other crate that depends on a `service` crate, dev dependencies included (ONLN-02). A `server` crate is never in a client: `check-deps` fails a `client` or `shared` crate's normal dependency on a `server` crate, and a `client` crate that reaches one through `tool` crates, printing the path; dev and build dependencies pass (BUILD-28, done). `xtask check-server` (also in `xtask ci`) reads `cargo metadata` once, resolves features the way Cargo does (a shared crate as a server links it, a server crate from its defaults; optional, weak and implicit features; dev and build edges skipped; every target) and fails a shared or server crate whose normal closure reaches `winit`, `wgpu`, `cpal`, `gilrs`, `egui` or a client, tool or service crate, printing the path. It also fails a shared, server or client crate (client and server from their defaults) whose normal closure reaches an async runtime (`NO_ASYNC_RUNTIME`: `tokio`, `async-std`, `smol`, `async-executor`, `async-io`, `zruntime`; KERNEL-D8; a client may reach `async-executor` and `async-io` through `accesskit_unix` only, `RUNTIME_EXCEPTIONS`, UI-28), skipping edges only WebAssembly targets ask for (`target_arch` wasm32/wasm64, `target_family = "wasm"`, `target_os = "emscripten"`, alone or as a direct term of `all`) (ONLN-01). `xtask proto [--check]` generates `euc_online`'s protobuf code (ONLN-01); `proto --check` is a pre-merge step. `xtask check-test-hooks` (a pre-merge step, MCP-23) reads the normal feature trees (`cargo tree -e no-dev`) of the crates whose binaries host sessions (`euc_engine_mcp`, `euc_verify_bots`, `euc_verify`) and fails on a `test-hooks` or `test-faults` feature anywhere in them, `euc_platform`'s `test-net` or `test-crash-gate` (PLAT-02), or `tools` for `euc_transport`, `euc_replication`, `euc_physics`, `euc_ecs` or `euc_kernel` under `net-soak`; before the tests, `xtask ci` builds `eucalyptus-session`, which `net-soak`'s process tests start.

**Done (determinism lints).** `engine/clippy.toml` disallows `Instant::now`, `SystemTime::now` and `rand::thread_rng` (methods) and `HashMap`, `HashSet` and `RandomState` (types), each with a reason. Every `shared` crate sets `disallowed_methods` and `disallowed_types` to `deny` in its own `[lints.clippy]`, so they fail without `-D warnings`; client and tool crates, and the shared crates that own real time (kernel, platform, diagnostics, transport), set them to `allow` there with a comment, and `euc_io` allows only the clock (IO deadlines run on wall time). The levels live in each crate's manifest rather than `[workspace.lints]` because Cargo cannot combine inherited workspace lints with the per-crate `unsafe_code` levels. Profiling clock reads go through `euc_kernel::Stopwatch`; the remaining wall-clock reads (audit and provenance dates, cache file times, a refused-in-deterministic-mode path budget, perf tests) carry a local `#[allow]` with the reason. `xtask/tests/determinism_lints.rs` checks that a fixture crate reading the clock fails clippy.

**Done (CI graph as data, BUILD-08).** `cargo run -p xtask -- ci` reads its steps from `engine/ci/pre-merge.ron` (`CiPipeline`: an id and named steps, each a `CiStep` of `Cargo`, `Xtask`, `Verify` or `Package` arguments) and runs them in order through `euc_build::run_pipeline`, which stops at the first failure and records every step as passed, failed, skipped or not run in a `CiReport`, written as JSON to `engine/target/ci/report.json`. The steps are the same as before: fmt, clippy, tests, the determinism double run, the layer, server, settings and build plan checks, and `cargo deny check advisories licenses sources bans`, which needs cargo-deny (`requires: Some("deny")`). The advisories check fetches the RustSec database, so it needs network access; reviewed ignores live in `engine/deny.toml` with their approver and a review-by date. `Verify` execs `euc-verify` and `Package` execs `xtask package`, so neither links its crate; both stop after `build.pre_merge_timeout_min`. `ci --affected [--base <ref>]` (default `origin/main`) runs the tests step only for the crates a change reaches (BUILD-51): the changed and untracked paths since the merge base, matched to workspace members by folder and to the crates whose sources name them, every member built on one of those (normal, build and target dependencies), and every member whose dev-dependencies use one. Those edges, and the side check's, come from one manifest reader (`xtask/src/manifest.rs`) that takes every form Cargo reads for a dependency (an entry, dotted keys, a table of its own, a `package` rename) and is tested against `cargo metadata` for every workspace manifest (BUILD-21, done). A changed toolchain, Cargo config or workspace profile tests everything; a changed `[workspace.dependencies]` entry or locked package reaches the crates that take it. `build.affected_tests` off makes `--affected` test everything. `.github/workflows/engine.yml` still lists its own steps: CI config is a protected area, so moving it to `xtask ci` waits for its owners.

**Done (one CI source, protected-file review).** The roughly 180 `collapsible_if` sites edition 2024 flagged are `if let` chains now, so `engine/ci/pre-merge.ron`, `gate.clippy` and the workflow run the same clippy with every warning denied. `.github/workflows/engine.yml` runs `cargo run -p xtask -- ci`, so it checks what a local run checks, and `engine/ci` is a protected area (owner qa-lead).

**Done (nightly pipeline, protected-file review).** `engine/ci/nightly.ron` (`euc_build::NIGHTLY`) runs every gate with the Nightly trigger through `euc-verify`, `gate.perf` and `gate.import_robustness` among them. Since VER-48 the long gates have steps and limits of their own (`gate.fuzz` 210 minutes, `gate.mutation` 240, `gate.cargo_fuzz` 90: each gate's `timeout_s` plus a 30-minute build margin), and "nightly gates" runs the rest with `run --trigger nightly --all --except <id>...` under 570 minutes, the sum of their `timeout_s` plus the margin, so a gate that runs long no longer cuts off the gates after it. `xtask check-plan` reads both pipelines and every gate file and fails on a `run --all` or `run --only` step whose limit is below its gates' `timeout_s` plus `euc_build::GATE_STEP_MARGIN_MIN`; a step that selects by change is not checked. A failing step still stops the steps after it, as in every pipeline. Actions is off, so a person or a scheduled agent runs it with `cargo run -p xtask -- ci --pipeline ci/nightly.ron`; nothing runs it on a schedule yet. A run of any pipeline but the default (`euc_build::PRE_MERGE_ID`, `ci.pre-merge`) ends `ci ok (pipeline <id>)`, with any skipped steps in the same parenthesis after it (`ci ok (pipeline ci.nightly; skipped: ...)`), so a log says which pipeline passed; the default's line is unchanged (BUILD-27, done). After the gates it runs `xtask determinism-net` (VER-14), the starter check (MCP-21) and `xtask web-3d`, the 3D fixture on WebGPU in headless Chromium with a 20-minute limit; like `web`, `web-3d` fails when the browser's tools are missing unless `--allow-missing chromium` (VER-32).

**Done (build profiles, BUILD-07).** `engine/ci/profiles.ron` names four profiles (`dev`, `headless`, `client-ship`, `server-ship`), each a side, whether it ships, its default crates and features, and opt level, LTO, codegen units, debug info and strip. `euc_build::BuildProfile` loads them and refuses a shipping profile that turns on an `editor` or `tools` feature; `BuildProfile::plan` turns one into a single Cargo invocation, the codegen options as `--config profile.<dev|release>.*` overrides so the manifest carries no profile tables. `cargo run -p xtask -- build --profile <name> [-p <crate>] [--dry-run] [--time]` runs it; for a shipping profile it first resolves each crate's closure from `cargo metadata` (the server check's feature resolution) and refuses a `server-ship` build that links a `client` or `tool` crate, and any shipping build that links a `service` crate. It then reads the resolved feature graph of every crate it builds, together (`cargo tree -e normal,features`, with the profile's features and target) and refuses a dev-only feature (`DEV_ONLY_FEATURES`: `editor`, `tools`, `leak-sampling`, `fuzzing`) of any workspace or `euc_*` crate anywhere in it, whatever its source, naming each feature and the crate or crate feature that turned it on, so a game crate passed with `-p` that depends on `euc_diagnostics` with `tools`, `euc_memory` with `leak-sampling` or `euc_transport` with `tools` is refused (BUILD-16). `xtask ci` also builds `euc_memory`'s library without `leak-sampling`, which its own tests turn on, and tests `euc_transport` without the `tools` feature the workspace build turns on. `build.jobs` sets `-j` (0: Cargo's default, or the cores minus 2 when `CI` is set) and `build.sccache` sets `RUSTC_WRAPPER=sccache` when `sccache` is on `PATH`. `--time` builds clean and again after touching one source file and writes both wall times to `target/build-times/<profile>.json`; no baseline is committed yet, since `verify/baselines` takes the reference machine's numbers in a commit a person approves. The editor, console and cook-worker profiles come with their crates.

**Done (hot builds and codegen hooks, BUILD-09, done).** `cargo run -p xtask -- hot-build -p <plugin> [--with <crate>]...` builds a plugin crate (a `cdylib` or `dylib` library calling `euc_script::export_plugin!`) in the dev profile, with the crates named by `--with` in the same Cargo command so they share one build of every dependency, and with sccache when `build.sccache` is on and it is installed. It copies the library to `target/hot/<plugin>/` under a name of its own per build (a loader can hand back a library it already mapped for the same path), keeps the newest four, reads the `PluginHeader` back out of the bytes (`euc_build::hot::find_plugin_header`) and writes `report.json` with the copy's path, the ABI version, the build fingerprint as hex and the build time. On the script fixture the fingerprint equals the one `euc_script`'s build script wrote, and a body-only rebuild took 452 ms here (recorded, not a gate; `bench_hot_build` is not written). `xtask check-hot-reload [-p <crate>]...` lints the named crates, or every plugin crate in the workspace, for `static` items (`static mut` and `lazy_static!` included), thread-locals and `&'static` borrows of anything but `str` (`GamePlugin::name` returns one and the host copies it), skipping comments and literals; it is not a pre-merge step yet. `xtask codegen` runs `euc_build::codegen::CODEGEN_STEPS` in order (reflection schema export, cvar export, script bindgen), each by exec of its tool's binary target, and writes `target/codegen/stamp.json` when all of them ran; `xtask schema` runs only the first. None of the tools exists yet, so each step fails with the tool, its crate and the spec that owns it. Since SCRIPT-22 script bindgen's tool exists; since REFL-23 the schema and cvar steps run first again, with their tools in `euc_script_engine_api` (`euc-schema`, `euc-cvar-export`), so `xtask codegen` runs all three and `xtask schema` writes `target/codegen/schema/`.

**Done (games in their own repositories, BUILD-15, done).** [`docs/games.md`](../../../games.md) says how a game in its own repository depends on the engine: a git `rev` pin in its `[workspace.dependencies]`, the toolchain file, `git-fetch-with-cli` and a git credential while the repository is private (temporary steps), the system packages, and where a game records the engine changes it needs. `engine/Cargo.toml`'s `[workspace.package]` declares `rust-version = "1.99"` and every member inherits it, so an older toolchain fails with a message that names the version.

**Done (the committed lock, BUILD-17, done).** `engine/Cargo.lock` is committed (`engine/.gitignore` no longer ignores it; `engine/fuzz/.gitignore` still keeps the fuzz workspace's out), generated by a fresh `cargo generate-lockfile` with no `--precise` pins. `cargo run -p xtask -- check-lockfile` is the first step of `engine/ci/pre-merge.ron`. Run from `engine/`, it fails when git does not track `Cargo.lock`, when the working tree's lock differs from the staged or committed one (`cargo run -p xtask` rewrites a stale lock before `ci` starts, so this is what catches it), or when `cargo metadata --locked` refuses it, and each failure says to commit the lock Cargo writes with the manifest edit that caused it. Outside a git checkout it skips the git checks and says so. `CONTRIBUTING.md` has the lock rules, and a new game made by `games_create` starts from the lock at its engine commit ([docs/games.md](../../../games.md)).

**Done (a missing tool fails ci, BUILD-19, done).** `xtask ci` fails a step whose `requires` tool is missing, unless the run passes `--allow-missing <tool>` (repeatable, or comma-separated), which skips the step instead; that is also the opt-out for a machine that cannot reach the advisory database. cargo-deny older than 0.20, the schema `deny.toml` is written against, counts as missing (`euc_build::tool_floor` and `tool_missing` read `cargo deny --version`). A skipped step is `skipped` in `target/ci/report.json` with its reason, and the last line names every skipped step (`CiReport::ok_line`), as in `ci ok (skipped: cargo deny, not installed)`. `CONTRIBUTING.md` lists `cargo install cargo-deny --locked --version 0.20.2` as a setup step. `.github/workflows/engine.yml` pins cargo-deny 0.20.2 (`euc_build::RECOMMENDED_DENY`). A passed `review by` date in a `deny.toml` ignore is not checked yet. Tests: `euc_build`'s `cargo_deny_below_0_20_counts_as_missing` and `the_ok_line_names_every_skipped_step`.

**Done (determinism lints' gaps closed, BUILD-22, done).** `clippy.toml` also denies `Instant::elapsed`, `SystemTime::elapsed`, `getrandom::fill`, `u32` and `u64`, and `rand::rng` and `rand::random`; every existing use has a local allow with its reason. `euc_kernel`, `euc_platform`, `euc_diagnostics` and `euc_transport` deny `disallowed_types` (the transport's keyed hash is one allowed alias), and `xtask check-deps` fails a shared or server crate that does not deny both lints, outside `euc_io` and those four for methods and proc-macro crates.

**Done (changed manifests reach the cross-check, BUILD-23, done).** A changed manifest always reaches the manifest cross-check under `--affected`, and the cross-check runs offline.

**Done (peers on one layer, BUILD-25, done).** A peer edge in the layer map joins two crates on one layer; a peer across layers is refused by every reader.

**Done (no game content, checked by structure, BUILD-26, done).** `xtask check-deps` runs a content check over the repository's tracked and untracked files. It refuses any package in the repository (every `Cargo.toml` with a package table, read with a TOML parser) whose name is not `euc_*`, outside `fixtures/` folders and the manifest paths `NOT_ENGINE_CRATES` lists with a reason (the workspace's `xtask`; a stale entry fails); a manifest that does not parse or a package table with no name; an explicit member of `engine/Cargo.toml` whose manifest is not in the worktree ("deleted"), or one in both `members` and `exclude` (BUILD-38, done); any path under `engine/games/`, `games/` or `docs/game/` and any `game.ron`; a file under `engine/content/` that `engine/content/manifest.ron` does not list with its origin, and an entry that matches nothing; and an image, audio, font, model or archive file outside `engine/content/` and `engine/licence_texts/` that no entry of `engine/asset-allowlist.ron` covers with a reason. It holds no titles: each game keeps its own denylist.

**Done (debug-sensitive crates tested with debug info on, BUILD-20, done).** `xtask ci`'s `test with debug info` step (`xtask debug-test`) runs `cargo test` for `euc_package`, `euc_diagnostics`, `euc_platform`, `euc_telemetry` and `euc_anticheat_integrity` with no `CARGO_PROFILE_*` override, in `<target>/ci-debug`, which it deletes on success and on failure. The ci report's `debug` line states the main run's setting (`debug: CARGO_PROFILE_DEV_DEBUG=<v> CARGO_PROFILE_TEST_DEBUG=<v>`, or `debug: profile defaults`).

**Done (shipping builds remap the machine's folders, PKG-15, done).** A shipping profile's plan remaps the home, rustup, Cargo, workspace and set target folders, least specific first. rustc gets `--remap-path-prefix` in `CARGO_ENCODED_RUSTFLAGS`. C and C++ build scripts get `-ffile-prefix-map` in `CFLAGS` and `CXXFLAGS` (`CC_SHELL_ESCAPED_FLAGS=1`). An MSVC target's C and C++ code is built with `clang-cl` (`CC` and `CXX`, `euc_build::MSVC_C_COMPILER`), since `cl.exe` has no documented prefix map: it gets the same mappings as `/clang:-ffile-prefix-map`, and `/clang:-gno-codeview-command-line` keeps the compiler's command line out of CodeView (PKG-23, done). `CMAKE_GENERATOR` is `Ninja` (`euc_build::MSVC_CMAKE_GENERATOR`), because the `cmake` crate hands CMake that compiler on a Windows host only under Ninja, so libopus and SDL3 build with it too. A Windows shipping build needs `clang-cl` and Ninja on `PATH`; the Windows run is VER-23's. `xtask build` reads the folders from the environment (`BuildHost::paths`). Packaging refuses a binary that still holds one.

**Done (a game built for the browser, BUILD-30, done).** `cargo run -p xtask -- web --manifest-path <game>/Cargo.toml --out <dir>` builds a game's binary (the only one, the one named like the package, or `--bin`) for `wasm32-unknown-unknown` in release, binds it with `wasm-bindgen --target web` after checking the installed CLI matches the `wasm-bindgen` the game's `Cargo.lock` (else the engine's) pins, and writes `index.html` (a full-page `<canvas id="euc-canvas">`, a loading line, the module import, nothing from outside the folder), `game.js`, `game_bg.wasm` and, with `--content`, the cooked `content.mpak`, then prints their sizes. `--serve [port]` (default 8000) serves the folder on `127.0.0.1` only, with `application/wasm` for the module and no path outside the folder. xtask never installs `wasm-bindgen-cli`; a missing or mismatched one fails with the install line.

**Done (browser builds link no TLS and no async runtime, BUILD-31, done).** `xtask check-server` (the ci "server check" step) also resolves the workspace for `wasm32-unknown-unknown` (`cargo metadata --filter-platform`, with each dependency declaration's `cfg` evaluated against `rustc --print cfg` for that target, as Cargo does) and fails a browser build (`WEB_BUILDS`: the client with no default features, and with `world` and `online`) whose tree reaches `rustls`, `rustls-platform-verifier` or `webpki-root-certs` (the page does TLS for `fetch` and WebTransport; `ring` stays allowed for the transport's AEAD) or an async runtime in `NO_ASYNC_RUNTIME`, with the path; on wasm32 the edges only WebAssembly asks for are followed. `xtask web` refuses, before it builds, a game whose wasm32 tree links TLS, naming the paths and `euc_client`'s default `https` feature. Whether `wasm-bindgen-futures`, which the browser builds link through winit, wgpu and cpal, counts as an async runtime is a person's check.

**Done (ci runs the wasm-only tests, BUILD-33, done).** `cargo run -p xtask -- wasm-test` (the ci "wasm tests" step) runs `euc_kernel`'s and `euc_memory`'s library tests on `wasm32-unknown-unknown` in node through the `wasm-bindgen-test-runner` of the pinned wasm-bindgen (`CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER`). The runner runs only `#[wasm_bindgen_test]` functions (`wasm-bindgen-test` 0.3.80, a wasm32-only dev-dependency), so the browser-only tests carry that attribute and the tests that run on both carry it under `cfg_attr`. The step fails when a test fails, when a binary runs no tests, or when a test in `wasm_test::REQUIRED` (KERN-32's two, MEM-18's five) did not run and pass. A missing node, wasm32 target or runner fails it unless `--allow-missing wasm-test`. The ci step "clippy browser crates wasm32" runs clippy with `--all-targets` on wasm32 over the crates the 2D client links, except the five whose dev-dependencies do not build for wasm32 (Opus through cmake, getrandom 0.2 without `js`): `euc_client`, `euc_audio`, `euc_audio_codec`, `euc_asset_pipeline` and `euc_telemetry`, whose libraries "clippy 2d client wasm32" checks.

**Done (ci needs the Vulkan validation layer, BUILD-40, done).** Where `xtask ci` sets `EUC_REQUIRE_GPU=1` because a Vulkan driver is installed, it also needs the Khronos validation layer: it looks for a manifest declaring `VK_LAYER_KHRONOS_validation` where the Linux loader lists explicit layers (BUILD-40 searched `VK_ADD_LAYER_PATH`, then `VK_LAYER_PATH` in place of `$XDG_DATA_HOME` or `~/.local/share`, `/usr/local/share`, `/usr/share` and `/etc`; RHI-40 corrected this to the loader's own order, below), prints "the Khronos validation layer is installed (…), so Vulkan tests run with it on", and otherwise fails before the first step naming `vulkan-validationlayers`, unless `--allow-missing vk-validation`, which `CiReport::skipped_checks` carries to the last line (`ci ok (skipped: Vulkan validation layer, not installed (--allow-missing vk-validation))`). A host with no driver needs no layer (a caller's own `EUC_REQUIRE_GPU=1` needed none until BUILD-44). `CONTRIBUTING.md`'s Linux packages include `vulkan-validationlayers`. Tests: xtask's `a_driver_needs_the_validation_layer_unless_allowed` and `the_layer_is_found_by_its_manifest_name`, euc_build's skipped-step test.

**Done (the layer is checked wherever GPU tests are required, and an old layer makes tests serial; BUILD-44 and RHI-40, done).** `gpu::validation` now requires the validation layer wherever GPU tests must run on a Vulkan driver, whether `xtask ci` or the caller set `EUC_REQUIRE_GPU=1` (BUILD-44); a caller's `EUC_REQUIRE_GPU=0` requires nothing. `validation_layer()` returns the manifest the loader would use, with its `api_version` and `library_path` (`Layer`, `LayerVersion`). `layer_search_dirs` lists the folders in the Linux loader's order: `VK_ADD_LAYER_PATH`; then `VK_LAYER_PATH` in place of the defaults, or else `$XDG_CONFIG_HOME` (else `~/.config`), `$XDG_CONFIG_DIRS` (else `/etc/xdg`), `/etc`, `$XDG_DATA_HOME` (else `~/.local/share`) and `$XDG_DATA_DIRS` (else `/usr/local/share:/usr/share`), each with `vulkan/explicit_layer.d`; the first manifest naming the layer wins, as in the loader, so a 1.4.304 manifest in `/etc` beside Ubuntu's 1.3.275 in `/usr/share` runs tests in parallel, and the reverse runs them serial (the #1070 review's C1). The `ci:` line names the manifest and its library: an absolute `library_path` as written, a relative one beside the manifest, and a bare name marked as resolved by the system library search (C2). A layer at `VALIDATION_LAYER_THREAD_SAFE` (1.4.304) or later gives `Validation::On(path, version)` and tests run in parallel. An older layer, or one whose version does not parse, gives `Validation::OnSerial`. Before 1.4.304 the layer keeps every instance's and device's data in one unlocked map, so one test creating or dropping a device crashes other tests' Vulkan calls (Vulkan-ValidationLayers#4391; `ci-logs/p4m/rhi40/findings.md`). With `OnSerial`, ci sets `RUST_TEST_THREADS=1` on every step it spawns, `--resume` included, records `CiReport::tests_serial`, and ends `ci ok (tests serial: validation layer 1.3.275 < 1.4.304)`. Nothing is skipped and the layer stays on. Tests: xtask's `layer_versions_parse`, `an_old_layer_makes_tests_serial`, `layers_are_searched_in_the_loaders_order`, `the_first_manifest_in_the_loaders_order_decides_the_mode` (both layouts), `the_library_is_named_as_the_loader_would_open_it`, `a_driver_needs_the_validation_layer_unless_allowed` (the caller-set cases) and `the_layer_is_found_by_its_manifest_name` (the version from either manifest form), and euc_build's ok-line test. Ruling: `reviews/rhi40-fix-ruling.md`.

**Built (several test programs at once, BUILD-51, review).** `xtask ci --test-jobs <N>` runs the main test step's programs N at a time (`xtask test-jobs`), with the programs, folders, arguments and environment cargo itself would use, then the doc tests through cargo. It fails when the programs are not exactly the ones cargo built. Without the flag the step is plain `cargo test`. The last line says `test programs at once: N`.

**Built (physics tests that run faster in debug, BUILD-52, review).** `[profile.dev.package]` in `engine/Cargo.toml` optimises `euc_physics`, `euc_vehicles`, `rapier3d` and `parry3d` at level 2 in debug builds, with debug assertions and overflow checks on. The pursuit tests take about a fifteenth of the time; a build after a change to `euc_physics` takes about 2 CPU minutes more. `euc_nav` and `euc_population` are optimised in the same way (BUILD-54, review): the traffic tests take about a fifth of the time.

**Done (test-only features never ship, BUILD-24, done).** One rule says which features exist only for tests: `euc_build::is_test_only_feature`, a name starting `test-` or one of `euc_ecs`'s two determinism fixtures; `xtask check-test-hooks` and every shipping check read it, the server image's feature proof included (PKG-29). `euc_build::check_shipped_features` applies the shipping rule to any build: from `cargo tree`'s per-package feature listing it refuses a dev-only or test-only feature on any crate listed with a path or named `euc_*`, and names what turned each on (a crate, a crate's own feature such as a game's `default`, or the build's `--features`) from the inverted feature graph. `xtask build --profile <shipping>` uses it (so a feature a game's own features turn on is caught too, which the BUILD-16 graph missed); `cargo run -p xtask -- check-ship-features --manifest-path <game>/Cargo.toml -p <crate>` runs it on a game's own workspace, on every target by default; `xtask package --game` runs it before the packer, and `euc-package package` run directly runs it on the build it is about to make (PKG-29).

**Done (warm snapshots and the sccache switch, BUILD-10, done).** `cargo run -p xtask -- cache snapshot|restore|prune|status|env` (`xtask/src/cache.rs`). A snapshot is the target folder, less outputs and scratch (`tmp`, `ci`, `hot`, `package`, uplifted copies, incremental state), saved in a per-machine cache folder (`EUC_CACHE_DIR`, else the user cache folder + `eucalyptus`) as zstd frames of at most 128 KiB through `euc_compress`, in a pack per thread, with an index of every file's path, mode, time, size and XXH64 checksum, checked on restore. Its key is a blake3 hash over the format version, `Cargo.lock`, `rustc -vV`, `cargo -V`, every toolchain file and Cargo config Cargo reads (named by their path in the checkout, so worktrees share a key), `CARGO_HOME`, and the environment that changes outputs (`RUSTFLAGS`, `CARGO_INCREMENTAL`, `CARGO_PROFILE_*`, `CARGO_BUILD_*`, `CARGO_TARGET_*` but the folder, `CC`, `CFLAGS`, `CMAKE_*` and the like; not `RUSTC_WRAPPER`); profiles, features and triples are units of their own inside the snapshot. A miss names the key lines that differ from the most recently used snapshot. Third-party units (the lock fixes their sources by checksum or commit) always come back with their own times. Workspace (path) units are judged by file times and carry their folder's paths, so they come back only into the same folder with the same source tree (every file git lists, by content), and only those Cargo would have judged fresh at snapshot time (every input older than the unit's start) whose inputs are all files of the tree or under the target, `CARGO_HOME` and the sysroot; they get the restore time. Restore writes a sibling folder and renames it into place, holds a shared lock on the snapshot that prune and a replacing snapshot respect, and writes the NETC-27 checkout marker; snapshot refuses a target another checkout marked. `build.snapshot_keep` (3) and `build.snapshot_max_gib` (20) bound the cache, least recently used first. `cache env` prints the lines that put sccache in front of rustc with its cache in the cache folder, sized by `build.sccache_max_gib`, or says how to install it; `xtask ci` needs neither. Tests run real Cargo builds of a fixture with a git dependency: an edited or moved checkout rebuilds its crate and never runs the old one. A cache shared across machines is BUILD-35.

**Done (every crate tested without its default features, BUILD-34, done).** `xtask ci`'s `test without default features` step (`xtask test-no-default`) finds every workspace crate with a non-empty `default` list from `cargo metadata` and runs `cargo test -p <crate> --no-default-features` for each, one invocation per crate so one crate's dev-dependencies cannot turn another's defaults back on; crates named by `--build-only` (`euc_audio`, whose stream soak already runs in `test`) are only built. It replaces APIPE-41's `test no import` and `test harness without fixtures`. `xtask check-feature-tests` (a pre-merge step, BUILD-37, done) fails when a `[[test]]` target with `required-features` is run by no `cargo test` step of `ci/pre-merge.ron`, with each step's features resolved as cargo's resolver 2 unifies them (defaults, `--features`, and what the members it builds ask of each other; dev-dependencies only for selected packages, no build-dependencies, platform-specific dependencies only for cfgs that hold on every ci host); bins and examples are not counted. It fails closed: a step with an argument it does not model (`--no-run`, `--exclude`, `--`, `--target`, `--manifest-path`, `=` forms and others) counts for nothing and is named, and its other gaps (bare `--features` with several `-p`, Xtask steps) err toward failing. A crate whose trimmed build is unsupported goes in `ALLOWED` in `xtask/src/no_default.rs` with its reason (none today); an entry whose crate passes or no longer has defaults fails the check.

**Done (every commit on main accounted for, BUILD-32, done).** `xtask check-provenance`, the ci `provenance check` step, reads `origin/main`'s first-parent history after the base in `reviews/direct-commits.ron`: each commit is a pull request's merge or squash, a done-sweep marking commit that changes only `docs/`, `progress.md` and `reviews/`, or listed in that file with its retro-review (or `None` while it waits for one). A bare commit, or a listed one not on the history, fails it. `--wp <ID>` fails when a commit building the WP is bare or waits for its retro-review, so a done sweep does not list it for marking. It reads history, so a shallow clone fetches back to the base first.

**Done (rustdoc and the fuzz workspace's clippy in ci, BUILD-36, done).** The `rustdoc` step (`xtask rustdoc`) documents the workspace with `RUSTDOCFLAGS=-D warnings`, then `euc_reflect` alone, whose default features hide a link the workspace build resolves; the `fuzz clippy` step (`xtask fuzz-clippy`) runs clippy over `engine/fuzz` with the engine's toolchain, since the fuzz workspace's pinned nightly has no clippy.

**Done (release matrix, BUILD-13, done).** `engine/ci/release-matrix.ron` (protected under `engine/ci`; its six rows approved by `reviews/build13-ruling.md`, qa-lead delegated) lists every build the engine ships: `windows-x86_64`, `linux-x86_64` and `macos-aarch64` (Client, `client-ship`), `server-linux-x86_64` and `server-linux-aarch64` (Server, `server-ship`), each named by its `PlatformTarget::tag()`, and `web-wasm32` (Web, no profile, built by `xtask web`). `euc_build::ReleaseMatrix` reads it and `check` refuses, one problem per line, an empty matrix, a duplicate name, a triple rustc does not know, a Client or Server row whose profile is missing, does not ship, is on another side or pins another target, and a Web row with a profile, a non-wasm32 target or a twin; `triples(&[Client, Server])` is the list of native triples BUILD-18's per-triple server check reads. There is no console kind (BUILD-50). `cargo run -p xtask -- release-matrix [--json]` prints the checked matrix, and `cargo run -p xtask -- build --row <name>` builds a native row's profile for the row's triple, so the closure, feature-tree and graph checks run for that triple; it refuses a Web row and a `--profile` naming another profile. No pre-merge step, `deny.toml` change or setting was added.

**Built (server and async-runtime checks per shipping triple, BUILD-18, review).** `xtask check-server` also reads the release matrix and checks each of its five triples on its own resolve (`cargo metadata --filter-platform <triple>`, less the declarations whose `cfg` does not hold there): no shared or server crate links presentation code, no server build links what it must not, and no shared, server or client crate links an async runtime, with every edge followed and each problem naming its triple. The matrix ships a web build, so wasm32 is checked like the others (without the server builds). The pass over every native target at once, which skips the edges only WebAssembly asks for, stays, for targets that do not ship yet. The added pass costs about 4 s, 0.8 s a triple, on the shared container.

**Built (cargo-vet store and its check, BUILD-48, review).** `engine/supply-chain/` is the cargo-vet store, written by `cargo vet init` (0.10.5): every registry crate version in `engine/Cargo.lock` is an exemption, which records that nobody audited it. `baseline.txt` beside it lists those exemptions, and `xtask` pins its BLAKE3 hash. Two `xtask ci` steps after `cargo deny` read the store. `supply chain check` (`xtask check-supply-chain`, `xtask/src/supply_chain.rs`) needs no cargo-vet: it refuses a locked version with no record, an exemption outside the baseline, `patch:`, `line:` and `new:` forms, an audit with an empty `who` or `notes`, imports, trusted entries, wildcard audits, custom criteria and `[policy]` tables, and a changed baseline, and lists every problem. `cargo vet` (`cargo vet --locked --frozen`) runs offline and fails when cargo-vet is missing or older than 0.10.5, unless `--allow-missing vet`. The check reads records, not identities: that a person wrote an audit is for the protected area (`engine/supply-chain`: security, architect) and the pull request's review. It covers neither `engine/fuzz`, which has no committed lock, nor a game's own lock. Policy: `reviews/build48-ruling.md`.

**Still to do.** The RON layer map checked against `cargo metadata`, the editor, console and cook-worker profiles, a remote sccache and snapshots shared across machines (BUILD-35), the codegen tools the driver execs, the hot-build benchmark, cook and verify steps, signature checks on `cargo-vet` imports (BUILD-49), the forge hook and the agent surface. Remote execution is v2.

## Purpose and scope

The build system is how a change becomes a binary, a cook and a gate run. It owns the Cargo
workspace rules, the profiles that distinguish a shipping client from an editor, the `xtask`
commands every other module calls, and the CI graph that invokes verification. Agents and humans
use the same commands; a laptop and a CI runner differ only by profile and cache endpoint.

**In scope**

- Workspace layout and conventions from README §6 (one crate per module, shared dependency versions, feature flags `client`, `server`, `editor`, `tools`).
- Machine-readable layer map and `xtask check-deps` (README §7.1).
- `BuildProfile`s: dev, editor, client shipping, server shipping, headless tools, console, cook worker.
- Incremental compilation cache (sccache-class, local and remote) and, from v2, remote execution of compile and cook actions.
- Wiring shader and asset cooks into build and CI profiles (the cook itself stays in the asset pipeline).
- Code generation steps: reflection schemas, script bindings, `AGENT.md` stubs.
- CI pipeline definitions: which verification gates run on a pull request, the merge queue, nightly and release.
- Lints, `unsafe` allow-list audit, formatting.
- Dependency policy: `cargo-deny`, `cargo-audit`, `cargo-vet`, licence allow-list (README §7.2).
- Developer and agent setup, and warm workspace snapshots for orchestration.
- Engine releases: a version and changelog per release, the engine pin a project records, and the format and check for patch sets in `.euc/patches/` against that pin.

**Out of scope (owned elsewhere)**

- Import, cook algorithms and the derived-data cache: [asset-pipeline](../assets/asset-pipeline.md). `xtask cook` is a subcommand that execs that crate's CLI.
- Gate semantics, goldens, bots and findings: [verification](../ai-tooling/verification.md). CI starts the gate runner; it does not decide pass or fail.
- Task planning, approval and provenance records: [agent-orchestration](../ai-tooling/agent-orchestration.md). This module checks that trailers exist (`xtask provenance verify`) using the format that crate defines.
- Spec, symbol and decision search and the module catalogue: [engine-mcp](../ai-tooling/engine-mcp.md) (`euc_knowledge` sub-crate). `xtask index` execs its indexer after merge.
- Shipping packages, patches and store uploads: [packaging-deployment](packaging-deployment.md).
- Hot-reload swap protocol: [scripting](../gameplay/scripting.md). `xtask hot-build` only produces the dylib and fingerprint.

## What to build

1. **Workspace policy crate**: `euc_build` loads `Cargo.toml`, `rust-toolchain.toml` and the layer map, and refuses a workspace that drifts from README §6 (crate path, prefix `euc_`, shared `[workspace.dependencies]`, no per-crate version pins).
2. **Layer map**: one RON file, crate → layer (L0–L6) and allowed same-layer edges copied from the module specs. `xtask check-deps` diffs it against `cargo metadata`.
3. **`BuildProfile`**: named sets of target triple, Cargo features, LTO, codegen-units, debug info, strip, and whether `editor` / `tools` may be on. Shipping profiles set both off.
4. **Profile resolver**: maps a request (`editor`, `client-ship`, `server-ship`, `headless`, `cook`) plus a host OS to one profile. Console profiles are data, not `#[cfg]` scattered through unrelated crates.
5. **`xtask` CLI**: single binary, subcommands listed in Data formats. Each subcommand is a library function so CI and the agent surface call the same code.
6. **Incremental cache**: sccache in front of `rustc`, keyed by toolchain hash + flags + preprocessed input. Local disk on laptops; remote HTTP cache from v1 CI; shared by agents via the warm snapshot.
7. **Affected-crate selector**: from a git diff, the crates whose sources changed plus reverse dependencies from `cargo metadata`. Used by `xtask check --affected` and passed to verification as changed paths (verification still applies its own conservative suite rules).
8. **Remote execution (v2)**: hermetic compile actions submitted to a Remote Execution API (REAPI) service. Inputs are the crate sources, lockfile and toolchain digest; outputs are rmeta/rlib plus a log. Cache hits skip execution.
9. **Cook integration**: `xtask cook` forwards to the asset-pipeline CLI with the active `CookTarget` and writes the cook report as a CI artefact. Build failure if the report contains a ship-blocker validation error.
10. **Codegen driver**: `xtask codegen` runs, in order, reflection schema export, `#[cvar]` export, script bindgen (`euc_script_bindgen`), and a freshness stamp. `xtask schema` is the reflection-only subset engine-mcp's catalogue and agents consume.
11. **Hot-build driver**: `xtask hot-build` incremental dylib build for gameplay crates (shared target dir, sccache), emitting the build fingerprint scripting defines. `xtask check-hot-reload` lints gameplay dylibs for `static`s, thread-locals and `'static` borrows.
12. **CI graph**: pipelines as data (`CiPipeline`): trigger, profile, ordered steps (check-deps, fmt, clippy, deny, affected build, `verify run`, cook smoke). A pipeline step that names a gate ID does not link `euc_verify`; it execs the `euc_verify` binary (planned; not built yet).
13. **Lint and `unsafe` audit**: workspace Clippy with `pedantic` exceptions listed, `rustfmt --check`, and a scan that `#![forbid(unsafe_code)]` holds outside the README §7.3 allow-list. Each allow-listed crate must have a Miri or loom job in CI.
14. **Dependency policy**: `deny.toml` (licences MIT / Apache-2.0 / BSD / zlib / ISC / BSL-1.0 / MPL-2.0 file-level, plus exceptions a human approved; GPL and AGPL denied), advisory DB, `cargo-vet` audits. New third-party crates fail CI until a delegated ruling or a human accepts them, recorded as an unaudited exemption, or a human records an audit (`reviews/build48-ruling.md`, Addendum).
15. **Setup and snapshots**: `xtask setup` installs the pinned toolchain, sccache, protobuf/shader compilers and platform SDKs declared by the profile. `xtask snapshot-workspace` writes a content-addressed tarball of `target/` warm state for orchestration.
16. **Forge hook**: on pull-request open, start the pre-merge pipeline; on merge to `main`, start `xtask index`. Trailers required by orchestration are checked, not invented here.
17. **Agent surface**: query profiles, run an allow-listed xtask, fetch the layer map and the last CI report.
18. **Engine releases**: each release has a version and a changelog entry. A project records the engine pin it builds against (version and commit). A patch set in `.euc/patches/` names the pin it applies to; `xtask` checks that every patch set applies cleanly to that pin and fails when the pin moves under it. This is a spec line only: patches are not in use yet.

## How it works

### Dependency and layer check

`xtask check-deps` loads `cargo metadata --format-version 1` and the layer map.

```text
for each package edge A -> B (normal dependency, not dev):
    layer(A) must be > layer(B)           # downward only
    or (layer(A) == layer(B) and edge in allowed_peers)
dev-dependencies:
    ignored, except a crate outside L6 may dev-depend only on euc_verify_harness
cycles:
    Tarjan SCC on the normal graph; any SCC larger than one package fails
features:
    game-server profile must resolve with --no-default-features --features server
    and must not activate euc_renderer, euc_audio, euc_ui
```

Dev-dependencies are invisible to the runtime graph, which is why L0 crates can use the
verification harness (see that module's VER-D1) without an upward runtime edge. A normal
dependency from L5 to L6 is rejected. That is why cooks and gates are separate processes.

### From diff to CI verdict

```mermaid
flowchart LR
    DIFF[git diff vs base] --> AFF[Affected crates<br/>cargo metadata reverse deps]
    AFF --> PIPE[CiPipeline for trigger]
    PIPE --> POL[check-deps, fmt, clippy,<br/>deny, unsafe audit]
    POL --> BLD[cargo build -p affected<br/>profile + sccache or REAPI]
    BLD --> COOK[xtask cook smoke<br/>exec asset-pipeline]
    COOK --> VER[exec euc_verify binary<br/>gate IDs only]
    VER --> REP[CiReport JSON<br/>signed by runner]
    MERGE[merge to main] --> IDX[exec xtask index]
```

Selection of gates is not redone here. The pipeline passes changed paths and the trigger
(`PreMerge`, `MergeQueue`, `Nightly`, `Release`) to the verify binary, which builds the
`TestSuite`. If the verify binary is absent (engine checkout without L6), `xtask check` still
runs fmt, clippy, deny and tests via `cargo nextest`, and records the gate step as skipped.
Shipping and release pipelines refuse that skip.

### Cache key

A compile cache key is blake3 over: `rustc -vV` output, profile flags, `Cargo.lock` hash of the
crate's dependency closure, and the preprocessed translation unit. A cook cache key is owned by
the asset pipeline's derived-data cache; `xtask cook` only forwards it. Remote execution adds
the action digest (REAPI v2 command + input root). Hits must be bit-identical outputs; a mismatch
on the same key is a cache-corruption finding, not a silent recompute.

### Profiles that matter

| Profile | Features | Optimisation | Who runs it |
|---|---|---|---|
| `dev` | `client`, `editor`, `tools` | `opt-level = 1` for dependencies, `0` for local crates | Laptops, agent self-check |
| `editor` | `client`, `editor`, `tools` | thin LTO off, debug info on | Editor you ship to the team |
| `client-ship` | `client` | thin LTO, symbols and line tables kept for the packer, single codegen-unit for the game crate | Store builds |
| `server-ship` | `server` | thin LTO, symbols and line tables kept for the packer | Dedicated server |
| `headless` | `server`, `tools` | `opt-level = 3`, no strip | Agent sessions, CI scenarios |
| `cook` | `tools` | `opt-level = 3` | Cook workers |

A shipping profile does not strip at link time for Linux, and `BuildProfile::check` refuses one that sets `strip` (TELE-06): the linker's strip gives the binary another build id and leaves no symbol table. For any other target (the profile's, or the host's when it has none) the plan strips at link time anyway (`BuildProfile::strips_at_link`), since the packer publishes and strips only ELF binaries until TELE-19. `xtask build --profile client-ship` alone is therefore not a shipping artifact. `euc-package` publishes the binary's symbols and then strips it. Both shipping profiles build with `debug: LineTables` (`-C debuginfo=line-tables-only`, TELE-20), so the stored `debuginfo` file gives a crash's frames a file and a line; `--strip-all` removes the line tables with the symbols, so the shipped binary is the same size.

`editor` and `tools` are absent from `client-ship` and `server-ship`. CI builds both shipping
profiles on every merge to `main` from P2 onward (P1 builds `dev` and `headless` only).

### Threading and process model

`xtask` is a short-lived process. Parallel rustc jobs are Cargo's, capped by `build.jobs` from
the profile (default: physical cores minus 2 on shared CI, all cores on a developer machine).
Remote execution workers are separate machines; this crate does not spawn OS threads beyond
what the CLI runtime uses for its own async HTTP client. Cook and verify children are waited
on with a wall-clock timeout from the pipeline step (default 15 min for pre-merge, matching
the verification pre-merge budget).


## Public API sketch

`euc_build` is a library. `xtask` is the only binary. Shipping games do not link either.
Bodies omitted. `#![forbid(unsafe_code)]`.

```rust
/// One row of the machine-readable layer map. Layers match README §5.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub enum Layer { L0, L1, L2, L3, L4, L5, L6 }

#[derive(Clone, Debug, Reflect)]
pub struct LayerMap {
    pub crates: Vec<CrateLayer>,          // package name, layer, path
    pub allowed_peers: Vec<(String, String)>,
}

impl LayerMap {
    pub fn load(path: &Path) -> Result<LayerMap, BuildError>;
    pub fn check(&self, meta: &CargoMetadata) -> Result<DepReport, BuildError>;
    pub fn to_json(&self) -> String;      // `xtask layer-map --json`
}

#[derive(Clone, Debug, Reflect)]
pub struct BuildProfile {
    pub name: String,                     // "client-ship"
    pub target: String,                   // rustc triple; packaging maps this onto PlatformTarget
    pub features: Vec<String>,
    pub no_default_features: bool,
    pub opt_level: OptLevel,              // Zero | One | Two | Three | Size | SizeMin
    pub lto: Lto,                         // Off | Thin | Fat
    pub codegen_units: u16,
    pub debug: DebugInfo,                 // None | LineTables | Full
    pub strip: bool,
    pub jobs: Option<u16>,
    pub rustflags: Vec<String>,
}

impl BuildProfile {
    pub fn get(registry: &ProfileRegistry, name: &str) -> Result<BuildProfile, BuildError>;
    /// True when `editor` or `tools` is enabled. Shipping profiles must return false.
    pub fn is_dev_only(&self) -> bool;
}

/// What CI runs. Steps are data; gate IDs are opaque strings owned by euc_verify.
#[derive(Clone, Debug, Reflect)]
pub struct CiPipeline {
    pub id: String,                       // "ci.pre-merge"
    pub trigger: CiTrigger,               // PullRequest | MergeQueue | PushMain | Nightly | Release
    pub profile: String,
    pub steps: Vec<CiStep>,
    pub timeout: Duration,
}

#[derive(Clone, Debug, Reflect)]
pub enum CiStep {
    CheckDeps,
    Fmt,
    Clippy { package: PackageSet },
    Deny,
    AuditUnsafe,
    Build { package: PackageSet },
    Test { package: PackageSet },         // cargo nextest; not a verification gate
    Cook { target: String, scope: CookScope },
    /// Exec the verify binary. No crate dependency.
    Verify { trigger: String, extra_args: Vec<String> },
    Index,                                // exec engine-mcp's euc_knowledge indexer after merge
    ProvenanceVerify,
    SnapshotWorkspace,
    /// Release pipelines: exec the packaging CLI, as `Cook` execs the pipeline. No crate dependency.
    Package { target: String },
}

#[derive(Clone, Debug, Reflect)]
pub enum PackageSet { All, Affected, Explicit(Vec<String>) }

#[derive(Clone, Debug, Reflect)]
pub enum CookScope { Smoke, ChangedAssets, Full }

pub struct Workspace { /* metadata, map, profiles, pipelines */ }

impl Workspace {
    pub fn open(root: &Path) -> Result<Workspace, BuildError>;
    pub fn affected(&self, base: &CommitId, head: &CommitId) -> Result<Vec<String>, BuildError>;
    pub fn run_step(&self, step: &CiStep, profile: &BuildProfile) -> Result<StepReport, BuildError>;
    pub fn run_pipeline(&self, id: &str) -> Result<CiReport, BuildError>;
}

#[derive(Clone, Debug, Reflect)]
pub struct CiReport {
    pub pipeline: String,
    pub commit: CommitId,
    pub profile: String,
    pub steps: Vec<StepReport>,           // name, status, duration, log_uri
    pub verdict: CiVerdict,               // Pass | Fail | SkippedGates
    pub cache: CacheStats,                // hits, misses, bytes
}

/// Allow-listed commands the agent surface and orchestration may invoke.
#[derive(Clone, Debug, Reflect)]
pub enum XtaskCommand {
    CheckDeps,
    LayerMap,
    Schema,
    Codegen,
    Cook { target: String, scope: CookScope },
    HotBuild { package: String },
    CheckHotReload { package: String },
    Check { affected: bool },
    ProvenanceVerify { range: String },
    Index,
    Setup { profile: String },
    SnapshotWorkspace,
    Pipeline { id: String },
}

impl XtaskCommand {
    pub fn parse(argv: &[String]) -> Result<Self, BuildError>;
    pub fn run(self, ws: &Workspace) -> Result<StepReport, BuildError>;
}

#[derive(thiserror::Error, Debug)]
pub enum BuildError {
    #[error("layer violation: {from} ({from_layer}) depends on {to} ({to_layer})")]
    LayerViolation { from: String, to: String, from_layer: Layer, to_layer: Layer },
    #[error("peer edge {from} -> {to} is not in the layer map")]
    PeerDenied { from: String, to: String },
    #[error("shipping profile {0} enables editor or tools")]
    ShippingProfilePolluted(String),
    #[error("dependency policy: {0}")]
    Deny(String),
    #[error("child {cmd} exited {code}")]
    Child { cmd: String, code: i32 },
    #[error("timeout after {0:?}")]
    Timeout(Duration),
}
```

## Data formats and schemas

- **Layer map** (`build/layer-map.ron`): `{crates: [{name, layer, path}], allowed_peers: [(a, b)]}`. `xtask layer-map --json` prints the same document as JSON for engine-mcp's catalogue (`euc_knowledge`). Protected path: changing an edge requires human review.
- **Profiles** (`build/profiles.ron`): list of `BuildProfile`. Shipping profiles are protected.
- **Pipelines** (`build/pipelines/<id>.ron`): one `CiPipeline`. Gate IDs inside `Verify` steps are strings (`"gate.perf.euc_ecs"`); the verify crate owns their meaning.
- **`deny.toml`**: licence allow (MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, Zlib, ISC, BSL-1.0, MPL-2.0, plus human-approved exceptions such as the Unicode, CC0 and font licences), bans (GPL-3.0, AGPL-3.0, and any non-allow licence), advisory DB age ≤ 7 days in CI.
- **Release matrix** (`engine/ci/release-matrix.ron`, BUILD-13): `(rows: [(name, kind: Client | Server | Web, profile: Option<String>, target)])`, read by `euc_build::ReleaseMatrix` and by `xtask release-matrix`, `xtask build --row` and `xtask check-server`. Protected (`engine/ci`, qa-lead): a row change needs a person.
- **`vet` audits** (`engine/supply-chain/`): the cargo-vet store. Exemptions in `config.toml` record versions nobody audited, in four forms: listed in `baseline.txt`, or with notes `patch: <reason>`, `line: reviews/<file>.md` or `new: reviews/<file>.md`. `audits.toml` holds only audits done by the person each one names. There are no imports until BUILD-49.
- **Unsafe allow-list** (`build/unsafe-crates.txt`): the README §7.3 list, one crate per line. CI fails if the file and the README list differ.
- **Cache config**: `.cargo/config.toml` sets `rustc-wrapper = "sccache"`. Remote endpoint is an env var (`EUCALYPTUS_SCCACHE_ENDPOINT`), never committed.
- **CI report**: `CiReport` JSON in the run artefact store, keyed by `(pipeline, commit)`.
- **Warm snapshot**: `<cache>/snapshots/<key>/` on the machine (`EUC_CACHE_DIR`): `index.json`, `key.txt` (the key's text), `pack-<n>.bin` (zstd frames) and `lock`; the key is a blake3 hash over the lock file, toolchain, Cargo config and output-changing environment (BUILD-10). Content-addressed; not a git object.
- **Cook report**: whatever the asset-pipeline CLI writes (`cook-report.json`); this module stores it as a step artefact and fails the step on ship-blocker rows.
- **Schema stamp**: `xtask schema` runs reflection's `euc-schema`, which writes `target/codegen/schema/` (`registry.json` merged, and `<crate>.registry.json` for each crate that registers script API items); `xtask codegen` runs it, then `euc-cvar-export`, which writes the cvar registry to `target/codegen/cvars/cvars.json` (`{name, type, default, range, choices, unit, doc, module, group, scope, restart, live}`, read from the settings catalogue), then script bindgen (REFL-23). Engine-mcp's `euc_knowledge` reads those files. This module does not define `SchemaExport`.
- **Engine release and pin**: `CHANGELOG.md` entry per engine version; a project's engine pin records `{engine_version, engine_commit}`; a patch set directory under `.euc/patches/` carries the pin it targets. Patch sets are not in use yet.
- **Settings**: `build.jobs` (0 = auto), `build.sccache` (true), `build.snapshot_keep` (3), `build.snapshot_max_gib` (20), `build.sccache_max_gib` (10), `build.remote_exec` (false until v2), `build.pre_merge_timeout_min` (15), `build.affected_tests` (true).

## Integration points

| Module | Build consumes | Build provides |
|---|---|---|
| [asset-pipeline](../assets/asset-pipeline.md) | Cook CLI and `cook-report.json` (exec, not a runtime link) | `xtask cook` entry, cook reports as CI artefacts, `CookScope` |
| [verification](../ai-tooling/verification.md) | Gate runner binary, `GateReport` files | Pipeline steps that exec it with a trigger and changed paths; runner class labels |
| [engine-mcp](../ai-tooling/engine-mcp.md) | — (exec its `euc_knowledge` indexer) | `xtask layer-map --json`, `xtask schema`, CI hook that runs `xtask index` on merge to `main` |
| [agent-orchestration](../ai-tooling/agent-orchestration.md) | Commit trailers to check (format owned there) | Allow-listed `XtaskCommand`s, `CiPipeline` definitions, `BuildProfile`, warm snapshots, layer map |
| collaboration (studio) | Pull-request open and merge events from the forge webhook (data; `VcsProvider` is L6, so no crate edge) | CI start on those events; `CiReport` attached to the change |
| [scripting](../gameplay/scripting.md) | Gameplay crate paths, fingerprint rules | `xtask hot-build`, `xtask codegen` (bindgen step), `xtask check-hot-reload` |
| [reflection](../core/reflection.md) | Schema and cvar export CLIs | `xtask schema` ordering and output directory |
| [packaging-deployment](packaging-deployment.md) | — | `BuildProfile` name, target triple, `CiReport` of the release pipeline, build ID; `CiStep::Package` execs its CLI |
| [diagnostics](../core/diagnostics.md) | — | `tracing` spans `euc.build.<step>` and cache-hit metrics when xtask runs inside a tools process |

**Interface requests**

- [asset-pipeline](../assets/asset-pipeline.md): a stable cook CLI (a `euc_asset_pipeline` binary, planned) with `--target`, `--scope smoke|changed|full` and a JSON report that includes ship-blocker validation rows. `xtask cook` will not grow its own cook types.
- [verification](../ai-tooling/verification.md): the gate runner accepts `--trigger` and `--changed-file` and returns a non-zero exit plus a `GateReport` path. Already sketched there as `GateRunner::run`; this module needs the CLI shape.
- [engine-mcp](../ai-tooling/engine-mcp.md): `xtask index` must exec a real subcommand of the `euc_knowledge` indexer so this module only execs it. The catalogue's request for `layer-map --json` and a post-merge hook is accepted here.
- collaboration (studio): resolved. CI starts from the forge's webhook payload (item 16), because this L5 crate cannot use the L6 `VcsProvider`. That trait now has `open_change`, `enqueue_merge` and `events` for orchestration.
- [reflection](../core/reflection.md): `xtask schema` needs the cvar registry export the module catalogue uses (`{name, type, default, range, doc, crate}`). Owned by reflection; this module only runs it.


## Performance budgets

Measured on the developer reference machine (8 cores, local NVMe) unless noted. These are the
README §2.5 production budgets this module is responsible for, plus the overhead of the checks
themselves. Cook duration is the asset pipeline's budget; this table only covers scheduling and
cache misses around it.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Incremental rebuild, one leaf crate, warm sccache, to a running editor | ≤ 6 s | 10 s (README §2.5) | `bench_incremental_editor` |
| `xtask hot-build` of a gameplay dylib, body-only change, warm cache | ≤ 1.0 s | 1.5 s (leaves 0.5 s for the scripting swap) | `bench_hot_build` |
| `xtask check-deps` on the full workspace | ≤ 2 s | 5 s | `bench_check_deps` |
| Affected `cargo check` (one crate + reverse deps, warm) | ≤ 20 s | 45 s | CI trace, p90 |
| Pre-merge pipeline wall time, warm cache, excluding the verify step | ≤ 4 min | 8 min | CI p90; verify has its own 15 min budget |
| sccache hit rate on CI after the first warm of a toolchain | ≥ 90% of rustc invocations | < 70% fails the nightly trend | `CacheStats` |
| Cold `xtask setup` on a clean VM (toolchain + sccache, no SDKs) | ≤ 8 min | 15 min | setup job |
| `xtask layer-map --json` | ≤ 200 ms | 1 s | unit bench |
| Remote-exec queue wait (v2), p90 | ≤ 15 s | 60 s | REAPI scheduler metric |
| Full client-ship link, warm cache, flagship workspace (v3) | ≤ 90 s | 180 s | release pipeline |

A pre-merge run that skips the verify binary is a failure on release pipelines and a warning on
P1 self-check only.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| Cargo / rustc | pinned stable in `rust-toolchain.toml` (verify current at implementation time) | 0 | Workspace builds, features, `cargo metadata` | No layer checks, no game profiles, no cook graph | Keep. Policy lives in `euc_build`, not a Cargo fork |
| `sccache` | latest stable (verify at implementation time) | 0 | Local and remote rustc cache | Does not cache cooks or links reliably; no hermetic execution | Keep through v2. v3 may add a REAPI cache for non-rustc actions instead of extending sccache |
| `cargo-deny` | 0.20 or later (0.20.2 in `CONTRIBUTING.md`) | 0 | Licences, bans, advisories | Config-only; humans still accept exceptions | Keep. Exceptions require a named approver in `deny.toml` |
| `cargo-vet` | latest stable | 0 | Supply-chain audits | Audit log is social, not cryptographic attestation of every crate | Keep. v3 adds a signature check on the imports we trust |
| `cargo-audit` | latest stable | 0 | RustSec advisories | DB freshness depends on CI network | Keep. Fail closed if the DB is older than 7 days |
| `cargo-nextest` | latest stable | 0 | Unit-test runner inside `CiStep::Test` | Not a gate model | Keep for crate tests. Verification owns suites and goldens |
| `mold` or `lld` | latest stable | 0 | Faster native links on Linux CI | Platform-specific; MSVC and Apple linkers stay default there | Keep as a profile `rustflags` entry, not a required linker |
| REAPI (BuildBarn / BuildBuddy-class server) | REAPI v2 | 1 | Remote execution in v2 | Operational cost; hermetic toolchains are easy to get wrong | Wrap the client in `euc_build`. Do not import REAPI types into other crates. Replace the server later if the licence of a chosen distribution is unacceptable |
| Bazel or Buck2 | — | — | — | A second build graph beside Cargo splits agent context and fights rust-analyzer | Rejected. Cargo remains the graph |

Licences above are MIT, Apache-2.0 or BSD. `cargo-vet` and `cargo-deny` are Apache-2.0 / MIT.
If a remote-execution server distribution is AGPL or SSPL, run it as a network service and do
not vendor it into the workspace; flag the choice for human approval before adoption.

## Everything needed to be fully operational

- **Pinned toolchain** file and a CI image that matches it, including the host linker and a C toolchain for crates that need one.
- **Layer map** generated once from the module list and checked by hand against README §7.1, then enforced.
- **Profiles and pipelines** for P1 (`dev`, `headless`, pre-merge, nightly). Shipping profiles land at P2.
- **sccache** endpoint for CI (object store). Laptops work with a disk cache and no endpoint.
- **`deny.toml` and an empty `cargo-vet` store** with the first-party policy recorded by a human (set by delegated ruling, `reviews/build48-ruling.md`; the new-crate rule is still BUILD-D6).
- **Forge credentials** for the CI hook (pull-request status, merge queue). Not committed.
- **Cook CLI** from the asset pipeline, even if P1's cook scope is `Smoke` on an empty project.
- **Verify binary** on release images; optional on P1 developer machines.
- **Warm snapshot bucket** for agent workspaces (orchestration reads it).
- **Docs**: `AGENT.md` in `xtask` listing the allow-listed commands and the invariants below.
- **Editor**: no panel of its own. Output goes to the editor log and the CI status on the change.

### Definition of done

v1 (P1)

- [ ] `xtask check-deps` fails on an upward edge and on an unlisted peer edge, and passes on the real workspace.
- [ ] `dev` and `headless` profiles build the P1 game. `client-ship` exists as data and refuses `editor` / `tools`.
- [ ] Pre-merge pipeline runs fmt, clippy, deny, affected check and the verify binary when present.
- [ ] `xtask layer-map --json` and `xtask schema` (schema exporter may be a stub until reflection lands) have stable JSON.
- [x] `xtask hot-build` and `xtask check-hot-reload` exist; hot-reload lint tests cover `static` and thread-local.
- [ ] Unsafe allow-list matches README §7.3.
- [ ] Incremental leaf-crate rebuild meets the 10 s hard limit on the reference machine.
- [ ] No `unsafe` in `euc_build` or `xtask`.

v2 (P4) adds remote execution for compile actions, a shared remote sccache used by agents, and cook steps on the pre-merge pipeline for changed assets. All "target" rows above are met.

v3 (P7) adds hermetic REAPI coverage of link and cook-worker actions, multi-triple release pipelines as data, and the flagship link budget.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Layer check against synthetic metadata graphs (legal, upward, cycle, illegal peer, dev-dep on harness) | 100% of fixtures; zero false failures on the legal graph |
| Unit | Profile resolver: shipping profiles never enable `editor` or `tools`; `server-ship` feature set excludes renderer, audio, UI crate names | Exact match to fixtures |
| Unit | Affected-crate selector vs a hand-computed reverse-dependency list | Exact |
| Integration | `xtask check` on a fixture workspace with one bad licence and one upward edge | Non-zero exit; both errors named |
| Integration | Pre-merge pipeline on the P1 game, warm cache | Pass; wall time ≤ hard limit |
| Property | Random DAGs of 50 crates assigned to layers; checker agrees with a brute-force scan | 1k cases per CI run |
| Golden | `layer-map --json` and the resolved `dev` profile JSON | Diffs require human approval |
| Perf | Incremental rebuild and `check-deps` benches | Hard limits block merge; > 10% regression vs baseline blocks merge |
| Soak | 24 h of CI on `main` with the remote cache | Hit rate ≥ 70% (hard); alert under 90% (target) |
| Policy | `cargo-deny` and `cargo-audit` on the real lockfile | Zero unwaived errors; advisory DB age ≤ 7 days |


## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: `euc_build` types from this doc, `xtask` parses `XtaskCommand` and returns `todo` errors. Context: this doc's API sketch and README §6–§7.
2. **Layer map and `check-deps`** against fixture workspaces, then the real workspace. Gate: unit and property tests.
3. **Profiles**: load RON, enforce shipping rules, emit a Cargo invocation plan (args only, no execution). Gate: golden profile JSON.
4. **`xtask check`**: fmt, clippy, deny, affected `cargo check` on the P1 workspace with local sccache. Gate: integration test and the 10 s incremental budget.
5. **CI graph**: load pipelines, run steps, write `CiReport`. Gate: fixture pipeline with a failing step stops the run.
6. **Codegen and hot-build stubs** that exec missing tools with a clear error, then real bindgen once scripting lands. Gate: `check-hot-reload` lint tests.
7. **Forge hook** for pull-request status. Human-reviewed (credentials, status writes).
8. **Warm snapshots** for orchestration. Gate: a second machine restores a snapshot and incremental-builds within budget.
9. **v2 remote execution** behind `build.remote_exec`, one action kind (rustc) first. Gate: bit-identical outputs vs local for a 20-crate sample.

### Context to give agents

This doc, README §6 and §7, the fixture workspaces under `euc_build/tests/fixtures`, and the
allow-listed `XtaskCommand` list. Do not paste `deny.toml` exceptions into a task as something
to "clean up".

### Invariants to put in every prompt

1. Shipping profiles (`client-ship`, `server-ship`) never enable `editor` or `tools`.
2. `server-ship` does not link `euc_renderer`, `euc_audio` or `euc_ui`.
3. No normal Cargo dependency from a lower layer to a higher layer. The only tolerated upward edge is a dev-dependency on `euc_verify_harness`.
4. `euc_build` does not depend on `euc_verify`, `euc_knowledge` or `euc_agents`. It execs their binaries.
5. `#![forbid(unsafe_code)]` in this crate and in `xtask`.
6. New third-party dependencies are proposals until a delegated ruling or a human approves them (`reviews/build48-ruling.md`, Addendum). An exemption is never called an audit. A licence outside `deny.toml` still needs a human.
7. Cache keys that match must produce bit-identical outputs.

### Known traps for agents

- Adding `euc_verify` as a normal dependency to "make gates typed". The layer rule forbids it; use the CLI.
- Weakening `check-deps` to warnings to get a fixture green.
- Putting a cache endpoint URL or a signing key in a committed config.
- Special-casing the incremental bench by skipping rustc (the bench must run the compiler).
- Editing `deny.toml` to allow a new licence inside an implementation task.

### Human review required

Layer-map edge changes, `deny.toml` and vet audits, shipping profile flags, forge credentials,
remote-execution cluster config, and any relaxation of the 10 s incremental budget.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `build.`. Reads need
`catalogue.read`. `build.run` writes `target/` and artefacts outside the workspace asset store, so it
needs `admin` (humans and the orchestrator service) and is audited; agent harnesses run `xtask` in
their own workspace. The allow list is `XtaskCommand`; anything else is denied.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `build.profiles` | — | `[{name, target, features, dev_only}]` | None |
| `build.layer_map` | `{format: "json"}` | Layer-map JSON | None |
| `build.affected` | `{base, head}` | `{crates: [name]}` | None |
| `build.pipeline` | `{id}` | `CiPipeline` JSON | None |
| `build.run` | `{command: XtaskCommand}` | `StepReport` | Runs that command; may write `target/` and artefacts |
| `build.report` | `{pipeline, commit}` | `CiReport` or not-found | None |
| `build.cache_stats` | `{pipeline, commit}` | `CacheStats` | None |

Invariants exposed as `surface.invariants {namespace: "build"}`: the seven items in "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1–P3 | Workspace policy, layer check, local and CI sccache, `xtask` allow list, pre-merge pipeline, deny/vet/audit, hot-build driver, schema/codegen hooks | Incremental rebuild over 10 s on the reference machine, or CI queue time dominated by cold compiles (agent count makes the local cache useless) |
| v2 | P4–P6 | Remote execution for rustc, shared remote cache for agents and cook workers, changed-asset cooks on pre-merge, warm snapshots as the default agent start | Flagship link or full cook orchestration misses the v3 budgets, or non-rustc actions (link, cook, shader compile) are the majority of CI time |
| v3 | P7 | Hermetic REAPI for link and cook-worker actions, release matrix (PC, console triples) as pipeline data, supply-chain signature checks on vet imports | — (10-year target) |

Versions follow the roadmap table: v1 at P1, v2 at P4, v3 at P7.

## Risks and open questions

- **L5 cannot link L6.** Cook, verify and index are child processes. A typed Rust API would be more pleasant and is rejected until the layer rule changes. Mitigation: stable CLIs, contract-tested.
- **sccache does not see all compile modes** (doctests, some proc-macro paths). Mitigation: measure hit rate; do not claim the 90% target on those paths.
- **Remote execution hermeticity.** A worker with a different glibc produces silent ABI drift. Mitigation: toolchain digest in the action key; refuse workers whose image digest is not on the allow list.
- **False affected sets.** Path filters that miss a build script or a feature flag under-test. Mitigation: when unsure, select `PackageSet::All` for nightly; pre-merge may use affected only if `cargo metadata` resolved.
- **Licence exceptions accumulate.** Mitigation: exceptions carry an expiry date; CI fails after expiry.
- **Proposed: no new module.** A dedicated remote-execution cluster is infrastructure, not a crate. If cook distribution outgrows `xtask cook`, it stays inside the asset pipeline's cook farm.
- **Open question**: should `xtask` live in `crates/build-ops/euc_build` with a cargo alias, or at the workspace root as README §6 draws it? Decision BUILD-D4 keeps the README path (`xtask/` at the root) and puts the library in `crates/build-ops/euc_build`.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| BUILD-D1 | No Cargo dependency from `euc_build` to L6 | Layer rule: nothing in L0–L5 depends on tooling at build-graph level for normal deps. Dev-deps on the verify harness are defined by verification, not here | Linking `euc_verify` for typed `Gate` values |
| BUILD-D2 | Cargo stays the build graph | One graph for humans, rust-analyzer and agents | Bazel/Buck2 beside Cargo |
| BUILD-D3 | Shipping profiles are data and are tested for feature flags | Agents routinely "turn tools on to debug a ship build" | Remembering to pass `--no-default-features` by hand |
| BUILD-D4 | `xtask/` binary at the workspace root, library in `euc_build` | Matches README §6 and `cargo xtask` convention | A `euc_build_cli` crate only |
| BUILD-D5 | Cache identity is content-hashed and mismatches are findings | Silent recompute hides corruption | Recompute on any mismatch |
| BUILD-D6 | New third-party crates need a delegated ruling or a human's approval, recorded as unaudited (the owner, 2026-12-22; `reviews/build48-ruling.md`, Addendum). Until then the rule was a human vet audit | A crate does not wait for a full audit. Licence decisions stay human (README principle 10) | Agent-recorded audits |
| BUILD-D7 | `#![forbid(unsafe_code)]` | Not on the README §7.3 allow-list | Hand-rolled cache code with `unsafe` |

